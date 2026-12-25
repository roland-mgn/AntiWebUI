//! Input methods. Browsers only have them for elements text is typed in, so there is one that isn't
//! seen where the caret is, and what is composed in it goes to the UI. `EditContext`, which is made
//! for this, is only in Chromium.

use crate::page::{deliver, with_ctx};
use crate::{document, listen};
use anti_webui_core::event::{ImeUpdate, WindowEvent};
use anti_webui_core::platform::{ImePurpose, ImeState};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{CompositionEvent, HtmlTextAreaElement, InputEvent};

pub struct TextInput {
    element: HtmlTextAreaElement,
    on: bool,
}

impl TextInput {
    pub fn new() -> Self {
        let document = document();
        let element: HtmlTextAreaElement = document
            .create_element("textarea")
            .expect("a text area can be made")
            .unchecked_into();
        for (name, value) in [
            ("autocapitalize", "off"),
            ("autocomplete", "off"),
            ("autocorrect", "off"),
            ("spellcheck", "false"),
            ("tabindex", "-1"),
            ("aria-hidden", "true"),
            // Not `display: none`, which can't have the focus. The canvas is over it.
            (
                "style",
                "position:fixed;left:0;top:0;width:1px;height:1em;padding:0;border:0;\
                 outline:none;resize:none;opacity:0;overflow:hidden;white-space:pre;z-index:-1",
            ),
        ] {
            let _ = element.set_attribute(name, value);
        }
        if let Some(body) = document.body() {
            let _ = body.append_child(&element);
        }
        Self { element, on: false }
    }

    /// Follows the caret, or stops taking text.
    pub fn set(&mut self, ime: Option<ImeState>, scale: f64) {
        let Some(ime) = ime else {
            if std::mem::replace(&mut self.on, false) {
                let _ = self.element.blur();
                self.element.set_value("");
            }
            return;
        };
        let style = self.element.style();
        let r = ime.cursor_rect;
        for (name, v) in [("left", r.x), ("top", r.y), ("font-size", r.height)] {
            let _ = style.set_property(name, &format!("{}px", v as f64 / scale));
        }
        let mode = match ime.purpose {
            ImePurpose::Normal | ImePurpose::Password => "text",
            ImePurpose::Number => "decimal",
            ImePurpose::Email => "email",
            ImePurpose::Url => "url",
        };
        let _ = self.element.set_attribute("inputmode", mode);
        if !std::mem::replace(&mut self.on, true) {
            let _ = self.element.focus();
        }
    }
}

/// The byte a position in UTF-16 is at.
fn byte_of(text: &str, utf16: u32) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += c.len_utf16() as u32;
    }
    text.len()
}

pub fn listen_to(input: &TextInput) {
    let element = &input.element;
    let area = element.clone();
    listen(element, "input", move |e: InputEvent| {
        let text = area.value();
        if e.is_composing() {
            let at = |v: Result<Option<u32>, JsValue>| v.ok().flatten().map(|v| byte_of(&text, v));
            let caret = at(area.selection_start()).zip(at(area.selection_end()));
            deliver(WindowEvent::Ime(ImeUpdate {
                preedit: (!text.is_empty()).then(|| (text.clone(), caret)),
                ..Default::default()
            }));
        } else if !text.is_empty() {
            // Not a key: an accented letter, dictation, or the system's list of emoji.
            area.set_value("");
            commit(text);
        }
    });
    let area = element.clone();
    listen(element, "compositionend", move |e: CompositionEvent| {
        area.set_value("");
        commit(e.data().unwrap_or_default());
    });
}

/// Text that is final. Empty takes back what was composed.
fn commit(text: String) {
    deliver(WindowEvent::Ime(ImeUpdate {
        commit: (!text.is_empty()).then_some(text),
        ..Default::default()
    }));
    // The caret is told of only when it moves, and what was typed is gone from the element.
    let _ = with_ctx(|ctx| ctx.request_redraw());
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Intl)]
    type Segmenter;
    #[wasm_bindgen(constructor, js_namespace = Intl, catch)]
    fn new(locales: &JsValue, options: &JsValue) -> Result<Segmenter, JsValue>;
    #[wasm_bindgen(method)]
    fn segment(this: &Segmenter, text: &str) -> JsValue;
}

/// Words in Japanese, Chinese, Thai and the like are found with the dictionaries of the browser.
pub fn find_words_with_the_browser() {
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"granularity".into(), &"word".into());
    let Ok(segmenter) = Segmenter::new(&JsValue::UNDEFINED, &options) else {
        return;
    };
    anti_webui_core::text::set_word_segmenter(Rc::new(move |text| {
        let segments = js_sys::Array::from(&segmenter.segment(text));
        segments
            .iter()
            .filter_map(|s| js_sys::Reflect::get(&s, &"index".into()).ok()?.as_f64())
            .map(|index| byte_of(text, index as u32))
            .collect()
    }));
}
