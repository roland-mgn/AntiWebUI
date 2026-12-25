//! Fetching: fonts by the pieces text needs, and pictures given by their path.

use crate::page::wake;
use crate::{document, window};
use anti_webui_core::{background, images, text};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};

async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    body(window().fetch_with_str(url)).await
}

/// What a request that is on its way brings.
async fn body(request: js_sys::Promise) -> Result<Vec<u8>, String> {
    let response = JsFuture::from(request)
        .await
        .map_err(|_| "it can't be reached".to_owned())?;
    let response: web_sys::Response = response.unchecked_into();
    if !response.ok() {
        return Err(format!("status {}", response.status()));
    }
    let buffer = response.array_buffer().map_err(|_| "no body".to_owned())?;
    let buffer = JsFuture::from(buffer).await;
    let buffer = buffer.map_err(|_| "it broke off".to_owned())?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// An address relative to another, as CSS has them.
fn resolve(url: &str, base: &str) -> String {
    web_sys::Url::new_with_base(url, base).map_or_else(|_| url.to_owned(), |u| u.href())
}

/// Fetches style sheets at once, and takes in their rules in the order given.
pub async fn load_css(urls: &[String]) {
    let page = document().base_uri().ok().flatten().unwrap_or_default();
    let requests: Vec<_> = urls
        .iter()
        .map(|url| resolve(url, &page))
        .map(|url| (window().fetch_with_str(&url), url))
        .collect();
    for (request, url) in requests {
        let count = match body(request).await.map(String::from_utf8) {
            Ok(Ok(css)) => text::add_font_faces(&css, |u| resolve(u, &url)),
            Ok(Err(_)) => {
                log::error!("the style sheet at {url} isn't UTF-8");
                continue;
            }
            Err(e) => {
                log::error!("no style sheet from {url}: {e}");
                continue;
            }
        };
        if count == 0 {
            log::error!("no @font-face rules in {url}");
        }
    }
}

thread_local! {
    /// Files that came, for the next time the UI looks.
    static CAME: RefCell<Vec<(usize, Option<Vec<u8>>)>> = const { RefCell::new(Vec::new()) };
}

fn came(id: usize, font: Option<Vec<u8>>) {
    CAME.with(|c| c.borrow_mut().push((id, font)));
    wake();
}

/// Fetches what text needs. It is taken in with [`take_in`].
pub fn fetch_wanted() {
    let files = CAME.with(|c| std::mem::take(&mut *c.borrow_mut()));
    if !files.is_empty() {
        text::fonts_arrived(files);
    }
    for request in text::take_font_requests() {
        spawn_local(async move {
            let id = request.id;
            match fetch(&request.url).await {
                // Unpacking takes a few milliseconds each, and dozens can come at once.
                Ok(data) => background::spawn("anti-webui fonts", move || {
                    came(id, unpack(data, &request.url));
                }),
                Err(e) => {
                    log::error!("no font from {}: {e}", request.url);
                    came(id, None);
                }
            }
        });
    }
}

fn unpack(data: Vec<u8>, url: &str) -> Option<Vec<u8>> {
    if !data.starts_with(b"wOF2") {
        return Some(data);
    }
    let font = wuff::decompress_woff2(&data);
    if font.is_err() {
        log::error!("the font at {url} can't be read");
    }
    font.ok()
}

/// `img("cat.png")` is an address here.
pub fn fetch_pictures_by_path() {
    images::web::set_fetcher(Rc::new(|path, then| {
        let path = path.to_owned();
        spawn_local(async move { then(fetch(&path).await.map(Into::into)) });
    }));
}
