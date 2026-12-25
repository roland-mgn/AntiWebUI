//! Windows told of by both foreign-toplevel protocols, by a small compositor in its place.

#![cfg(target_os = "linux")]

use anti_webui_wayland_shell::toplevels;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use wayland_protocols::ext::foreign_toplevel_list::v1::server::{
    ext_foreign_toplevel_handle_v1::{self as ext_handle, ExtForeignToplevelHandleV1 as ExtHandle},
    ext_foreign_toplevel_list_v1::{self as ext_list, ExtForeignToplevelListV1 as ExtList},
};
use wayland_protocols_wlr::foreign_toplevel::v1::server::{
    zwlr_foreign_toplevel_handle_v1::{self as wlr_handle, ZwlrForeignToplevelHandleV1 as Wlr},
    zwlr_foreign_toplevel_manager_v1::{self as wlr_manager, ZwlrForeignToplevelManagerV1 as Wlrs},
};
use wayland_server::backend::ClientData;
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource,
};

#[derive(Default)]
struct Server {
    exts: Option<ExtList>,
    wlrs: Option<Wlrs>,
    ext: Vec<ExtHandle>,
    wlr: Vec<Wlr>,
}

struct NoData;
impl ClientData for NoData {}

/// What the compositor tells; the numbers count the windows of each protocol as they opened.
enum Tell {
    /// A new ext window with its title and identifier, `done`.
    Ext(&'static str, &'static str),
    ExtClosed(usize),
    /// A new wlr window with its title, not `done`.
    Wlr(&'static str),
    WlrTitle(usize, &'static str),
    WlrDone(usize),
    WlrClosed(usize),
}

impl Server {
    fn tell(&mut self, dh: &DisplayHandle, what: Tell) {
        match what {
            Tell::Ext(title, identifier) => {
                let list = self.exts.as_ref().expect("the ext list is bound");
                let client = list.client().unwrap();
                let h = client
                    .create_resource::<ExtHandle, (), Self>(dh, 1, ())
                    .unwrap();
                list.toplevel(&h);
                h.identifier(identifier.into());
                h.title(title.into());
                h.app_id("app".into());
                h.done();
                self.ext.push(h);
            }
            Tell::ExtClosed(i) => self.ext[i].closed(),
            Tell::Wlr(title) => {
                let manager = self.wlrs.as_ref().expect("the wlr manager is bound");
                let client = manager.client().unwrap();
                let h = client.create_resource::<Wlr, (), Self>(dh, 3, ()).unwrap();
                manager.toplevel(&h);
                h.title(title.into());
                h.app_id("app".into());
                self.wlr.push(h);
            }
            Tell::WlrTitle(i, title) => self.wlr[i].title(title.into()),
            Tell::WlrDone(i) => self.wlr[i].done(),
            Tell::WlrClosed(i) => self.wlr[i].closed(),
        }
    }
}

macro_rules! global {
    ($interface:ty, $request:ty, $field:ident) => {
        impl GlobalDispatch<$interface, ()> for Server {
            fn bind(
                state: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$interface>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                state.$field = Some(init.init(new, ()));
            }
        }
        ignore!($interface, $request);
    };
}

macro_rules! ignore {
    ($interface:ty, $request:ty) => {
        impl Dispatch<$interface, ()> for Server {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &$interface,
                _: $request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }
        }
    };
}

global!(ExtList, ext_list::Request, exts);
global!(Wlrs, wlr_manager::Request, wlrs);
ignore!(ExtHandle, ext_handle::Request);
ignore!(Wlr, wlr_handle::Request);

fn serve(socket: ListeningSocket, tells: mpsc::Receiver<Vec<Tell>>) {
    let mut display = Display::<Server>::new().unwrap();
    let mut dh = display.handle();
    dh.create_global::<Server, Wlrs, ()>(3, ());
    dh.create_global::<Server, ExtList, ()>(1, ());
    let mut server = Server::default();
    loop {
        if let Some(stream) = socket.accept().unwrap() {
            dh.insert_client(stream, Arc::new(NoData)).unwrap();
        }
        display.dispatch_clients(&mut server).unwrap();
        for what in tells.try_iter().flatten() {
            server.tell(&dh, what);
        }
        display.flush_clients().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The titles and identifiers of the windows, once the first one's title is `title`.
fn once_first_is(title: &str) -> Vec<(String, Option<String>)> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let all = toplevels().all();
        if all.first().is_some_and(|t| t.title == title) {
            return all.into_iter().map(|t| (t.title, t.identifier)).collect();
        }
        assert!(Instant::now() < end, "no {title} first in {all:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn window(title: &str, identifier: &str) -> (String, Option<String>) {
    (title.into(), Some(identifier.into()))
}

#[test]
fn each_window_is_there_once_and_whole() {
    let path = std::env::temp_dir().join(format!("anti-webui-toplevels-{}", std::process::id()));
    let socket = ListeningSocket::bind_absolute(path.clone()).unwrap();
    // SAFETY: one test in this binary, before anything reads the environment.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &path) };
    let (tell, tells) = mpsc::channel();
    std::thread::spawn(move || serve(socket, tells));
    assert!(toplevels().can_control());
    assert!(toplevels().all().is_empty());

    // On an empty desktop, the ext window first. The new title is told last, so that all before
    // it was read once it is there.
    tell.send(vec![
        Tell::Ext("a", "id-a"),
        Tell::Wlr("a"),
        Tell::WlrDone(0),
        Tell::WlrTitle(0, "a2"),
        Tell::WlrDone(0),
    ])
    .unwrap();
    assert_eq!(once_first_is("a2"), [window("a2", "id-a")]);

    // One not told of in full yet is neither shown nor paired, whatever else is told.
    tell.send(vec![
        Tell::Wlr("half"),
        Tell::Ext("b", "id-b"),
        Tell::WlrTitle(0, "a3"),
        Tell::WlrDone(0),
    ])
    .unwrap();
    assert_eq!(once_first_is("a3"), [window("a3", "id-a")]);
    tell.send(vec![
        Tell::WlrTitle(1, "b"),
        Tell::WlrDone(1),
        Tell::WlrTitle(0, "a4"),
        Tell::WlrDone(0),
    ])
    .unwrap();
    assert_eq!(
        once_first_is("a4"),
        [window("a4", "id-a"), window("b", "id-b")]
    );

    // Closed ones leave nothing behind.
    tell.send(vec![
        Tell::ExtClosed(0),
        Tell::WlrClosed(0),
        Tell::WlrClosed(1),
        Tell::ExtClosed(1),
        Tell::Wlr("c"),
        Tell::WlrDone(2),
        Tell::Ext("c", "id-c"),
        Tell::WlrTitle(2, "c2"),
        Tell::WlrDone(2),
    ])
    .unwrap();
    assert_eq!(once_first_is("c2"), [window("c2", "id-c")]);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("lock"));
}
