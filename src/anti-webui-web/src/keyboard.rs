//! Keys. Those the browser needs, to reload or to change tabs, are left to it.

use crate::page::deliver;
use crate::{listen, window};
use anti_webui_core::event::{Key, KeyEvent, Modifiers, NamedKey, WindowEvent};
use web_sys::{KeyboardEvent, MouseEvent};

pub fn mouse_modifiers(e: &MouseEvent) -> Modifiers {
    Modifiers {
        shift: e.shift_key(),
        ctrl: e.ctrl_key(),
        alt: e.alt_key(),
        logo: e.meta_key(),
    }
}

fn modifiers(e: &KeyboardEvent) -> Modifiers {
    // Windows says Ctrl and Alt for AltGr, which types characters.
    let alt_gr = e.get_modifier_state("AltGraph");
    Modifiers {
        shift: e.shift_key(),
        ctrl: e.ctrl_key() && !alt_gr,
        alt: e.alt_key() && !alt_gr,
        logo: e.meta_key(),
    }
}

fn key_of(name: &str) -> Key {
    let named = match name {
        "Enter" => NamedKey::Enter,
        "Tab" => NamedKey::Tab,
        " " => NamedKey::Space,
        "Backspace" => NamedKey::Backspace,
        "Delete" => NamedKey::Delete,
        "Escape" => NamedKey::Escape,
        "ArrowLeft" => NamedKey::ArrowLeft,
        "ArrowRight" => NamedKey::ArrowRight,
        "ArrowUp" => NamedKey::ArrowUp,
        "ArrowDown" => NamedKey::ArrowDown,
        "Home" => NamedKey::Home,
        "End" => NamedKey::End,
        "PageUp" => NamedKey::PageUp,
        "PageDown" => NamedKey::PageDown,
        "Insert" => NamedKey::Insert,
        "Shift" => NamedKey::Shift,
        "Control" => NamedKey::Control,
        "Alt" => NamedKey::Alt,
        "Meta" => NamedKey::Super,
        "CapsLock" => NamedKey::CapsLock,
        _ => {
            if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse().ok()) {
                return Key::Named(NamedKey::F(n));
            }
            // The names of other keys are words.
            let mut chars = name.chars();
            return match (chars.next(), chars.next()) {
                (Some(_), None) => Key::Character(name.into()),
                _ => Key::Unidentified,
            };
        }
    };
    Key::Named(named)
}

/// Whether the browser should do what it does with the key: reload, find its way through tabs and
/// history, print, zoom, and its developer tools.
fn is_for_browser(key: &Key, m: &Modifiers) -> bool {
    match key {
        Key::Named(NamedKey::F(n)) => matches!(n, 5 | 11 | 12),
        Key::Named(NamedKey::Tab) => m.primary() || m.alt || m.logo,
        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => m.alt && !m.word(),
        // Pasting goes through an event of its own, as below.
        Key::Named(NamedKey::Insert) => m.shift,
        Key::Named(_) | Key::Unidentified => false,
        Key::Character(c) if m.primary() => {
            let c = c.to_ascii_lowercase();
            // Copying and pasting go through events of their own.
            "rtwnlpjq+-=0123456789cxv".contains(&c) || (m.shift && c == "i")
        }
        Key::Character(_) => m.logo,
    }
}

pub fn listen_to_keys() {
    for (name, pressed) in [("keydown", true), ("keyup", false)] {
        listen(&window(), name, move |e: KeyboardEvent| key(e, pressed));
    }
}

fn key(e: KeyboardEvent, pressed: bool) {
    // The input method has it. 229 is what a key that ends a composition says in Safari.
    if e.is_composing() || e.key_code() == 229 {
        return;
    }
    let modifiers = modifiers(&e);
    let name = e.key();
    // The first key of an accent: the text area gets the letter once it is whole.
    if name == "Dead" {
        return;
    }
    let key = key_of(&name);
    let text = match &key {
        _ if !pressed || !modifiers.types_text() => None,
        Key::Character(c) => Some(c.clone()),
        Key::Named(NamedKey::Space) => Some(" ".into()),
        _ => None,
    };
    if pressed && !is_for_browser(&key, &modifiers) {
        e.prevent_default();
    }
    deliver(WindowEvent::Key(KeyEvent {
        key,
        text,
        modifiers,
        pressed,
        repeat: e.repeat(),
    }));
}
