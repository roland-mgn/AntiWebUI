//! A chat with itself, as a program in a browser and on the desktop from the same code. See
//! `docs/design/42-platform-web.md`.
//!
//! `src/anti-webui/examples/web_chat/build.sh` makes the page in `target/web/web_chat`, and
//! `cargo run --release -p anti-webui --example web_chat` opens it as a window.

use anti_webui::prelude::*;
use std::cell::Cell;

const CHANNELS: [&str; 4] = ["general", "雑談", "rust", "random"];

#[derive(Clone, PartialEq)]
struct Message {
    id: usize,
    from: &'static str,
    text: String,
    files: Vec<ReceivedFile>,
}

/// A file to send, with a number that tells it from others of the same name.
type Attached = (usize, ReceivedFile);

/// Something to scroll through.
fn history(channel: usize) -> Vec<Message> {
    let lines = [
        ("Aoi", "おはようございます！今日もよろしくお願いします 🎉"),
        ("Ren", "Good morning! The build is green again ✅"),
        (
            "Aoi",
            "ブラウザでもそのまま動くんですね。インストールしなくて良いのは便利です。",
        ),
        (
            "Mio",
            "The same code draws this page and the window on my desktop 🖥️",
        ),
        (
            "Ren",
            "昨日の件、もう少し調べてみます。長い文章は幅に合わせて折り返されて、途中で English が混ざっても大丈夫です。",
        ),
        ("Mio", "了解です 👍 1, 2, 3… → done"),
    ];
    let message = |id: usize| {
        let (from, text) = lines[(id + channel) % lines.len()];
        let text = text.to_owned();
        Message {
            id,
            from,
            text,
            files: Vec::new(),
        }
    };
    (0..60).map(message).collect()
}

fn channel_row(i: usize, current: Signal<usize>) -> Div {
    quiet_button(format!("# {}", CHANNELS[i]))
        .justify_start()
        .dyn_style(move |s| {
            if current.get() == i {
                s.bg(theme().selected)
            } else {
                s
            }
        })
        .on_click(move |_| current.set(i))
}

fn size_of(file: &ReceivedFile) -> String {
    match file.size() {
        Some(n) if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        Some(n) if n >= 1 << 10 => format!("{:.1} KB", n as f64 / 1024.0),
        Some(n) => format!("{n} B"),
        None => String::new(),
    }
}

/// A file in a message: a picture shows as it is, and a short text what it says.
fn file_view(file: ReceivedFile) -> Div {
    let about = format!("{}  {}", file.name(), size_of(&file));
    let look = div().flex().flex_col().items_start().gap(4.0).mt(4.0);
    let short = file.mime() == "text/plain" && file.size().is_some_and(|n| n < 4096);
    let says = short.then(|| {
        let says = signal(String::new());
        file.read().then(move |bytes| {
            says.set(match bytes {
                Ok(bytes) => String::from_utf8_lossy(&bytes).trim_end().to_owned(),
                Err(e) => format!("It can't be read: {e}"),
            })
        });
        text(move || says.get())
    });
    let picture = file.is_image().then(|| {
        img(file)
            .max_w(360.0)
            .max_h(240.0)
            .rounded(8.0)
            .object_fit(ObjectFit::Contain)
    });
    look.children(picture).children(says).child(label(about))
}

/// A file about to be sent.
fn attached_view((n, file): Attached, attached: Signal<Vec<Attached>>) -> Div {
    let name = file.name().to_owned();
    let picture = file.is_image().then(|| {
        img(file)
            .w(40.0)
            .h(40.0)
            .rounded(6.0)
            .object_fit(ObjectFit::Cover)
    });
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(8.0)
        .children(picture)
        .child(label(name))
        .child(quiet_button("×").on_click(move |_| attached.update(|a| a.retain(|(m, _)| *m != n))))
}

fn message_row(message: Message, messages: Signal<Vec<Message>>) -> Div {
    let id = message.id;
    let quoted = message.clone();
    let row = div()
        .flex()
        .flex_row()
        .gap(10.0)
        .px(16.0)
        .py(6.0)
        .child(avatar(message.from))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(0.0)
                .child(text(message.from).font_weight(FontWeight(600)))
                .children((!message.text.is_empty()).then(|| text(message.text)))
                .children(message.files.into_iter().map(file_view)),
        );
    context_menu(
        row,
        vec![
            menu_item("Repeat")
                .on_click(move || say(messages, quoted.text.clone(), quoted.files.clone()))
                .into(),
            menu_separator(),
            menu_item("Delete")
                .on_click(move || messages.update(|m| m.retain(|m| m.id != id)))
                .into(),
        ],
    )
}

fn say(messages: Signal<Vec<Message>>, text: String, files: Vec<ReceivedFile>) {
    messages.update(|m| {
        let id = m.last().map_or(0, |m| m.id + 1);
        let from = "You";
        m.push(Message {
            id,
            from,
            text,
            files,
        });
    });
}

fn app() -> Div {
    let current = signal(0usize);
    let channels: Vec<_> = (0..CHANNELS.len()).map(|i| signal(history(i))).collect();
    let messages = move || channels[current.get()];
    let draft = signal(String::new());
    let attached = signal(Vec::<Attached>::new());
    let next = Cell::new(0);
    let dropping = signal(false);
    let dark = signal(true);
    let list = node_ref();
    effect(move || {
        set_theme(if dark.get() {
            Theme::dark()
        } else {
            Theme::light()
        })
    });
    // What is new shows, also when there is less room for it.
    effect({
        let messages = messages.clone();
        move || {
            messages().get();
            attached.with(|_| ());
            list.get();
            list.scroll_to_after_layout(0, i32::MAX);
        }
    });
    let send = {
        let messages = messages.clone();
        move |text: &str| {
            let files: Vec<_> = attached
                .get_untracked()
                .into_iter()
                .map(|(_, f)| f)
                .collect();
            if !text.trim().is_empty() || !files.is_empty() {
                say(untrack(&messages), text.to_owned(), files);
                draft.set(String::new());
                attached.set(Vec::new());
            }
        }
    };
    let over = move || {
        div()
            .absolute()
            .inset(0.0)
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x2f81f7).with_alpha(0.25))
            .child(text("Drop to attach").text_size(24.0))
    };
    // Around everything, so that it takes what is pasted wherever the focus is.
    page()
        .relative()
        .on_files(move |files, _| {
            let number = |f: &ReceivedFile| (next.replace(next.get() + 1), f.clone());
            attached.update(|a| a.extend(files.iter().map(number)));
        })
        .on_drag_hover(move |on| dropping.set(on))
        .child(
            div()
                .flex()
                .flex_row()
                .size_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(2.0)
                        .p(8.0)
                        .w(180.0)
                        .children((0..CHANNELS.len()).map(move |i| channel_row(i, current)))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(8.0)
                                .child(switch(dark))
                                .child(label("Dark")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(0.0)
                        .child(
                            scroll_view()
                                .node_ref(list)
                                .flex_1()
                                .min_h(0.0)
                                .child(for_each(
                                    {
                                        let messages = messages.clone();
                                        move || {
                                            let (channel, list) = (current.get(), messages());
                                            let row = |m| (channel, list, m);
                                            list.get().into_iter().map(row).collect()
                                        }
                                    },
                                    // The numbers alone are the same in every channel, whose rows
                                    // would then stay.
                                    |(channel, _, m)| (*channel, m.id),
                                    |(_, list, m)| message_row(m, list),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(8.0)
                                .p(12.0)
                                .child(show(
                                    move || !attached.with(|a| a.is_empty()),
                                    move || {
                                        div().flex().flex_wrap().gap(12.0).child(for_each(
                                            move || attached.get(),
                                            |(n, _)| *n,
                                            move |a| attached_view(a, attached),
                                        ))
                                    },
                                ))
                                .child(
                                    text_field(draft)
                                        .placeholder("Message")
                                        .w_full()
                                        .on_submit(send),
                                ),
                        ),
                ),
        )
        .child(show(move || dropping.get(), over))
}

fn main() {
    App::new()
        .title("Chat")
        .size(900, 640)
        .web_fonts("fonts/noto-sans-jp/index.css")
        .web_fonts("fonts/noto-sans-mono/index.css")
        .web_fonts("fonts/twemoji/twemoji.css")
        .run(app)
        .unwrap();
}
