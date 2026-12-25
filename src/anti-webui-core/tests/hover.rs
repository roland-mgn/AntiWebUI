//! What is hovered when the pointer doesn't move: a window coming up under it, or what is shown
//! changing under it while the keyboard is used, doesn't light anything up until it moves.

use anti_webui_core::Ui;
use anti_webui_core::event::*;
use anti_webui_core::geometry::{PointF, Scale, SizeI};
use anti_webui_core::prelude::*;

fn mount<V: IntoView>(f: impl FnOnce() -> V) -> Ui {
    let mut ui = Ui::new(f);
    ui.handle_event(WindowEvent::Resized {
        size: SizeI::new(200, 200),
        scale: Scale::ONE,
    });
    ui.handle_event(WindowEvent::Focused(true));
    ui.update();
    ui
}

fn entered(ui: &mut Ui, x: f32, y: f32) {
    ui.handle_event(WindowEvent::PointerEntered {
        position: PointF::new(x, y),
        modifiers: Modifiers::default(),
    });
    ui.update();
}

fn moved(ui: &mut Ui, x: f32, y: f32) {
    ui.handle_event(WindowEvent::PointerMoved {
        position: PointF::new(x, y),
        modifiers: Modifiers::default(),
    });
    ui.update();
}

fn key(ui: &mut Ui, key: Key, modifiers: Modifiers) {
    let text = match &key {
        Key::Character(s) => Some(s.clone()),
        _ => None,
    };
    for pressed in [true, false] {
        ui.handle_event(WindowEvent::Key(KeyEvent {
            key: key.clone(),
            text: text.clone(),
            modifiers,
            pressed,
            repeat: false,
        }));
    }
    ui.update();
}

fn button(ui: &mut Ui, x: f32, y: f32, pressed: bool) {
    ui.handle_event(WindowEvent::PointerButton {
        position: PointF::new(x, y),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
        time: 0,
    });
    ui.update();
}

/// Rows 40 high, one after the other, each telling when it is hovered.
fn rows(names: Signal<Vec<u32>>, hovered: Signal<Option<u32>>) -> Div {
    div().flex().flex_col().child(for_each(
        move || names.get(),
        |n| *n,
        move |n| {
            div().h(40.0).w_full().on_hover(move |inside| {
                if inside {
                    hovered.set(Some(n));
                } else if hovered.get_untracked() == Some(n) {
                    hovered.set(None);
                }
            })
        },
    ))
}

#[test]
fn what_comes_up_under_a_still_pointer_is_not_hovered_until_it_moves() {
    let names = signal(vec![1, 2, 3]);
    let hovered = signal(None::<u32>);
    let mut ui = mount(move || rows(names, hovered));

    entered(&mut ui, 50.0, 50.0);
    assert_eq!(hovered.get_untracked(), None, "came up under it");
    moved(&mut ui, 50.0, 50.0);
    assert_eq!(
        hovered.get_untracked(),
        None,
        "a move to where it is isn't one"
    );
    moved(&mut ui, 51.0, 50.0);
    assert_eq!(hovered.get_untracked(), Some(2), "it moved");
}

#[test]
fn a_move_without_coming_in_first_hovers_as_before() {
    let names = signal(vec![1, 2, 3]);
    let hovered = signal(None::<u32>);
    let mut ui = mount(move || rows(names, hovered));

    moved(&mut ui, 50.0, 90.0);
    assert_eq!(hovered.get_untracked(), Some(3));
}

#[test]
fn a_click_without_moving_still_reaches_what_is_under_it() {
    let clicked = signal(0);
    let mut ui = mount(move || {
        div()
            .h(40.0)
            .w_full()
            .on_click(move |_| clicked.update(|n| *n += 1))
    });

    entered(&mut ui, 10.0, 10.0);
    button(&mut ui, 10.0, 10.0, true);
    button(&mut ui, 10.0, 10.0, false);
    assert_eq!(clicked.get_untracked(), 1);
}

#[test]
fn typing_stills_the_pointer_and_what_moves_under_it_is_not_hovered() {
    let names = signal(vec![1, 2, 3]);
    let hovered = signal(None::<u32>);
    let mut ui = mount(move || rows(names, hovered));

    moved(&mut ui, 50.0, 50.0);
    assert_eq!(hovered.get_untracked(), Some(2));

    // Modifiers alone and shortcuts are not typing.
    key(&mut ui, Key::Named(NamedKey::Shift), Modifiers::default());
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    key(&mut ui, Key::Character("c".into()), ctrl);
    assert_eq!(hovered.get_untracked(), Some(2), "still hovered");

    // Typing a filter: the rows move under the pointer, and none of them is taken for pointed at.
    key(&mut ui, Key::Character("a".into()), Modifiers::default());
    assert_eq!(hovered.get_untracked(), Some(2), "it is still under it");
    names.set(vec![2, 1, 3]);
    ui.update();
    assert_eq!(
        hovered.get_untracked(),
        None,
        "what came under it isn't hovered"
    );

    key(
        &mut ui,
        Key::Named(NamedKey::ArrowDown),
        Modifiers::default(),
    );
    assert_eq!(hovered.get_untracked(), None);

    moved(&mut ui, 50.0, 52.0);
    assert_eq!(
        hovered.get_untracked(),
        Some(1),
        "it moved, onto the row now under it"
    );
}

#[test]
fn a_wheel_under_a_still_pointer_is_pointing() {
    let names = signal(vec![1, 2, 3]);
    let hovered = signal(None::<u32>);
    let mut ui = mount(move || rows(names, hovered));

    entered(&mut ui, 50.0, 10.0);
    assert_eq!(hovered.get_untracked(), None);
    ui.handle_event(WindowEvent::Scroll {
        position: PointF::new(50.0, 10.0),
        delta_x: 0.0,
        delta_y: 0.0,
        modifiers: Modifiers::default(),
        source: ScrollSource::Wheel,
        phase: ScrollPhase::Single,
        time: 0,
    });
    ui.update();
    moved(&mut ui, 50.0, 10.0);
    assert_eq!(hovered.get_untracked(), Some(1));
}

#[test]
fn an_edge_that_does_not_wait_is_hovered_as_the_pointer_comes_in() {
    let names = signal(vec![1, 2, 3]);
    let hovered = signal(None::<u32>);
    let edge = signal(false);
    let mut ui = mount(move || {
        div()
            .size_full()
            .on_hover(move |inside| edge.set(inside))
            .hover_at_rest()
            .child(rows(names, hovered))
    });

    entered(&mut ui, 50.0, 50.0);
    assert!(edge.get_untracked(), "it doesn't wait for a move");
    assert_eq!(hovered.get_untracked(), None, "what is in it does");
    moved(&mut ui, 51.0, 50.0);
    assert_eq!(hovered.get_untracked(), Some(2));
    ui.handle_event(WindowEvent::PointerLeft);
    ui.update();
    assert!(!edge.get_untracked());
    assert_eq!(hovered.get_untracked(), None);
}
