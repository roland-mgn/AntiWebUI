//! Files that are pasted and dropped. See `docs/design/43-files.md`.

use anti_webui_core::Ui;
use anti_webui_core::event::*;
use anti_webui_core::geometry::{PointF, Scale, SizeI};
use anti_webui_core::platform::PlatformRequest;
use anti_webui_core::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

type Got = Rc<RefCell<Vec<String>>>;

fn mount<V: IntoView>(f: impl FnOnce() -> V) -> Ui {
    let mut ui = Ui::new(f);
    ui.handle_event(WindowEvent::Resized {
        size: SizeI::new(800, 600),
        scale: Scale::ONE,
    });
    ui.handle_event(WindowEvent::Focused(true));
    ui.set_platform_drag(true);
    ui.update();
    ui
}

/// Takes files and writes down how they came.
fn taking(got: &Got, name: &'static str) -> Div {
    let got = got.clone();
    div().on_files(move |files, from| {
        let how = match from {
            FilesFrom::Paste => "pasted",
            FilesFrom::Drop(e) => match e.action {
                DragAction::Copy => "dropped",
                DragAction::Move => "moved",
            },
        };
        for f in files {
            let line = format!("{name}: {how} {} {}", f.name(), f.mime());
            got.borrow_mut().push(line);
        }
    })
}

fn paste_key(ui: &mut Ui) -> Vec<PlatformRequest> {
    ui.take_requests();
    ui.handle_event(WindowEvent::Key(KeyEvent {
        key: Key::Character("v".into()),
        text: None,
        modifiers: Modifiers {
            ctrl: !cfg!(target_os = "macos"),
            logo: cfg!(target_os = "macos"),
            ..Default::default()
        },
        pressed: true,
        repeat: false,
    }));
    ui.update();
    let mut requests = ui.take_requests();
    requests.retain(|r| matches!(r, PlatformRequest::Paste(_) | PlatformRequest::PasteFiles));
    requests
}

fn picture() -> ReceivedFile {
    ReceivedFile::from_bytes("image.png", "image/png", vec![1, 2, 3])
}

fn pasted_text(text: &str) -> WindowEvent {
    WindowEvent::Paste {
        kind: ClipboardKind::Clipboard,
        text: text.into(),
    }
}

fn drag(ui: &mut Ui, mimes: &[&str]) -> Vec<PlatformRequest> {
    ui.take_requests();
    let position = PointF::new(10.0, 10.0);
    ui.handle_event(WindowEvent::DragEntered {
        position,
        mimes: mimes.iter().map(|m| m.to_string()).collect(),
        modifiers: Modifiers::default(),
    });
    let action = DragAction::Copy;
    ui.handle_event(WindowEvent::DragDropped { position, action });
    let mut requests = ui.take_requests();
    requests.retain(|r| {
        matches!(
            r,
            PlatformRequest::AcceptDrag(_) | PlatformRequest::ReceiveDrop(_)
        )
    });
    requests
}

fn accepts_and_reads(mime: &str) -> [PlatformRequest; 2] {
    [
        PlatformRequest::AcceptDrag(Some((mime.into(), DragAction::Copy))),
        PlatformRequest::ReceiveDrop(mime.into()),
    ]
}

#[test]
fn a_picture_pasted_in_an_input_goes_to_what_takes_files_around_it() {
    let got = Got::default();
    let (value, field) = (signal(String::new()), node_ref());
    let mut ui = mount(|| {
        taking(&got, "outer")
            .child(taking(&got, "inner").child(text_input().node_ref(field).value(value)))
    });
    field.focus();
    ui.update();
    assert_eq!(paste_key(&mut ui), [PlatformRequest::PasteFiles]);
    ui.handle_event(WindowEvent::PasteFiles(vec![picture()]));
    assert_eq!(*got.borrow(), ["inner: pasted image.png image/png"]);
    // Text still goes into the input.
    paste_key(&mut ui);
    ui.handle_event(pasted_text("words"));
    assert_eq!(value.get_untracked(), "words");
    assert_eq!(got.borrow().len(), 1);
    // Files nobody asked for go nowhere.
    ui.handle_event(WindowEvent::PasteFiles(vec![picture()]));
    assert_eq!(got.borrow().len(), 1);
}

#[test]
fn with_nothing_focused_the_outermost_node_takes_what_is_pasted() {
    let got = Got::default();
    let mut ui = mount(|| {
        div()
            .child(text("a"))
            .child(taking(&got, "root").child(taking(&got, "inner")))
            .child(taking(&got, "second"))
    });
    assert_eq!(paste_key(&mut ui), [PlatformRequest::PasteFiles]);
    ui.handle_event(WindowEvent::PasteFiles(vec![picture()]));
    assert_eq!(*got.borrow(), ["root: pasted image.png image/png"]);
    // Text has nowhere to go.
    paste_key(&mut ui);
    ui.handle_event(pasted_text("words"));
    assert_eq!(got.borrow().len(), 1);
}

#[test]
fn nothing_changes_where_files_are_not_taken() {
    let field = node_ref();
    let value = signal("kept".to_owned());
    let mut ui = mount(|| div().child(text_input().node_ref(field).value(value)));
    assert_eq!(paste_key(&mut ui), []);
    field.focus();
    ui.update();
    let text = PlatformRequest::Paste(ClipboardKind::Clipboard);
    assert_eq!(paste_key(&mut ui), [text]);
    // An empty clipboard doesn't take out what is selected.
    ui.handle_event(pasted_text(""));
    assert_eq!(value.get_untracked(), "kept");
}

#[test]
fn a_node_that_went_away_is_not_told_of_files() {
    let got = Got::default();
    let (there, field) = (signal(true), node_ref());
    let g = got.clone();
    let mut ui = mount(move || {
        div().child(show(
            move || there.get(),
            move || taking(&g, "gone").child(text_input().node_ref(field)),
        ))
    });
    field.focus();
    ui.update();
    assert_eq!(paste_key(&mut ui), [PlatformRequest::PasteFiles]);
    there.set(false);
    ui.update();
    ui.handle_event(WindowEvent::PasteFiles(vec![picture()]));
    assert!(got.borrow().is_empty());
}

#[test]
fn dropped_files_are_copied_even_over_an_input_that_would_take_their_names() {
    let got = Got::default();
    let value = signal(String::new());
    let mut ui = mount(|| taking(&got, "chat").child(text_input().w(200.0).h(100.0).value(value)));
    let requests = drag(&mut ui, &["text/plain", "text/uri-list"]);
    assert_eq!(requests, accepts_and_reads("text/uri-list"));
    ui.handle_event(WindowEvent::DropData {
        mime: "text/uri-list".into(),
        bytes: b"file:///tmp/a%20b.jpg\r\nfile:///tmp/c\r\n".to_vec(),
    });
    assert_eq!(
        *got.borrow(),
        [
            "chat: dropped a b.jpg image/jpeg",
            "chat: dropped c application/octet-stream"
        ]
    );
    // Text alone is for the input.
    assert_eq!(
        drag(&mut ui, &["text/plain"]),
        accepts_and_reads("text/plain")
    );
    ui.handle_event(WindowEvent::DropData {
        mime: "text/plain".into(),
        bytes: b"words".to_vec(),
    });
    assert_eq!(value.get_untracked(), "words");
    assert_eq!(got.borrow().len(), 2);
}

#[test]
fn a_picture_dragged_out_of_a_page_comes_as_a_file() {
    let got = Got::default();
    let mut ui = mount(|| taking(&got, "chat").w(200.0).h(100.0));
    let requests = drag(&mut ui, &["text/uri-list", "text/html", "image/png"]);
    assert_eq!(requests, accepts_and_reads("image/png"));
    ui.handle_event(WindowEvent::DropData {
        mime: "image/png".into(),
        bytes: vec![1, 2, 3],
    });
    assert_eq!(*got.borrow(), ["chat: dropped image.png image/png"]);
    // The address of a link is no file.
    let link = drag(&mut ui, &["text/uri-list", "text/html", "text/plain"]);
    assert!(link.is_empty());
}

#[test]
fn files_in_a_browser_come_as_they_are() {
    let got = Got::default();
    let hovering = signal(Vec::new());
    let mut ui = mount(|| {
        taking(&got, "chat")
            .w(200.0)
            .h(100.0)
            .on_drag_hover(move |on| hovering.update(|h| h.push(on)))
    });
    let mime = anti_webui_core::files::BROWSER_FILES;
    assert_eq!(drag(&mut ui, &[mime]), accepts_and_reads(mime));
    ui.handle_event(WindowEvent::DropFiles(vec![picture()]));
    assert_eq!(*got.borrow(), ["chat: dropped image.png image/png"]);
    assert_eq!(hovering.get_untracked(), [true, false]);
    assert!(dragged::<ExternalDrag>().is_none());
}

#[test]
fn a_file_is_read_wherever_it_is() {
    let dir = std::env::temp_dir().join(format!("anti-webui-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.txt");
    std::fs::write(&path, "on disk").unwrap();
    let read = Rc::new(RefCell::new(Vec::new()));
    let mut ui = mount(div);
    let files = [
        ReceivedFile::from_path(&path),
        ReceivedFile::from_bytes("b.txt", "", *b"in memory"),
        ReceivedFile::from_path(dir.join("nothing")),
        ReceivedFile::from_path(&dir),
    ];
    let sizes: Vec<_> = files.iter().map(ReceivedFile::size).collect();
    assert_eq!(sizes, [Some(7), Some(9), None, None]);
    assert_eq!(files[0].path(), Some(&*path));
    for (i, file) in files.iter().enumerate() {
        let read = read.clone();
        file.read().then(move |bytes| {
            let text = bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
            read.borrow_mut().push((i, text.ok()));
        });
    }
    ui.wait_for_images(std::time::Duration::from_secs(5));
    ui.update();
    let mut read = read.take();
    read.sort();
    std::fs::remove_dir_all(&dir).unwrap();
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        read,
        [
            (0, some("on disk")),
            (1, some("in memory")),
            (2, None),
            (3, None)
        ]
    );
}
