//! Planes over the window and the glass under them. See `docs/design/44-liquid-glass.md`.

use anti_webui_core::Ui;
use anti_webui_core::event::WindowEvent;
use anti_webui_core::geometry::{Scale, SizeI};
use anti_webui_core::paint::Frame;
use anti_webui_core::prelude::*;
use anti_webui_core::scene::{Primitive, Scene};
use std::sync::Arc;
use std::time::Instant;

const RED: u32 = 0xff0000;
const GREEN: u32 = 0x00ff00;
const BLUE: u32 = 0x0000ff;

fn window(view: impl Fn() -> Div + 'static) -> Ui {
    let mut ui = Ui::new(view);
    ui.set_glass(true);
    ui.handle_event(WindowEvent::Resized {
        size: SizeI::new(400, 200),
        scale: Scale::from_f64(2.0),
    });
    ui
}

fn frame(ui: &mut Ui) -> Frame {
    ui.update();
    ui.paint_frame(Instant::now())
}

/// The plain boxes in a scene, in the order they are drawn.
fn boxes(s: &Scene) -> Vec<Color> {
    let mut out = Vec::new();
    for p in &s.primitives {
        match p {
            Primitive::Quad(q) if !q.background.is_transparent() => out.push(q.background),
            Primitive::Layer(l) => out.extend(boxes(&l.content)),
            _ => {}
        }
    }
    out
}

fn dot(c: u32) -> Div {
    div()
        .absolute()
        .left(10.0)
        .top(5.0)
        .w(20.0)
        .h(20.0)
        .bg(rgb(c))
}

fn drop() -> Vec<Glass> {
    let piece = GlassPiece {
        rect: [1.0, 2.0, 30.0, 40.0],
        radius: 15.0,
        press: [3.0, 4.0, 1.0],
        ..GlassPiece::default()
    };
    vec![Glass::new("clear", [piece])]
}

#[test]
fn what_is_on_a_plane_is_a_scene_of_its_own_with_the_glass_under_it() {
    let mut ui = window(|| {
        div()
            .size_full()
            .child(dot(RED))
            .child(dot(GREEN).plane(1).glass(drop).child(dot(BLUE)))
            .child(dot(RED))
    });
    let f = frame(&mut ui);
    assert_eq!(boxes(&f.window), [rgb(RED), rgb(RED)]);
    let [p] = &f.planes[..] else {
        panic!("{:?}", f.planes)
    };
    assert_eq!((p.plane, boxes(&p.scene)), (1, vec![rgb(GREEN), rgb(BLUE)]));
    assert_eq!(
        (p.scene.width, p.scene.height, p.scene.clear),
        (400, 200, Color::TRANSPARENT)
    );
    // In logical pixels of the window.
    let piece = p.glass[0].pieces[0];
    assert_eq!(
        (piece.rect, piece.radius, piece.press),
        ([11.0, 7.0, 30.0, 40.0], 15.0, [13.0, 9.0, 1.0])
    );
}

#[test]
fn without_a_compositor_for_it_all_is_in_the_window_in_order() {
    let mut ui = window(|| {
        div()
            .size_full()
            .child(dot(GREEN).plane(1).glass(drop))
            .child(dot(RED))
    });
    ui.set_glass(false);
    let f = frame(&mut ui);
    assert!(f.planes.is_empty());
    assert_eq!(boxes(&f.window), [rgb(GREEN), rgb(RED)]);
    assert!(
        !f.window
            .primitives
            .iter()
            .any(|p| matches!(p, Primitive::Plane(_) | Primitive::Glass(_)))
    );
}

#[test]
fn layers_are_split_and_carry_their_glass_along() {
    let mut ui = window(|| {
        let inside = div()
            .w(200.0)
            .h(900.0)
            .child(dot(RED))
            .child(dot(GREEN).plane(2).glass(drop));
        let list = div()
            .w(200.0)
            .h(100.0)
            .overflow_y_scroll()
            .scrollbar_color(Color::TRANSPARENT)
            .child(inside);
        div()
            .size_full()
            .child(div().size_full().opacity(0.5).child(list))
    });
    let f = frame(&mut ui);
    assert_eq!(
        (boxes(&f.window), boxes(&f.planes[0].scene)),
        (vec![rgb(RED)], vec![rgb(GREEN)])
    );
    let g = &f.planes[0].glass[0];
    assert!((g.pieces[0].opacity - 0.5).abs() < 0.01);
    assert_eq!(g.pieces[0].rect, [11.0, 7.0, 30.0, 40.0]);
    // It is cut off with the list.
    assert_eq!(g.clip.map(|c| c.rect), Some([0.0, 0.0, 200.0, 100.0]));
}

#[test]
fn a_layer_that_stays_the_same_is_the_same_scene_again() {
    let there = signal_slot();
    let mut ui = window(move || {
        let moves = signal(0.9_f32);
        there.set(Some(moves));
        div()
            .size_full()
            .child(dot(BLUE).dyn_style(move |s| s.scale(moves.get())))
            .child(
                div()
                    .size_full()
                    .opacity(0.5)
                    .child(dot(RED))
                    .child(dot(GREEN).plane(1)),
            )
    });
    let layer = |s: &Scene| {
        s.primitives
            .iter()
            .rev()
            .find_map(|p| {
                if let Primitive::Layer(l) = p {
                    Some(l.content.clone())
                } else {
                    None
                }
            })
            .unwrap()
    };
    let a = frame(&mut ui);
    there.get().unwrap().set(0.5);
    let b = frame(&mut ui);
    assert!(Arc::ptr_eq(&layer(&a.window), &layer(&b.window)));
    assert!(Arc::ptr_eq(
        &layer(&a.planes[0].scene),
        &layer(&b.planes[0].scene)
    ));
}

fn signal_slot() -> &'static std::thread::LocalKey<std::cell::Cell<Option<Signal<f32>>>> {
    thread_local!(static SLOT: std::cell::Cell<Option<Signal<f32>>> = const { std::cell::Cell::new(None) });
    &SLOT
}

#[test]
fn what_is_stacked_in_an_element_is_on_its_plane() {
    let mut ui = window(|| {
        // Faded and lifted elements are painted with what they are stacked in.
        div().size_full().child(dot(RED)).child(
            div()
                .size_full()
                .plane(1)
                .child(dot(GREEN).z_index(3))
                .child(
                    div()
                        .size_full()
                        .opacity(0.4)
                        .child(dot(BLUE))
                        .child(dot(BLUE)),
                ),
        )
    });
    let f = frame(&mut ui);
    assert_eq!(boxes(&f.window), [rgb(RED)]);
    assert_eq!(boxes(&f.planes[0].scene).len(), 3);
}

#[test]
fn a_plane_can_change_and_go() {
    thread_local!(static ON: std::cell::Cell<Option<Signal<Option<u8>>>> = const { std::cell::Cell::new(None) });
    let mut ui = window(|| {
        let on = signal(Some(1));
        ON.set(Some(on));
        div()
            .size_full()
            .child(dot(GREEN).plane_when(move || on.get()))
    });
    assert_eq!(frame(&mut ui).planes[0].plane, 1);
    ON.get().unwrap().set(Some(3));
    assert_eq!(frame(&mut ui).planes[0].plane, 3);
    ON.get().unwrap().set(None);
    let f = frame(&mut ui);
    assert!(f.planes.is_empty());
    assert_eq!(boxes(&f.window), [rgb(GREEN)]);
}
