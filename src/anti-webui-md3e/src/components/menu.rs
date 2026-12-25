//! Menus, in the groups and with the shapes that change of Expressive. Sizes, colors and timing are
//! those of Jetpack Compose. See `docs/design/20-md3e-components.md`.

use super::icon::sized_icon;
use super::surface::{Corners, Ink, When, elevation_shadows, focus_ring, progress_of, round, when};
use crate::color::color_scheme;
use crate::icons::{self, Symbol};
use crate::motion::{fast_effects, fast_spatial};
use crate::typography::TextStyle;
use anti_webui::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// What a menu item says and has around that.
#[derive(Clone, Default)]
pub struct MenuItem {
    label: String,
    supporting: Option<String>,
    icon: Option<&'static Symbol>,
    trailing: Option<String>,
    trailing_icon: Option<&'static Symbol>,
    selected: Option<When>,
    disabled: Option<When>,
    on_click: Option<Rc<dyn Fn()>>,
    submenu: Option<Rc<Vec<Vec<MenuItem>>>>,
}

/// An item of a menu.
pub fn menu_item(label: impl Into<String>) -> MenuItem {
    MenuItem {
        label: label.into(),
        ..MenuItem::default()
    }
}

impl MenuItem {
    /// A line below the label.
    pub fn supporting(mut self, text: impl Into<String>) -> Self {
        self.supporting = Some(text.into());
        self
    }

    /// An icon before the label.
    pub fn icon(mut self, symbol: &'static Symbol) -> Self {
        self.icon = Some(symbol);
        self
    }

    /// A short text after the label, like a keyboard shortcut.
    pub fn trailing(mut self, text: impl Into<String>) -> Self {
        self.trailing = Some(text.into());
        self
    }

    /// An icon after the label.
    pub fn trailing_icon(mut self, symbol: &'static Symbol) -> Self {
        self.trailing_icon = Some(symbol);
        self
    }

    /// In the selected colors and shape while `f` returns true. Without an icon, a check grows in
    /// front of the label.
    pub fn selected_when(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.selected = Some(Rc::new(f));
        self
    }

    /// Doesn't react and looks that way while `f` returns true.
    pub fn disabled_when(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.disabled = Some(Rc::new(f));
        self
    }

    /// What it does.
    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// Opens a menu of `groups` beside it instead of doing something: when it is clicked, when the
    /// pointer rests on it, and with Right; Left goes back. It is in the selected colors and shape
    /// while that menu is open, and has an arrow after the label unless it has another icon there.
    pub fn submenu(mut self, groups: Vec<Vec<MenuItem>>) -> Self {
        self.submenu = Some(Rc::new(groups));
        self
    }
}

/// A menu that hangs from what it is a child of, or from `anchor` of [`MenuStyle`]. It closes when
/// `open` says so, which `on_dismiss` is the place to change: that runs for a press outside of it
/// and for Escape.
pub fn menu(
    open: impl Fn() -> bool + 'static,
    on_dismiss: impl Fn() + 'static,
    groups: Vec<Vec<MenuItem>>,
) -> Show {
    styled_menu(open, on_dismiss, groups, MenuStyle::default())
}

/// How a menu looks and where it goes.
#[derive(Clone, Default)]
pub struct MenuStyle {
    vibrant: bool,
    placement: Placement,
    anchor: Option<NodeRef>,
    match_width: bool,
}

impl MenuStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// In a stronger color.
    pub fn vibrant(mut self) -> Self {
        self.vibrant = true;
        self
    }

    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    pub fn anchor(mut self, anchor: NodeRef) -> Self {
        self.anchor = Some(anchor);
        self
    }

    /// At least as wide as what it hangs from.
    pub fn match_anchor_width(mut self) -> Self {
        self.match_width = true;
        self
    }
}

/// The behavior is the standard menu's (`menu_with`): the keys go through the items past the
/// disabled ones, and choosing one closes the menu.
pub fn styled_menu(
    open: impl Fn() -> bool + 'static,
    on_dismiss: impl Fn() + 'static,
    groups: Vec<Vec<MenuItem>>,
    style: MenuStyle,
) -> Show {
    crate::ensure_ready();
    let origin = match style.placement {
        Placement::BelowStart | Placement::RightStart => (0.0, 0.0),
        Placement::BelowEnd | Placement::LeftStart => (1.0, 0.0),
        Placement::AboveStart => (0.0, 1.0),
        Placement::AboveEnd => (1.0, 1.0),
        Placement::BelowCenter => (0.5, 0.0),
        Placement::AboveCenter => (0.5, 1.0),
    };
    let mut options = MenuOptions::new()
        .placement(style.placement)
        .gap(4)
        .not_modal();
    if let Some(anchor) = style.anchor {
        options = options.anchor(anchor);
    }
    if style.match_width {
        options = options.match_anchor_width();
    }
    let vibrant = style.vibrant;
    menu_with(open, on_dismiss, options, move |m| {
        body(m, groups, vibrant, origin)
    })
}

/// The sizes of a menu of a density.
#[derive(Clone, Copy)]
struct Metrics {
    item_height: f32,
    item_pad: f32,
    icon: f32,
    label: TextStyle,
    /// The outer and inner corners of a group, and of an item.
    group_corners: (f32, f32),
    item_corners: (f32, f32),
}

impl Metrics {
    fn now() -> Self {
        if crate::density::compact() {
            Metrics {
                item_height: 32.0,
                item_pad: 12.0,
                icon: 18.0,
                label: TextStyle::COMPACT_LABEL,
                group_corners: (10.0, 6.0),
                item_corners: (8.0, 3.0),
            }
        } else {
            Metrics {
                item_height: 44.0,
                item_pad: 12.0,
                icon: 20.0,
                label: TextStyle::LABEL_LARGE,
                group_corners: (16.0, 8.0),
                item_corners: (12.0, 4.0),
            }
        }
    }
}

/// What builds the groups of a menu or a submenu each time it opens, growing from `origin`.
fn body(
    m: MenuState,
    groups: Vec<Vec<MenuItem>>,
    vibrant: bool,
    origin: (f32, f32),
) -> impl Fn() -> Div + 'static {
    let fade = follow(move || if m.open() { 1.0f32 } else { 0.0 }, fast_effects());
    let size = follow(move || if m.open() { 1.0f32 } else { 0.8 }, fast_spatial());
    m.hold_while(move || fade.get() > 0.0);
    move || {
        let groups = groups.clone();
        let count = groups.len();
        let next = Rc::new(Cell::new(0usize));
        div()
            .flex()
            .flex_col()
            .gap(2.0_f32)
            .transform_origin(origin.0, origin.1)
            .dyn_style(move |s| s.opacity(fade.get().clamp(0.0, 1.0)).scale(size.get()))
            .children(
                groups
                    .into_iter()
                    .enumerate()
                    .map(|(i, items)| group(m, i, count, items, vibrant, next.clone()))
                    .collect::<Vec<_>>(),
            )
    }
}

/// The corners of a group by its place among the groups, or of an item by its place in the group.
fn place_corners(i: usize, count: usize, outer: f32, inner: f32) -> Corners {
    if count <= 1 {
        round(outer)
    } else if i == 0 {
        [outer, outer, inner, inner]
    } else if i + 1 == count {
        [inner, inner, outer, outer]
    } else {
        round(inner)
    }
}

fn group(
    m: MenuState,
    i: usize,
    count: usize,
    items: Vec<MenuItem>,
    vibrant: bool,
    next: Rc<Cell<usize>>,
) -> Div {
    let sizes = Metrics::now();
    let (outer, inner) = sizes.group_corners;
    let [a, b, c, d] = if count <= 1 {
        round(outer)
    } else {
        place_corners(i, count, outer, inner)
    };
    let total = items.len();
    let mut node = div()
        .flex()
        .flex_col()
        .gap(2.0_f32)
        .py(2.0_f32)
        .min_w(112.0)
        .shadows(elevation_shadows(2.0))
        .dyn_style(move |s| {
            let k = color_scheme();
            s.bg(if vibrant {
                k.tertiary_container
            } else {
                k.surface_container_low
            })
        })
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(j, item)| {
                    let at = next.get();
                    next.set(at + 1);
                    let (outer, inner) = sizes.item_corners;
                    item_view(m, item, place_corners(j, total, outer, inner), vibrant, at)
                })
                .collect::<Vec<_>>(),
        );
    let style = node.style_mut();
    style.radius_top_left = Some(a);
    style.radius_top_right = Some(b);
    style.radius_bottom_right = Some(c);
    style.radius_bottom_left = Some(d);
    node
}

fn item_view(m: MenuState, item: MenuItem, corners: Corners, vibrant: bool, at: usize) -> Div {
    let MenuItem {
        label,
        supporting,
        icon,
        trailing,
        trailing_icon,
        selected,
        disabled,
        on_click,
        submenu,
    } = item;
    let size = Metrics::now();
    let selects = selected.is_some();
    // A row that opens a submenu is selected while it is open, and never has a check.
    let opens = submenu.is_some() && disabled.is_none();
    let selected: Option<When> = if submenu.is_some() {
        Some(Rc::new(move || m.is_open(at)))
    } else {
        selected
    };
    let trailing_icon = trailing_icon.or(submenu.as_ref().map(|_| icons::ARROW_RIGHT));
    let can_be_off = disabled.is_some();
    let is_on = when(selected);
    let is_off = when(disabled);
    let (on, off) = (is_on.clone(), is_off.clone());
    let background = follow(
        move || {
            let c = color_scheme();
            match (vibrant, on() && !off()) {
                (false, false) => c.surface_container_low,
                (false, true) => c.tertiary_container,
                (true, false) => c.tertiary_container,
                (true, true) => c.tertiary,
            }
        },
        fast_effects(),
    );
    let (on, off) = (is_on.clone(), is_off.clone());
    let content = move || {
        let c = color_scheme();
        if off() {
            let base = if vibrant {
                c.on_tertiary_container
            } else {
                c.on_surface
            };
            (base.with_alpha(0.38), base.with_alpha(0.38))
        } else {
            match (vibrant, on()) {
                (false, false) => (c.on_surface, c.on_surface_variant),
                (false, true) => (c.on_tertiary_container, c.on_tertiary_container),
                (true, false) => (c.on_tertiary_container, c.on_tertiary_container),
                (true, true) => (c.on_tertiary, c.on_tertiary),
            }
        }
    };
    let main = content.clone();
    let side = content.clone();
    let layer = content;
    let shape_on = is_on.clone();
    let wanted = move || {
        if shape_on() {
            round(size.item_corners.0)
        } else {
            corners
        }
    };
    let first = untrack(&wanted);
    let radii = first.map(animated);
    let last = Cell::new(first);
    effect(move || {
        let now = wanted();
        if last.replace(now) != now {
            untrack(|| {
                for (corner, to) in radii.iter().zip(now) {
                    corner.spring_to(to, fast_spatial());
                }
            });
        }
    });
    let ink = Ink::new_when(move |_| layer().0, is_off.clone());
    // The menu has the focus; the item the keys are on shows it.
    let focused = ink.focused;
    effect(move || focused.set(m.is_lit(at) && m.keyed()));

    let lead = match icon {
        Some(symbol) => Some(
            sized_icon(symbol, size.icon)
                .mr(8.0)
                .dyn_style(move |s| s.text_color(side().1)),
        ),
        // The check grows from nothing.
        None if selects => {
            let t = progress_of(is_on.clone(), fast_spatial());
            let fade = progress_of(is_on.clone(), fast_effects());
            let color = side;
            Some(
                div()
                    .flex_none()
                    .h(size.icon)
                    .overflow_hidden()
                    .dyn_style(move |s| {
                        let v = t.get().max(0.0);
                        s.w(size.icon * v)
                            .mr(8.0 * v)
                            .opacity(fade.get().clamp(0.0, 1.0))
                            .text_color(color().1)
                    })
                    .child(sized_icon(icons::CHECK, size.icon)),
            )
        }
        None => None,
    };
    let root_off = is_off.clone();
    let mut choice = MenuChoice::new(move || {
        if let Some(run) = &on_click {
            run();
        }
    });
    if can_be_off {
        let off = is_off.clone();
        choice = choice.disabled_when(move || off());
    }
    let node = ink.paint(
        ink.listen(
            div()
                .flex()
                .flex_row()
                .items_center()
                .mx(4.0)
                .min_h(size.item_height)
                .max_w(280.0)
                .px(size.item_pad)
                .py(if supporting.is_some() { 6.0 } else { 0.0_f32 })
                .select_none()
                .dyn_style(move |s| {
                    let [a, b, c, d] = radii.map(|r| r.get());
                    let mut s = s
                        .bg(background.get())
                        .text_color(main().0)
                        .cursor(if root_off() {
                            CursorIcon::Default
                        } else {
                            CursorIcon::Pointer
                        });
                    s.radius_top_left = Some(a);
                    s.radius_top_right = Some(b);
                    s.radius_bottom_right = Some(c);
                    s.radius_bottom_left = Some(d);
                    focus_ring(s, focused.get(), &color_scheme())
                })
                .children(lead)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.0_f32)
                        .child(size.label.apply(div().child(text(label))))
                        .children(
                            supporting
                                .map(|line| TextStyle::BODY_MEDIUM.apply(div().child(text(line)))),
                        ),
                )
                .children(trailing.map(|line| size.label.apply(div().ml(12.0).child(text(line)))))
                .children(trailing_icon.map(|symbol| sized_icon(symbol, size.icon).ml(8.0))),
        ),
    );
    match submenu {
        Some(groups) if opens => m.submenu(at, node, move |child| {
            body(child, (*groups).clone(), vibrant, (0.0, 0.0))
        }),
        _ => m.item(at, node, choice),
    }
}
