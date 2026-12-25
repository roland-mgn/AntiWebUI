//! Files the page is given, dropped or pasted, and what else is dragged in from outside. A page
//! never learns where a file is: it gets something to read it with (see `docs/design/43-files.md`).

use crate::input::position;
use crate::keyboard::mouse_modifiers;
use crate::page::{Ctx, deliver, with_ctx};
use crate::{listen, window};
use anti_webui_core::event::{DragAction, Modifiers, WindowEvent};
use anti_webui_core::files::{BROWSER_FILES, BrowserFile, ReceivedFile};
use anti_webui_core::geometry::PointF;
use anti_webui_core::images::web::Fetched;
use std::cell::OnceCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{DataTransfer, DataTransferItem, DragEvent, Event, File, Url};

struct PageFile {
    file: File,
    /// Made when it is first asked for. The browser keeps the file for it until it is taken back.
    address: OnceCell<String>,
}

impl BrowserFile for PageFile {
    fn size(&self) -> u64 {
        self.file.size() as u64
    }

    fn read(&self, done: Fetched) {
        let bytes = self.file.array_buffer();
        spawn_local(async move {
            done(match JsFuture::from(bytes).await {
                Ok(buffer) => Ok(js_sys::Uint8Array::new(&buffer).to_vec().into()),
                Err(e) => Err(message(&e)),
            });
        });
    }

    fn address(&self) -> String {
        let make = || Url::create_object_url_with_blob(&self.file).unwrap_or_default();
        self.address.get_or_init(make).clone()
    }
}

impl Drop for PageFile {
    fn drop(&mut self) {
        if let Some(address) = self.address.get() {
            let _ = Url::revoke_object_url(address);
        }
    }
}

/// What an exception says.
fn message(e: &JsValue) -> String {
    match e.dyn_ref::<web_sys::DomException>() {
        Some(e) => e.message(),
        None => format!("{e:?}"),
    }
}

/// The files in what was dropped or pasted, without directories, which can't be read as files. To
/// call in the event, after which they are gone.
pub fn files_of(data: &DataTransfer) -> Vec<ReceivedFile> {
    let items = data.items();
    (0..items.length())
        .filter_map(|i| items.get(i))
        .filter(|item| item.kind() == "file" && !is_directory(item))
        .filter_map(|item| item.get_as_file().ok().flatten())
        .map(|file| {
            let (name, mime) = (file.name(), file.type_());
            let address = OnceCell::new();
            ReceivedFile::from_browser(&name, &mime, Rc::new(PageFile { file, address }))
        })
        .collect()
}

/// Every browser has this, but only with the prefix, and `web-sys` doesn't.
fn is_directory(item: &DataTransferItem) -> bool {
    let get = |of: &JsValue, name: &str| js_sys::Reflect::get(of, &name.into()).ok();
    get(item, "webkitGetAsEntry")
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .and_then(|f| f.call0(item).ok())
        .filter(|entry| entry.is_object())
        .and_then(|entry| get(&entry, "isDirectory")?.as_bool())
        .unwrap_or(false)
}

/// Something dragged in from outside.
#[derive(Default)]
pub struct Incoming {
    /// Where it was last, while it is over the page.
    over: Option<(PointF, Modifiers)>,
    accepted: Option<DragAction>,
    /// What was dropped, until the UI has taken it.
    files: Vec<ReceivedFile>,
    formats: Vec<(String, String)>,
}

fn formats_of(data: &DataTransfer) -> Vec<String> {
    let types = data.types().into_iter().filter_map(|t| t.as_string());
    types
        .map(|t| match t.as_str() {
            "Files" => BROWSER_FILES.to_owned(),
            _ => t,
        })
        .collect()
}

pub fn listen_to() {
    let window = window();
    // Without this the browser would open what is dropped, in place of the page.
    listen(&window, "dragenter", |e: Event| e.prevent_default());
    listen(&window, "dragover", |e: DragEvent| {
        e.prevent_default();
        if let Some(data) = e.data_transfer() {
            dragged_over(&e, &data);
            data.set_drop_effect(match with_ctx(|ctx| ctx.incoming.accepted).flatten() {
                Some(DragAction::Copy) => "copy",
                Some(DragAction::Move) => "move",
                None => "none",
            });
        }
    });
    listen(&window, "dragleave", |e: DragEvent| {
        // Not when it goes from one element to another.
        if e.related_target().is_none() {
            drag_left();
        }
    });
    // The mouse says nothing while something is dragged, so it is over even if nobody said so.
    listen(&window, "mousemove", |_: Event| drag_left());
    listen(&window, "drop", |e: DragEvent| {
        e.prevent_default();
        let Some(data) = e.data_transfer() else {
            return;
        };
        dragged_over(&e, &data);
        let files = files_of(&data);
        let read = |t: String| data.get_data(&t).ok().map(|text| (t, text));
        let formats = formats_of(&data).into_iter().filter_map(read).collect();
        let action = with_ctx(|ctx| {
            (ctx.incoming.files, ctx.incoming.formats) = (files, formats);
            ctx.incoming.accepted
        });
        take_over();
        deliver(match action.flatten() {
            Some(action) => WindowEvent::DragDropped {
                position: position(&e),
                action,
            },
            None => WindowEvent::DragLeft,
        });
    });
}

fn drag_left() {
    if take_over() {
        deliver(WindowEvent::DragLeft);
    }
}

fn take_over() -> bool {
    with_ctx(|ctx| ctx.incoming.over.take().is_some()).unwrap_or(false)
}

/// The browser says so several times a second, moved or not.
fn dragged_over(e: &DragEvent, data: &DataTransfer) {
    let (position, modifiers) = (position(e), mouse_modifiers(e));
    let now = (position, modifiers);
    let was = with_ctx(|ctx| {
        let was = ctx.incoming.over.replace(now);
        if was.is_none() {
            ctx.incoming.accepted = None;
        }
        was
    });
    match was.flatten() {
        None => deliver(WindowEvent::DragEntered {
            position,
            mimes: formats_of(data),
            modifiers,
        }),
        Some(was) if was != now => deliver(WindowEvent::DragMoved {
            position,
            modifiers,
        }),
        Some(_) => {}
    }
}

impl Ctx {
    pub fn accept_drag(&mut self, wanted: Option<(String, DragAction)>) {
        self.incoming.accepted = wanted.map(|(_, action)| action);
    }

    pub fn receive_drop(&mut self, mime: String) {
        let event = if mime == BROWSER_FILES {
            WindowEvent::DropFiles(std::mem::take(&mut self.incoming.files))
        } else {
            let found = self.incoming.formats.iter().find(|(t, _)| *t == mime);
            let bytes = found.map(|(_, text)| text.clone().into_bytes());
            let bytes = bytes.unwrap_or_default();
            WindowEvent::DropData { mime, bytes }
        };
        self.events.push_back(event);
        self.finish_drop();
    }

    pub fn finish_drop(&mut self) {
        self.incoming = Incoming::default();
    }
}
