//! Runs the UI in a browser: the page is the only window, and the browser has the loop. See
//! `docs/design/42-platform-web.md`.

use super::App;
use anti_webui_core::Ui;
use anti_webui_core::event::WindowEvent;
use anti_webui_core::geometry::PointI;
use anti_webui_core::platform::PlatformRequest;
use anti_webui_core::time::{Duration, Instant};
use anti_webui_core::view::IntoView;
use anti_webui_core::window::{self, Command, GpuBackend, GpuInfo, GpuKind, GpuPresent};
use anti_webui_core::{channel, text};
use anti_webui_web::{Ctx, WebHandler};
use anti_webui_wgpu::web::{CanvasRenderer, Layer};
use anti_webui_wgpu::{Gpu, wgpu};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How long the first frame waits for the fonts of what it shows, in milliseconds.
const FONTS_WAIT: f64 = 1000.0;

type Drawing = (Gpu, CanvasRenderer);

struct Page {
    ui: Ui,
    /// It comes while the first layout is done and its fonts are fetched.
    made: Rc<RefCell<Option<Drawing>>>,
    drawing: Option<Drawing>,
    /// The style sheet of the fonts isn't here yet.
    css_loading: Rc<Cell<bool>>,
    /// When the first frame is to come at the latest, until it has.
    first_by: Option<f64>,
    waker_set: bool,
    /// `?antiwebui-frame-stats=1` records what every frame took.
    stats: bool,
}

pub fn run<V: IntoView>(
    app: App,
    root: impl FnOnce() -> V,
) -> Result<(), Box<dyn std::error::Error>> {
    window::start_ui_thread(false);
    // At once, as `root` may borrow from what called this.
    let ui = Ui::new(root);
    let opened = anti_webui_web::open(&app.title);
    let made = Rc::new(RefCell::new(None));
    let css_loading = Rc::new(Cell::new(!app.web_fonts.is_empty()));
    let page = Page {
        ui,
        made: made.clone(),
        drawing: None,
        css_loading: css_loading.clone(),
        first_by: Some(anti_webui_web::now_ms() + FONTS_WAIT),
        waker_set: false,
        stats: anti_webui_web::query("antiwebui-frame-stats").is_some(),
    };
    let canvas = opened.canvas.clone();
    opened.run(Box::new(page));
    let sheets = app.web_fonts;
    anti_webui_web::spawn(async move {
        anti_webui_web::load_css(&sheets).await;
        css_loading.set(false);
        anti_webui_web::wake();
    });
    anti_webui_web::spawn(async move {
        let webgl = anti_webui_web::query("antiwebui-backend").as_deref() == Some("webgl");
        match Gpu::with_canvas(canvas, webgl).await {
            Ok(drawing) => {
                *made.borrow_mut() = Some(drawing);
                anti_webui_web::wake();
            }
            Err(e) => {
                log::error!("nothing to draw with: {e}");
                anti_webui_web::show_message(
                    "This page needs WebGPU or WebGL 2, and the browser has neither of them on.",
                );
            }
        }
    });
    Ok(())
}

fn gpu_info(gpu: &Gpu) -> GpuInfo {
    let info = gpu.adapter.get_info();
    let backend = match info.backend {
        wgpu::Backend::BrowserWebGpu => GpuBackend::WebGpu,
        wgpu::Backend::Gl => GpuBackend::Gl,
        _ => GpuBackend::Other,
    };
    let kind = match info.device_type {
        wgpu::DeviceType::IntegratedGpu => GpuKind::Integrated,
        wgpu::DeviceType::DiscreteGpu => GpuKind::Discrete,
        wgpu::DeviceType::VirtualGpu => GpuKind::Virtual,
        wgpu::DeviceType::Cpu => GpuKind::Cpu,
        wgpu::DeviceType::Other => GpuKind::Other,
    };
    GpuInfo::new(backend, info.name, kind, info.driver, GpuPresent::Canvas)
}

impl Page {
    fn process(&mut self, ctx: &mut Ctx) {
        if !std::mem::replace(&mut self.waker_set, true) {
            self.ui.set_image_waker(ctx.waker());
            channel::set_thread_waker(ctx.waker());
        }
        self.handle_requests(ctx);
        self.handle_windows();
        ctx.fetch_fonts();
        if self.ui.needs_redraw() {
            ctx.request_redraw();
        }
    }

    fn handle_requests(&mut self, ctx: &mut Ctx) {
        for request in self.ui.take_requests() {
            match request {
                PlatformRequest::SetCursor(c) => ctx.set_cursor(c),
                PlatformRequest::SetIme(state) => ctx.set_ime(state),
                PlatformRequest::SetClipboard { kind, text } => ctx.set_clipboard(kind, text),
                PlatformRequest::Paste(kind) => ctx.request_paste(kind),
                PlatformRequest::PasteFiles => ctx.request_paste_files(),
                PlatformRequest::AcceptDrag(wanted) => ctx.accept_drag(wanted),
                PlatformRequest::ReceiveDrop(mime) => ctx.receive_drop(mime),
                PlatformRequest::FinishDrop => ctx.finish_drop(),
                PlatformRequest::SetTitle(t) => ctx.set_title(&t),
                PlatformRequest::SetFullscreen(on) => ctx.set_fullscreen(on),
                PlatformRequest::Close => ctx.close(),
                PlatformRequest::ShowPopup(params) | PlatformRequest::UpdatePopup(params) => {
                    ctx.show_popup(params)
                }
                PlatformRequest::ClosePopup(id) => ctx.close_popup(id),
                // Drags that start here stay in the page, where the core draws them, and the frame of the window is
                // the browser's.
                PlatformRequest::StartDrag(_)
                | PlatformRequest::CancelDrag
                | PlatformRequest::CloseDragIcon
                | PlatformRequest::StartMove
                | PlatformRequest::StartResize(_)
                | PlatformRequest::Minimize
                | PlatformRequest::SetMaximized(_)
                | PlatformRequest::ShowWindowMenu
                | PlatformRequest::Layer(_) => {}
            }
        }
    }

    /// What was asked of windows: there is only this one.
    fn handle_windows(&mut self) {
        for request in window::take_opens() {
            log::error!("a page has only one window: another wasn't opened");
            // Whoever opened it hears that it closed.
            Ui::open(request).close();
        }
        for request in window::take_spawns() {
            log::error!("a page has only one window: another wasn't opened");
            Ui::open(request.start()).close();
        }
        if !window::take_threads().is_empty() {
            log::error!("a page has only one thread: another wasn't started");
        }
        loop {
            let commands = window::take_commands();
            if commands.is_empty() {
                break;
            }
            for (id, command) in commands {
                if id == self.ui.window() {
                    self.ui.apply(command);
                } else if command == Command::Close {
                    window::stop_root(id);
                }
            }
        }
    }

    /// Whether the first frame should come later, with its fonts.
    fn waits_for_fonts(&mut self, ctx: &mut Ctx) -> bool {
        let Some(by) = self.first_by else {
            return false;
        };
        let left = by - ctx.now_ms();
        if left > 0.0 && (self.css_loading.get() || text::fonts_loading()) {
            // What comes wakes this before.
            ctx.request_redraw_after(Duration::from_secs_f64(left / 1000.0));
            return true;
        }
        self.first_by = None;
        if !self.css_loading.get() && !text::has_fonts() {
            log::error!("no text can show without fonts: see `App::web_fonts` and `register_font`");
        }
        false
    }
}

impl WebHandler for Page {
    fn event(&mut self, ctx: &mut Ctx, event: WindowEvent) {
        self.ui.handle_event(event);
        self.process(ctx);
    }

    fn frame(&mut self, ctx: &mut Ctx, now: Instant) {
        if self.drawing.is_none()
            && let Some(drawing) = self.made.borrow_mut().take()
        {
            self.ui.set_gpu_info(gpu_info(&drawing.0));
            self.drawing = Some(drawing);
        }
        let begin = anti_webui_web::now_ms();
        self.ui.animate(now);
        self.ui.update();
        self.handle_requests(ctx);
        self.handle_windows();
        // The layout says which ones.
        ctx.fetch_fonts();
        if self.waits_for_fonts(ctx) {
            return;
        }
        let Some((gpu, renderer)) = &mut self.drawing else {
            // Its coming wakes this.
            return;
        };
        let mut frame = self.ui.paint_frame(now);
        let mut layers = vec![Layer {
            target: 0,
            at: PointI::default(),
            scene: frame.window,
        }];
        for (id, at) in ctx.popup_corners() {
            if let Some(i) = frame.popups.iter().position(|(p, _)| *p == id) {
                layers.push(Layer {
                    target: id.0,
                    at,
                    scene: frame.popups.swap_remove(i).1,
                });
            }
        }
        let painted = anti_webui_web::now_ms();
        let drawn = renderer.draw(gpu, layers);
        if self.stats {
            let end = anti_webui_web::now_ms();
            let shown = if drawn.presented { 1.0 } else { 0.0 };
            let frame = [
                begin,
                painted - begin,
                end - painted,
                drawn.pixels as f64,
                shown,
            ];
            anti_webui_web::record("antiwebui_frames", &frame);
        }
        if self.ui.animating() || drawn.retry {
            ctx.request_redraw();
        }
    }

    fn deadline(&mut self, now: Instant) -> Option<Instant> {
        self.ui.next_deadline(now)
    }

    fn timer(&mut self, ctx: &mut Ctx, now: Instant) {
        self.ui.tick(now);
        self.process(ctx);
    }

    fn woken(&mut self, ctx: &mut Ctx) {
        self.ui.poll_images();
        self.process(ctx);
        if self.first_by.is_some() || self.drawing.is_none() {
            ctx.request_redraw();
        }
    }
}
