//! Popups, which stay in the page: they are drawn on the canvas over the window.

use anti_webui_core::event::WindowEvent;
use anti_webui_core::geometry::{PointI, RectI, Scale, SizeI};
use anti_webui_core::platform::{PopupId, PopupKind, PopupParams, place_popup};
use std::collections::VecDeque;

struct Popup {
    params: PopupParams,
    corner: PointI,
}

#[derive(Default)]
pub struct Popups {
    /// In the order they came up.
    all: Vec<Popup>,
}

impl Popups {
    /// Shows a popup, or changes one that shows.
    pub fn show(
        &mut self,
        params: PopupParams,
        window: SizeI,
        scale: f64,
        events: &mut VecDeque<WindowEvent>,
    ) {
        let (corner, size) = placement(&params, window, Scale::from_f64(scale));
        let id = params.id;
        events.push_back(WindowEvent::PopupConfigured {
            id,
            origin: corner,
            size,
        });
        let popup = Popup { params, corner };
        match self.all.iter_mut().find(|p| p.params.id == id) {
            Some(old) => *old = popup,
            None => self.all.push(popup),
        }
    }

    /// Takes away a popup and what is attached to it.
    pub fn close(&mut self, id: PopupId) {
        self.all.retain(|p| p.params.id != id);
        while let Some(i) = self.all.iter().position(|p| {
            let parent = p.params.parent;
            parent.is_some_and(|q| !self.all.iter().any(|p| p.params.id == q))
        }) {
            self.all.remove(i);
        }
    }

    pub fn corners(&self) -> impl Iterator<Item = (PopupId, PointI)> {
        self.all.iter().map(|p| (p.params.id, p.corner))
    }

    /// What tells the core that menus and tooltips closed, the last ones first, as when the window
    /// loses the focus.
    pub fn dismissals(&self) -> Vec<WindowEvent> {
        let closes = |p: &&Popup| matches!(p.params.kind, PopupKind::Menu | PopupKind::Tooltip);
        let ids = self.all.iter().rev().filter(closes).map(|p| p.params.id);
        ids.map(WindowEvent::PopupDismissed).collect()
    }
}

/// Where the corner of a popup goes, and the logical size of its box.
fn placement(params: &PopupParams, window: SizeI, scale: Scale) -> (PointI, SizeI) {
    let px = |v: i32| scale.px(v as f32);
    let margin = PointI::new(px(params.geometry.x), px(params.geometry.y));
    if let Some(at) = params.position.filter(|_| params.kind == PopupKind::Bubble) {
        let size = SizeI::new(params.geometry.width, params.geometry.height);
        return (PointI::new(px(at.x), px(at.y)), size);
    }
    let area = RectI::new(0, 0, window.width, window.height);
    let size = SizeI::new(px(params.wanted.width), px(params.wanted.height));
    let placed = place_popup(params.placement, params.anchor, px(params.gap), size, area);
    let floor = |v: i32| (v as f64 / scale.as_f64()).floor() as i32;
    let granted = SizeI::new(
        params.wanted.width.min(floor(placed.width)).max(1),
        params.wanted.height.min(floor(placed.height)).max(1),
    );
    let corner = PointI::new(placed.x - margin.x, placed.y - margin.y);
    (corner, granted)
}
