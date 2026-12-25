//! The clipboard: text as `CF_UNICODETEXT`, and files and pictures to paste (see "クリップボード" in
//! `docs/design/39-platform-windows.md`).

use anti_webui_core::event::{ClipboardKind, WindowEvent};
use anti_webui_core::files::{PasteReader, ReceivedFile};
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::w;

/// The clipboard, open for as long as this lives.
struct Open;

impl Open {
    /// Opens it; another program may have it open for a moment.
    fn new(hwnd: HWND) -> Option<Self> {
        for _ in 0..5 {
            // SAFETY: our window.
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by `Open::new`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Puts text on the clipboard, with Windows' line ends.
pub(crate) fn set(hwnd: HWND, text: &str) {
    let mut units: Vec<u16> = text
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .collect();
    units.push(0);
    let Some(_open) = Open::new(hwnd) else {
        return;
    };
    // SAFETY: the memory is filled within its size; the clipboard owns it once set.
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) else {
            return;
        };
        let ptr = GlobalLock(memory) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(memory));
            return;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        let _ = GlobalUnlock(memory);
        if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(memory));
        }
    }
}

/// The text on the clipboard, with `\n` for line ends.
pub(crate) fn get(hwnd: HWND) -> Option<String> {
    let format = u32::from(CF_UNICODETEXT.0);
    // SAFETY: plain query.
    unsafe { IsClipboardFormatAvailable(format) }.ok()?;
    let _open = Open::new(hwnd)?;
    // SAFETY: the clipboard's memory, read while it is locked and up to its terminating zero.
    unsafe {
        let data = GetClipboardData(format).ok()?;
        let memory = HGLOBAL(data.0);
        let ptr = GlobalLock(memory) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        let _ = GlobalUnlock(memory);
        Some(text.replace("\r\n", "\n"))
    }
}

/// The files on the clipboard, or else its text, or else its picture.
pub(crate) fn pasted(hwnd: HWND) -> WindowEvent {
    let files = files(hwnd);
    if !files.is_empty() {
        let files = files.iter().map(ReceivedFile::from_path).collect();
        return WindowEvent::PasteFiles(files);
    }
    if let Some(text) = get(hwnd).filter(|t| !t.is_empty()) {
        let kind = ClipboardKind::Clipboard;
        return WindowEvent::Paste { kind, text };
    }
    match picture(hwnd) {
        Some(png) => {
            let file = ReceivedFile::from_bytes("image.png", "image/png", png);
            WindowEvent::PasteFiles(vec![file])
        }
        None => PasteReader::nothing(),
    }
}

fn files(hwnd: HWND) -> Vec<PathBuf> {
    let format = u32::from(CF_HDROP.0);
    // SAFETY: plain query.
    if unsafe { IsClipboardFormatAvailable(format) }.is_err() {
        return Vec::new();
    }
    let Some(_open) = Open::new(hwnd) else {
        return Vec::new();
    };
    // SAFETY: the data of this format is a drop handle, the clipboard's while it is open.
    match unsafe { GetClipboardData(format) } {
        Ok(data) => unsafe { paths_of(HDROP(data.0)) },
        Err(_) => Vec::new(),
    }
}

/// The files of a drop handle.
///
/// # Safety
///
/// The handle has to be valid.
pub(crate) unsafe fn paths_of(drop: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: the buffers are as long as they say, which has room for the terminating zero.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        let path = |i: u32| {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut units = vec![0u16; len + 1];
            let len = DragQueryFileW(drop, i, Some(&mut units)) as usize;
            PathBuf::from(std::ffi::OsString::from_wide(&units[..len]))
        };
        (0..count).map(path).collect()
    }
}

/// The picture on the clipboard as PNG: what browsers and others put there as that, or a bitmap,
/// which is all that Print Screen gives.
fn picture(hwnd: HWND) -> Option<Vec<u8>> {
    // SAFETY: plain query with a constant name.
    let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if png != 0
        && let Some(bytes) = bytes(hwnd, png)
    {
        return Some(bytes);
    }
    png_of_bitmap(&bytes(hwnd, u32::from(CF_DIB.0))?)
}

/// A bitmap without the header of a file, as PNG.
fn png_of_bitmap(bitmap: &[u8]) -> Option<Vec<u8>> {
    use image::codecs::bmp::BmpDecoder;
    use image::{DynamicImage, ImageFormat};
    let decoder = BmpDecoder::new_without_file_header(std::io::Cursor::new(bitmap)).ok()?;
    let picture = DynamicImage::from_decoder(decoder).ok()?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// What is on the clipboard in a format whose data is plain memory.
fn bytes(hwnd: HWND, format: u32) -> Option<Vec<u8>> {
    // SAFETY: plain query.
    unsafe { IsClipboardFormatAvailable(format) }.ok()?;
    let _open = Open::new(hwnd)?;
    // SAFETY: the clipboard's memory, read while it is locked and within its size.
    unsafe {
        let data = GetClipboardData(format).ok()?;
        let memory = HGLOBAL(data.0);
        let ptr = GlobalLock(memory) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, GlobalSize(memory)).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_off_the_clipboard_becomes_png() {
        // BITMAPINFOHEADER of 2x1 pixels of 32 bits, bottom up, and their B, G, R and nothing.
        let mut dib = Vec::new();
        for v in [40u32, 2, 1, 1 | 32 << 16, 0, 8, 0, 0, 0, 0] {
            dib.extend(v.to_le_bytes());
        }
        dib.extend([0, 0, 255, 0, 255, 0, 0, 0]);
        let png = png_of_bitmap(&dib).expect("it is a bitmap");
        let picture = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(picture.into_raw(), [255, 0, 0, 255, 0, 0, 255, 255]);
    }
}
