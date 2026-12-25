//! Runs AntiWebUI in a browser, compiled to WebAssembly: the page is the window, with a `<canvas>`
//! over all of it. See `docs/design/42-platform-web.md`.
//!
//! What the browser tells of is turned into [`WindowEvent`]s for a [`WebHandler`], which asks for
//! things through a [`Ctx`]. Nothing here is for programs.
//!
//! [`WindowEvent`]: anti_webui_core::event::WindowEvent
#![cfg(target_arch = "wasm32")]

mod clipboard;
mod files;
mod fonts;
mod input;
mod keyboard;
mod log;
mod page;
mod popup;
mod text_input;

pub use fonts::load_css;
pub use page::{Ctx, WebHandler, open, wake};
pub use wasm_bindgen_futures::spawn_local as spawn;
pub use web_sys;

use anti_webui_core::time::Instant;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

pub(crate) fn window() -> web_sys::Window {
    web_sys::window().expect("there is a window outside of workers")
}

pub(crate) fn document() -> web_sys::Document {
    window().document().expect("a window has a document")
}

/// Milliseconds since the page began to load.
pub fn now_ms() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

/// The moment of a time stamp of the browser's.
pub(crate) fn instant_of(ms: f64) -> Instant {
    let ago = (now_ms() - ms).clamp(0.0, 1000.0);
    let now = Instant::now();
    now.checked_sub(std::time::Duration::from_secs_f64(ago / 1000.0))
        .unwrap_or(now)
}

/// Calls `f` for every event of a name, for as long as the page is there.
pub(crate) fn listen<E: JsCast + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    f: impl Fn(E) + 'static,
) {
    let f = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| f(e.unchecked_into()));
    let options = web_sys::AddEventListenerOptions::new();
    // Listeners for wheels on the window can't take events over unless they say so.
    options.set_passive(false);
    let added = target.add_event_listener_with_callback_and_add_event_listener_options(
        name,
        f.as_ref().unchecked_ref(),
        &options,
    );
    if added.is_err() {
        ::log::error!("can't listen for {name}");
    }
    f.forget();
}

/// Logs panics and what is logged, unless the program does, and says what the UI needs to know of
/// the system. To call first.
pub fn start() {
    log::install();
    let navigator = window().navigator();
    if let Some(language) = navigator.language() {
        anti_webui_core::text::set_user_locale(language);
    }
    let platform = navigator.platform().unwrap_or_default();
    let apple = ["Mac", "iPhone", "iPad", "iPod"];
    anti_webui_core::event::set_apple_keys(apple.iter().any(|a| platform.starts_with(a)));
    fonts::fetch_pictures_by_path();
    text_input::find_words_with_the_browser();
}

/// A value from the address of the page: `webgl` for `key` in `?key=webgl`.
pub fn query(key: &str) -> Option<String> {
    let search = window().location().search().ok()?;
    let pairs = search.trim_start_matches('?').split('&');
    let value = pairs.filter_map(|p| p.split_once('=')).find(|p| p.0 == key);
    value.map(|(_, v)| v.to_owned())
}

/// Shows a line of text on the page itself, for when the UI can't.
pub fn show_message(text: &str) {
    let document = document();
    if let (Some(body), Ok(p)) = (document.body(), document.create_element("p")) {
        p.set_text_content(Some(text));
        let style = "position:fixed;inset:0;margin:auto;height:max-content;padding:1em;\
                     text-align:center;font:16px sans-serif";
        let _ = p.set_attribute("style", style);
        let _ = body.append_child(&p);
    }
}

/// Adds numbers to a list that scripts and the console see by `name`.
pub fn record(name: &str, numbers: &[f64]) {
    let (window, name) = (window(), JsValue::from(name));
    let list = js_sys::Reflect::get(&window, &name).ok();
    let list = list.and_then(|l| l.dyn_into::<js_sys::Array>().ok());
    let list = list.unwrap_or_else(|| {
        let list = js_sys::Array::new();
        let _ = js_sys::Reflect::set(&window, &name, &list);
        list
    });
    list.push(&js_sys::Float64Array::from(numbers));
}
