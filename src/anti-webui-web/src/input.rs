//! The mouse and its wheel, and touchpads.

use crate::keyboard::mouse_modifiers;
use crate::listen;
use crate::page::{deliver, with_ctx};
use anti_webui_core::event::{PinchPhase, PointerButton, ScrollPhase, ScrollSource, WindowEvent};
use anti_webui_core::geometry::PointF;
use web_sys::{Event, HtmlCanvasElement, MouseEvent, WheelEvent};

pub fn position(e: &MouseEvent) -> PointF {
    let scale = with_ctx(|ctx| ctx.scale).unwrap_or(1.0);
    // The canvas begins at the corner of the page. `client_x` is whole pixels in web-sys, which
    // the browser rounds; these aren't.
    let exact = |name: &str, whole: i32| {
        js_sys::Reflect::get(e, &name.into())
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(whole as f64)
    };
    PointF::new(
        (exact("clientX", e.client_x()) * scale) as f32,
        (exact("clientY", e.client_y()) * scale) as f32,
    )
}

pub fn listen_to(canvas: &HtmlCanvasElement) {
    let window = crate::window();
    // On the window, to hear of drags that go on outside of the page.
    listen(&window, "mousemove", |e: MouseEvent| {
        deliver(WindowEvent::PointerMoved {
            position: position(&e),
            modifiers: mouse_modifiers(&e),
        });
    });
    listen(canvas, "mouseenter", |e: MouseEvent| {
        deliver(WindowEvent::PointerEntered {
            position: position(&e),
            modifiers: mouse_modifiers(&e),
        });
    });
    listen(canvas, "mouseleave", |e: MouseEvent| {
        // A drag still has the pointer.
        if e.buttons() == 0 {
            deliver(WindowEvent::PointerLeft);
        }
    });
    let button = |e: MouseEvent, pressed: bool| {
        let button = match e.button() {
            0 => PointerButton::Primary,
            1 => PointerButton::Middle,
            2 => PointerButton::Secondary,
            n => PointerButton::Other(n as u32),
        };
        // Control-click is the secondary button on macOS.
        let button = if button == PointerButton::Primary && e.ctrl_key() && on_apple() {
            PointerButton::Secondary
        } else {
            button
        };
        deliver(WindowEvent::PointerButton {
            position: position(&e),
            button,
            pressed,
            modifiers: mouse_modifiers(&e),
            time: e.time_stamp() as u32,
        });
    };
    listen(canvas, "mousedown", move |e: MouseEvent| {
        // It would take the focus from where text is typed, and scroll with the middle button.
        e.prevent_default();
        button(e, true);
    });
    listen(&window, "mouseup", move |e: MouseEvent| button(e, false));
    listen(canvas, "contextmenu", |e: Event| e.prevent_default());
    listen(canvas, "wheel", wheel);
}

fn on_apple() -> bool {
    use anti_webui_core::event::Modifiers;
    let command = Modifiers {
        logo: true,
        ..Default::default()
    };
    command.primary()
}

fn wheel(e: WheelEvent) {
    let modifiers = mouse_modifiers(&e);
    let position = position(&e);
    let time = e.time_stamp() as u32;
    let old = |name: &str| {
        js_sys::Reflect::get(&e, &name.into())
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    // In 120ths of a notch of a wheel. For touchpads it is three times the distance.
    let (old_x, old_y) = (-old("wheelDeltaX"), -old("wheelDeltaY"));
    let whole = |v: f64| v % 120.0 == 0.0;
    let notched = (old_x != 0.0 || old_y != 0.0)
        && whole(old_x)
        && whole(old_y)
        && (old_x, old_y) != (e.delta_x() * 3.0, e.delta_y() * 3.0);
    // Pinching a touchpad comes as a wheel with Ctrl. With a real wheel it zooms the page, which
    // the browser does.
    if e.ctrl_key() {
        if notched {
            return;
        }
        e.prevent_default();
        for (phase, scale) in [
            (PinchPhase::Began, 1.0),
            (PinchPhase::Moved, (-e.delta_y() / 100.0).exp() as f32),
            (PinchPhase::Ended, 1.0),
        ] {
            deliver(WindowEvent::Pinch {
                position,
                scale,
                modifiers,
                phase,
            });
        }
        return;
    }
    e.prevent_default();
    let (delta_x, delta_y, source) = if notched {
        (old_x / 120.0, old_y / 120.0, ScrollSource::Wheel)
    } else {
        // CSS pixels, or lines or pages in some browsers.
        let unit = match e.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => 16.0,
            WheelEvent::DOM_DELTA_PAGE => 400.0,
            _ => 1.0,
        };
        let k = with_ctx(|ctx| ctx.scale).unwrap_or(1.0) * unit;
        // Inertia is in it already.
        (e.delta_x() * k, e.delta_y() * k, ScrollSource::Unknown)
    };
    deliver(WindowEvent::Scroll {
        position,
        delta_x: delta_x as f32,
        delta_y: delta_y as f32,
        modifiers,
        source,
        phase: ScrollPhase::Single,
        time,
    });
}
