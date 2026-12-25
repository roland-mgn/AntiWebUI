//! The page as a window: its size, its frames and timers, and who is told of what happens.

use crate::clipboard::Clipboard;
use crate::files::Incoming;
use crate::popup::Popups;
use crate::text_input::TextInput;
use crate::{document, instant_of, listen, now_ms, window};
use anti_webui_core::background;
use anti_webui_core::event::{ClipboardKind, WindowEvent};
use anti_webui_core::geometry::{PointI, Scale, SizeI};
use anti_webui_core::platform::{CursorIcon, ImeState, PopupId, PopupParams};
use anti_webui_core::time::{Duration, Instant};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

/// How long the work between frames goes on at a time.
const WORK: Duration = Duration::from_millis(5);

/// What runs the UI.
pub trait WebHandler {
    fn event(&mut self, ctx: &mut Ctx, event: WindowEvent);
    /// `now` is when the browser says the frame is for.
    fn frame(&mut self, ctx: &mut Ctx, now: Instant);
    /// When [`WebHandler::timer`] should be called.
    fn deadline(&mut self, now: Instant) -> Option<Instant>;
    fn timer(&mut self, ctx: &mut Ctx, now: Instant);
    /// Something that works away from the UI is done, or the fonts asked for came.
    fn woken(&mut self, ctx: &mut Ctx);
}

/// What the handler asks for.
pub struct Ctx {
    canvas: HtmlCanvasElement,
    size: SizeI,
    pub(crate) scale: f64,
    pub(crate) popups: Popups,
    pub(crate) text: TextInput,
    pub(crate) clipboard: Clipboard,
    pub(crate) incoming: Incoming,
    /// What there is to tell the handler once it is done with what it does.
    pub(crate) events: VecDeque<WindowEvent>,
    redraw: bool,
    redraw_after: Option<Duration>,
}

struct Page {
    ctx: RefCell<Ctx>,
    handler: RefCell<Box<dyn WebHandler>>,
    frame_asked: Cell<bool>,
    timer: Cell<Option<i32>>,
    woken: Cell<bool>,
    working: Cell<bool>,
}

thread_local! {
    static PAGE: RefCell<Option<Rc<Page>>> = const { RefCell::new(None) };
}

fn page() -> Option<Rc<Page>> {
    PAGE.with(|p| p.borrow().clone())
}

/// The canvas over all of the page, made before what draws on it.
pub struct Opened {
    pub canvas: HtmlCanvasElement,
    size: SizeI,
    scale: f64,
}

/// Puts a canvas over the page.
pub fn open(title: &str) -> Opened {
    let document = document();
    if !title.is_empty() {
        document.set_title(title);
    }
    let canvas: HtmlCanvasElement = document
        .create_element("canvas")
        .expect("a canvas can be made")
        .unchecked_into();
    let style = canvas.style();
    for (name, value) in [
        ("position", "fixed"),
        ("inset", "0"),
        ("width", "100%"),
        ("height", "100%"),
        ("display", "block"),
        ("outline", "none"),
    ] {
        let _ = style.set_property(name, value);
    }
    if let Some(body) = document.body() {
        let _ = body.append_child(&canvas);
    }
    let scale = window().device_pixel_ratio();
    let rect = canvas.get_bounding_client_rect();
    let px = |v: f64| ((v * scale).round() as i32).max(1);
    let size = SizeI::new(px(rect.width()), px(rect.height()));
    canvas.set_width(size.width as u32);
    canvas.set_height(size.height as u32);
    Opened {
        canvas,
        size,
        scale,
    }
}

impl Opened {
    /// Starts telling `handler` what happens, for as long as the page is there.
    pub fn run(self, handler: Box<dyn WebHandler>) {
        let ctx = Ctx {
            canvas: self.canvas.clone(),
            size: self.size,
            scale: self.scale,
            popups: Popups::default(),
            text: TextInput::new(),
            clipboard: Clipboard::default(),
            incoming: Incoming::default(),
            events: VecDeque::new(),
            redraw: true,
            redraw_after: None,
        };
        let page = Rc::new(Page {
            ctx: RefCell::new(ctx),
            handler: RefCell::new(handler),
            frame_asked: Cell::new(false),
            timer: Cell::new(None),
            woken: Cell::new(false),
            working: Cell::new(false),
        });
        PAGE.with(|p| *p.borrow_mut() = Some(page.clone()));
        background::set_waker(Rc::new(work_soon));
        watch_size(&self.canvas);
        crate::input::listen_to(&self.canvas);
        crate::keyboard::listen_to_keys();
        crate::text_input::listen_to(&page.ctx.borrow().text);
        crate::clipboard::listen_to();
        crate::files::listen_to();
        for (name, focused) in [("focus", true), ("blur", false)] {
            listen(&window(), name, move |_: web_sys::Event| {
                if !focused {
                    let gone = with_ctx(|ctx| ctx.popups.dismissals());
                    gone.into_iter().flatten().for_each(deliver);
                }
                deliver(WindowEvent::Focused(focused));
            });
        }
        listen(&document(), "fullscreenchange", |_: web_sys::Event| {
            deliver(WindowEvent::Fullscreen(
                document().fullscreen_element().is_some(),
            ));
        });
        let (size, scale) = (self.size, Scale::from_f64(self.scale));
        deliver(WindowEvent::Resized { size, scale });
        let focused = document().has_focus().unwrap_or(true);
        deliver(WindowEvent::Focused(focused));
    }
}

/// Follows the size of the canvas in the pixels of the screen, which its size in CSS pixels only
/// gives nearly.
fn watch_size(canvas: &HtmlCanvasElement) {
    let element = canvas.clone();
    let changed = Closure::<dyn Fn(js_sys::Array)>::new(move |entries: js_sys::Array| {
        let Ok(entry) = entries.pop().dyn_into::<web_sys::ResizeObserverEntry>() else {
            return;
        };
        let scale = window().device_pixel_ratio();
        // Safari doesn't tell the exact size.
        let exact = js_sys::Reflect::get(&entry, &"devicePixelContentBoxSize".into())
            .ok()
            .and_then(|v| v.dyn_into::<js_sys::Array>().ok())
            .and_then(|a| a.get(0).dyn_into::<web_sys::ResizeObserverSize>().ok())
            .map(|s| (s.inline_size(), s.block_size()));
        let r = element.get_bounding_client_rect();
        let near = (r.width() * scale, r.height() * scale);
        // The developer tools can pretend another scale, which the exact size doesn't follow.
        let agrees = |e: &(f64, f64)| (e.0 - near.0).abs() < 2.0 && (e.1 - near.1).abs() < 2.0;
        let (w, h) = exact.filter(agrees).unwrap_or(near);
        resized(SizeI::new(w.round() as i32, h.round() as i32), scale);
    });
    let observer = web_sys::ResizeObserver::new(changed.as_ref().unchecked_ref());
    changed.forget();
    let Ok(observer) = observer else {
        return;
    };
    let options = web_sys::ResizeObserverOptions::new();
    options.set_box(web_sys::ResizeObserverBoxOptions::DevicePixelContentBox);
    let watch = js_sys::Reflect::get(&observer, &"observe".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
    // Where that box isn't known, asking for it throws.
    let exact = watch.is_some_and(|f| f.call2(&observer, canvas, &options).is_ok());
    if !exact {
        observer.observe(canvas);
    }
}

fn resized(size: SizeI, scale: f64) {
    if size.width < 1 || size.height < 1 {
        return;
    }
    let gone = with_ctx(|ctx| {
        if (ctx.size, ctx.scale) == (size, scale) {
            return None;
        }
        (ctx.size, ctx.scale) = (size, scale);
        Some(ctx.popups.dismissals())
    });
    let Some(Some(gone)) = gone else {
        return;
    };
    gone.into_iter().for_each(deliver);
    let scale = Scale::from_f64(scale);
    deliver(WindowEvent::Resized { size, scale });
}

pub(crate) fn with_ctx<R>(f: impl FnOnce(&mut Ctx) -> R) -> Option<R> {
    let page = page()?;
    let mut ctx = page.ctx.try_borrow_mut().ok()?;
    Some(f(&mut ctx))
}

/// Hands an event to the handler, or keeps it if the handler is at work: some of what it asks for
/// makes the browser tell of more at once.
pub(crate) fn deliver(event: WindowEvent) {
    let Some(page) = page() else {
        return;
    };
    match page.ctx.try_borrow_mut() {
        Ok(mut ctx) => ctx.events.push_back(event),
        // Then it runs once the handler is done.
        Err(_) => {
            wasm_bindgen_futures::spawn_local(async move { deliver(event) });
            return;
        }
    }
    page.run(|_, _| {});
}

impl Page {
    /// Has the handler do something, tell it what has happened, and asks the browser for what comes
    /// next.
    fn run(self: &Rc<Self>, f: impl FnOnce(&mut dyn WebHandler, &mut Ctx)) {
        let (Ok(mut handler), Ok(mut ctx)) =
            (self.handler.try_borrow_mut(), self.ctx.try_borrow_mut())
        else {
            return;
        };
        f(&mut **handler, &mut ctx);
        while let Some(event) = ctx.events.pop_front() {
            handler.event(&mut ctx, event);
        }
        if std::mem::take(&mut ctx.redraw) {
            self.ask_for_frame();
        }
        let now = Instant::now();
        let at = handler.deadline(now);
        let retry = ctx.redraw_after.take().map(|d| now + d);
        if retry.is_some() {
            // The frame comes with the timer.
            ctx.redraw = true;
        }
        let next = [at, retry].into_iter().flatten().min();
        drop((handler, ctx));
        self.set_timer(next.map(|at| at.saturating_duration_since(now)));
    }

    fn ask_for_frame(self: &Rc<Self>) {
        if self.frame_asked.replace(true) {
            return;
        }
        let page = self.clone();
        let frame = Closure::once_into_js(move |time: f64| {
            page.frame_asked.set(false);
            page.run(|handler, ctx| handler.frame(ctx, instant_of(time)));
        });
        if window()
            .request_animation_frame(frame.unchecked_ref())
            .is_err()
        {
            self.frame_asked.set(false);
        }
    }

    fn set_timer(self: &Rc<Self>, after: Option<Duration>) {
        if let Some(old) = self.timer.take() {
            window().clear_timeout_with_handle(old);
        }
        let Some(after) = after else {
            return;
        };
        let page = self.clone();
        let ring = Closure::once_into_js(move || {
            page.timer.set(None);
            page.run(|handler, ctx| handler.timer(ctx, Instant::now()));
        });
        // Rounded up, so that it isn't too early to do anything.
        let ms = after.as_secs_f64() * 1000.0;
        let ms = ms.ceil().min(i32::MAX as f64) as i32;
        let timer = window()
            .set_timeout_with_callback_and_timeout_and_arguments_0(ring.unchecked_ref(), ms);
        self.timer.set(timer.ok());
    }
}

/// Has [`WebHandler::woken`] called soon, however often it is asked for until then.
pub fn wake() {
    let Some(page) = page() else {
        return;
    };
    if page.woken.replace(true) {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        page.woken.set(false);
        page.run(|handler, ctx| handler.woken(ctx));
    });
}

/// Does what waits for its turn, a little at a time so that frames and input come between.
fn work_soon() {
    let Some(page) = page() else {
        return;
    };
    if page.working.replace(true) {
        return;
    }
    let work = Closure::once_into_js(move || {
        page.working.set(false);
        if background::run_for(WORK) {
            work_soon();
        }
    });
    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(work.unchecked_ref(), 0);
}

impl Ctx {
    pub fn request_redraw(&mut self) {
        self.redraw = true;
    }

    /// For trying a frame again that could not be shown.
    pub fn request_redraw_after(&mut self, delay: Duration) {
        self.redraw_after = Some(delay);
    }

    /// Something that has the handler woken.
    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(wake)
    }

    pub fn set_cursor(&mut self, icon: CursorIcon) {
        let name = match icon {
            CursorIcon::Default => "default",
            CursorIcon::Pointer => "pointer",
            CursorIcon::Text => "text",
            CursorIcon::NotAllowed => "not-allowed",
            CursorIcon::Grab => "grab",
            CursorIcon::Grabbing => "grabbing",
            CursorIcon::Move => "move",
            CursorIcon::EwResize => "ew-resize",
            CursorIcon::NsResize => "ns-resize",
            CursorIcon::Crosshair => "crosshair",
            CursorIcon::None => "none",
            CursorIcon::Copy => "copy",
        };
        let _ = self.canvas.style().set_property("cursor", name);
    }

    pub fn set_ime(&mut self, ime: Option<ImeState>) {
        self.text.set(ime, self.scale);
    }

    pub fn set_clipboard(&mut self, kind: ClipboardKind, text: String) {
        self.clipboard.set(kind, text);
    }

    pub fn request_paste(&mut self, kind: ClipboardKind) {
        self.clipboard.paste(kind, false);
    }

    /// Asks for the files on the clipboard, or else its text, or else its picture.
    pub fn request_paste_files(&mut self) {
        self.clipboard.paste(ClipboardKind::Clipboard, true);
    }

    pub fn set_title(&mut self, title: &str) {
        document().set_title(title);
    }

    /// Browsers close only pages that a script opened.
    pub fn close(&mut self) {
        let _ = window().close();
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        let document = document();
        if !on {
            document.exit_fullscreen();
        } else if let Some(element) = document.document_element()
            && element.request_fullscreen().is_err()
        {
            log::warn!("the browser doesn't allow fullscreen");
        }
    }

    /// Fetches the fonts that text laid out since the last time needs.
    pub fn fetch_fonts(&mut self) {
        crate::fonts::fetch_wanted();
    }

    pub fn show_popup(&mut self, params: PopupParams) {
        let (events, size, scale) = (&mut self.events, self.size, self.scale);
        self.popups.show(params, size, scale, events);
        self.redraw = true;
    }

    pub fn close_popup(&mut self, id: PopupId) {
        self.popups.close(id);
        self.redraw = true;
    }

    /// The popups in the order they go over each other, and where the corner of each is.
    pub fn popup_corners(&self) -> impl Iterator<Item = (PopupId, PointI)> {
        self.popups.corners()
    }

    /// Milliseconds since the page began to load, for what waits for fonts.
    pub fn now_ms(&self) -> f64 {
        now_ms()
    }
}
