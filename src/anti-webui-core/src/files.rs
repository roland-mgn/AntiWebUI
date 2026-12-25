//! Files that come from outside, pasted or dropped, and what is read off a clipboard for them. See
//! `docs/design/43-files.md`.

use crate::drag::{DropEvent, FILES_MIME, files_of_uri_list};
use crate::event::{ClipboardKind, WindowEvent};
use crate::task::{Task, task};
use crate::view::IntoImageSource;
use anti_webui_style::ImageSource;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Text on a clipboard, the best first.
const TEXT_FORMATS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

/// Files dropped in a browser, which come as [`WindowEvent::DropFiles`] rather than as bytes.
#[doc(hidden)]
pub const BROWSER_FILES: &str = "application/x-antiwebui-files";

/// What a browser knows of a file, which it reads only when asked.
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub trait BrowserFile {
    fn size(&self) -> u64;
    fn read(&self, done: crate::images::web::Fetched);
    /// An address the page can fetch it from, for as long as this is there.
    fn address(&self) -> String;
}

#[derive(Clone)]
enum Source {
    Path(Arc<Path>),
    Bytes(Arc<[u8]>),
    #[cfg(target_arch = "wasm32")]
    Browser(std::rc::Rc<dyn BrowserFile>),
}

/// A file handed to the program: pasted or dropped, a copied picture among them. It is a file of
/// the system, something in memory or, in a browser, what the page was given; all are read the same
/// way. Cheap to clone. See [`Div::on_files`](crate::view::Div::on_files).
///
/// It is an image source: `img(file)` shows it.
#[derive(Clone)]
pub struct ReceivedFile {
    name: Arc<str>,
    mime: Arc<str>,
    source: Source,
}

impl ReceivedFile {
    /// A file of the system. Its type goes by its name.
    pub fn from_path(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name: Arc<str> = name.to_string_lossy().into();
        Self {
            mime: mime_of_name(&name).into(),
            name,
            source: Source::Path(path.into()),
        }
    }

    /// Something in memory. With an empty `mime` its type goes by its name.
    pub fn from_bytes(name: &str, mime: &str, bytes: impl Into<Arc<[u8]>>) -> Self {
        Self {
            name: name.into(),
            mime: if mime.is_empty() {
                mime_of_name(name).into()
            } else {
                mime.into()
            },
            source: Source::Bytes(bytes.into()),
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[doc(hidden)]
    pub fn from_browser(name: &str, mime: &str, file: std::rc::Rc<dyn BrowserFile>) -> Self {
        Self {
            source: Source::Browser(file),
            ..Self::from_bytes(name, mime, Vec::new())
        }
    }

    /// Its name without where it is. A copied picture has none of its own and is `image.png` or the
    /// like.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its MIME type, as far as that is known without reading it: `application/octet-stream`
    /// otherwise.
    pub fn mime(&self) -> &str {
        &self.mime
    }

    /// Whether its type says it is a picture. Not every kind can be shown.
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }

    /// Its size in bytes, to look at before reading it. `None` for a directory and for what isn't
    /// there.
    pub fn size(&self) -> Option<u64> {
        match &self.source {
            Source::Path(path) => std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len()),
            Source::Bytes(bytes) => Some(bytes.len() as u64),
            #[cfg(target_arch = "wasm32")]
            Source::Browser(file) => Some(file.size()),
        }
    }

    /// Where it is, if it is a file of the system: never in a browser, nor for a copied picture.
    pub fn path(&self) -> Option<&Path> {
        match &self.source {
            Source::Path(path) => Some(path),
            _ => None,
        }
    }

    /// Reads all of it without holding up the UI. The error is for people to read.
    ///
    /// ```no_run
    /// # use anti_webui_core::prelude::*;
    /// # fn upload(name: &str, bytes: &[u8]) {}
    /// div().on_files(|files, _| {
    ///     for file in files {
    ///         let name = file.name().to_owned();
    ///         file.read().then(move |bytes| match bytes {
    ///             Ok(bytes) => upload(&name, &bytes),
    ///             Err(e) => eprintln!("{name}: {e}"),
    ///         });
    ///     }
    /// });
    /// ```
    pub fn read(&self) -> Task<Result<Arc<[u8]>, String>> {
        match &self.source {
            Source::Path(path) => {
                let path = path.clone();
                task(move || match std::fs::read(path) {
                    Ok(bytes) => Ok(bytes.into()),
                    Err(e) => Err(e.to_string()),
                })
            }
            Source::Bytes(bytes) => Task::ready(Ok(bytes.clone())),
            #[cfg(target_arch = "wasm32")]
            Source::Browser(file) => {
                let (task, done) = Task::pending();
                file.read(Box::new(move |bytes| done.complete(bytes)));
                task
            }
        }
    }
}

impl std::fmt::Debug for ReceivedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("ReceivedFile");
        s.field("name", &self.name).field("mime", &self.mime);
        if let Some(path) = self.path() {
            s.field("path", &path);
        }
        s.finish_non_exhaustive()
    }
}

/// The same file, or the same memory.
impl PartialEq for ReceivedFile {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.source, &other.source) {
            (Source::Path(a), Source::Path(b)) => a == b,
            (Source::Bytes(a), Source::Bytes(b)) => Arc::ptr_eq(a, b),
            #[cfg(target_arch = "wasm32")]
            (Source::Browser(a), Source::Browser(b)) => std::rc::Rc::ptr_eq(a, b),
            _ => false,
        };
        same && self.name == other.name && self.mime == other.mime
    }
}

impl IntoImageSource for ReceivedFile {
    fn into_image_source(self) -> Box<dyn Fn() -> ImageSource> {
        // The closure keeps the file, whose address in a browser goes with it.
        Box::new(move || match &self.source {
            Source::Path(path) => ImageSource::Path(path.clone()),
            Source::Bytes(bytes) => ImageSource::Bytes(bytes.clone()),
            #[cfg(target_arch = "wasm32")]
            Source::Browser(file) => file.address().into(),
        })
    }
}

/// How files came. See [`Div::on_files`](crate::view::Div::on_files).
#[derive(Debug)]
pub enum FilesFrom {
    /// With the keys for pasting.
    Paste,
    /// Dropped, there.
    Drop(DropEvent),
}

/// `text/uri-list` for files of the system, which is how backends hand over dropped ones.
#[doc(hidden)]
pub fn uri_list<P: AsRef<Path>>(files: impl IntoIterator<Item = P>) -> String {
    crate::drag::uri_list(files)
}

/// The type of a file by the end of its name, for what is commonly passed around.
fn mime_of_name(name: &str) -> &'static str {
    let end = name.rsplit_once('.').map_or("", |(_, e)| e);
    match end.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "js" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        _ => "application/octet-stream",
    }
}

/// The name in `application/octet-stream;name="a.png"`, which is how Chromium offers the picture
/// being dragged out of a page.
fn named_contents(format: &str) -> Option<&str> {
    let name = format.strip_prefix("application/octet-stream;name=")?;
    let name = name.trim_matches('"');
    let name = name.rsplit(['/', '\\']).next()?;
    (!name.is_empty()).then_some(name)
}

/// The picture to take out of these formats: PNG has everything, and what any other is made from
/// when it was copied as pixels.
fn picture_format(formats: &[String]) -> Option<&String> {
    let has = |wanted: &str| formats.iter().find(|m| *m == wanted);
    has("image/png")
        .or_else(|| has("image/webp"))
        .or_else(|| has("image/jpeg"))
        .or_else(|| has("image/gif"))
        .or_else(|| formats.iter().find(|m| m.starts_with("image/")))
}

/// The format to take files in from something dragged that comes in these, if there are any.
pub(crate) fn dragged_files(formats: &[String]) -> Option<String> {
    let has = |wanted: &str| formats.iter().any(|m| m == wanted);
    if has(BROWSER_FILES) {
        return Some(BROWSER_FILES.to_owned());
    }
    // Out of a page, the list has the address of the picture or of a link, not a file.
    let page = has("text/html") || has("text/x-moz-url");
    let list = has(FILES_MIME);
    if list && !page {
        return Some(FILES_MIME.to_owned());
    }
    let picture = picture_format(formats)
        .or_else(|| formats.iter().find(|m| named_contents(m).is_some()))
        .cloned();
    let text = TEXT_FORMATS.iter().any(|t| has(t));
    picture.or_else(|| (list && !text).then(|| FILES_MIME.to_owned()))
}

/// The files in something read in a format that [`dragged_files`] or [`PasteReader`] chose.
pub(crate) fn files_in(format: &str, bytes: &[u8]) -> Vec<ReceivedFile> {
    if format == FILES_MIME {
        let paths: Vec<PathBuf> = files_of_uri_list(bytes);
        return paths.iter().map(ReceivedFile::from_path).collect();
    }
    if bytes.is_empty() {
        return Vec::new();
    }
    if let Some(name) = named_contents(format) {
        return vec![ReceivedFile::from_bytes(name, "", bytes)];
    }
    let end = match format {
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        other => other.strip_prefix("image/").unwrap_or("bin"),
    };
    let name = format!("image.{end}");
    vec![ReceivedFile::from_bytes(&name, format, bytes)]
}

/// What to read off a clipboard, one format after another, when files are wanted: files of the
/// system, or else text, or else a picture. Copied files often come with their names as text, and
/// text out of an office program with a picture of it.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct PasteReader {
    formats: VecDeque<String>,
}

impl PasteReader {
    /// `formats` are what the clipboard has.
    pub fn new(formats: &[String]) -> Self {
        let has = |wanted: &str| formats.iter().any(|m| m == wanted);
        let files = has(FILES_MIME).then(|| FILES_MIME.to_owned());
        let text = TEXT_FORMATS.iter().find(|t| has(t)).map(|t| t.to_string());
        let picture = picture_format(formats).cloned();
        Self {
            formats: [files, text, picture].into_iter().flatten().collect(),
        }
    }

    /// The format to read next. `None` says there is nothing more: it is
    /// [`PasteReader::nothing`].
    pub fn next_format(&mut self) -> Option<String> {
        self.formats.pop_front()
    }

    /// What there is to tell of what was read, unless the next has to be tried.
    pub fn event(format: &str, bytes: &[u8]) -> Option<WindowEvent> {
        if TEXT_FORMATS.contains(&format) {
            let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
            return (!text.is_empty()).then_some(WindowEvent::Paste {
                kind: ClipboardKind::Clipboard,
                text,
            });
        }
        let files = files_in(format, bytes);
        (!files.is_empty()).then_some(WindowEvent::PasteFiles(files))
    }

    pub fn nothing() -> WindowEvent {
        WindowEvent::Paste {
            kind: ClipboardKind::Clipboard,
            text: String::new(),
        }
    }

    /// All of it at once, where reading takes no waiting.
    pub fn read(mut self, mut read: impl FnMut(&str) -> Vec<u8>) -> WindowEvent {
        while let Some(format) = self.next_format() {
            if let Some(event) = Self::event(&format, &read(&format)) {
                return event;
            }
        }
        Self::nothing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formats(of: &[&str]) -> Vec<String> {
        of.iter().map(|m| m.to_string()).collect()
    }

    fn pasted(of: &[(&str, &str)]) -> WindowEvent {
        let names: Vec<&str> = of.iter().map(|(m, _)| *m).collect();
        PasteReader::new(&formats(&names)).read(|m| {
            let found = of.iter().find(|(n, _)| *n == m).expect("it is offered");
            found.1.as_bytes().to_vec()
        })
    }

    fn names(event: &WindowEvent) -> Vec<&str> {
        match event {
            WindowEvent::PasteFiles(files) => files.iter().map(|f| f.name()).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn copied_files_go_before_their_names_as_text() {
        let event = pasted(&[
            ("text/plain", "/tmp/a.png"),
            (
                "text/uri-list",
                "file:///tmp/a.png\r\nfile:///tmp/b%20c.txt\r\n",
            ),
        ]);
        assert_eq!(names(&event), ["a.png", "b c.txt"]);
        let WindowEvent::PasteFiles(files) = event else {
            unreachable!()
        };
        assert!(files[0].is_image() && !files[1].is_image());
        assert_eq!(files[1].path(), Some(Path::new("/tmp/b c.txt")));
    }

    #[test]
    fn text_goes_before_a_picture_of_it() {
        let event = pasted(&[("image/png", "PNG"), ("UTF8_STRING", "a\r\nb")]);
        let text = "a\nb".to_owned();
        let kind = ClipboardKind::Clipboard;
        assert_eq!(event, WindowEvent::Paste { kind, text });
        // An address in place of a file is no file.
        let event = pasted(&[("text/uri-list", "https://a.b/"), ("text/plain", "link")]);
        assert!(matches!(event, WindowEvent::Paste { text, .. } if text == "link"));
    }

    #[test]
    fn a_copied_picture_is_a_file_and_png_is_taken_first() {
        let event = pasted(&[
            ("text/html", "<img>"),
            ("image/bmp", "BMP"),
            ("image/jpeg", "JPEG"),
            ("image/png", "PNG"),
        ]);
        assert_eq!(names(&event), ["image.png"]);
        assert_eq!(names(&pasted(&[("image/jpeg", "J")])), ["image.jpg"]);
        assert_eq!(pasted(&[("image/png", "")]), PasteReader::nothing());
        assert_eq!(pasted(&[]), PasteReader::nothing());
    }

    #[test]
    fn what_is_dragged_out_of_a_page_is_the_picture_and_not_its_address() {
        let of = |f: &[&str]| dragged_files(&formats(f));
        assert_eq!(
            of(&["text/plain", "text/uri-list"]).as_deref(),
            Some("text/uri-list")
        );
        assert_eq!(
            of(&["text/html", "text/uri-list", "image/png", "text/plain"]).as_deref(),
            Some("image/png")
        );
        let contents = "application/octet-stream;name=\"a b.png\"";
        assert_eq!(
            of(&["text/uri-list", "text/html", contents]).as_deref(),
            Some(contents)
        );
        assert_eq!(files_in(contents, b"x")[0].name(), "a b.png");
        assert!(files_in(contents, b"x")[0].is_image());
        // A link.
        assert_eq!(of(&["text/uri-list", "text/plain", "text/html"]), None);
        assert_eq!(of(&["text/plain"]), None);
    }
}
