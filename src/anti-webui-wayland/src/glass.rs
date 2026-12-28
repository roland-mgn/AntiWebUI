//! Liquid glass that the compositor draws under a plane of the window, over `shoji-liquid-glass-v1`.

use crate::state::{State, SurfaceId};
use anti_webui_core::glass::Glass;
use wayland_client::delegate_noop;

#[allow(non_camel_case_types, unused_imports, dead_code, clippy::all)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/shoji-liquid-glass-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/shoji-liquid-glass-v1.xml");
}
pub(crate) use protocol::shoji_liquid_glass_manager_v1::ShojiLiquidGlassManagerV1;
pub(crate) use protocol::shoji_liquid_glass_v1::ShojiLiquidGlassV1;

delegate_noop!(State: ShojiLiquidGlassManagerV1);
delegate_noop!(State: ShojiLiquidGlassV1);

/// The glass of a surface, and what it is now.
pub(crate) struct SurfaceGlass {
    object: ShojiLiquidGlassV1,
    list: Vec<Glass>,
}

impl SurfaceGlass {
    pub fn destroy(self) {
        self.object.destroy();
    }
}

fn send(o: &ShojiLiquidGlassV1, list: &[Glass]) {
    let f = f64::from;
    for g in list {
        o.group(g.look.to_owned());
        if let Some(c) = g.clip {
            let [x, y, w, h] = c.rect;
            o.group_clip(f(x), f(y), f(w), f(h), f(c.fade[0]), f(c.fade[1]));
        }
        for p in &g.pieces {
            let [x, y, w, h] = p.rect;
            o.piece(f(x), f(y), f(w), f(h), f(p.radius));
            if p.ink != 1.0 {
                o.ink(f(p.ink));
            }
            if p.opacity != 1.0 {
                o.opacity(f(p.opacity));
            }
            if p.tint[3] > 0.0 {
                let [r, g, b, a] = p.tint.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                o.tint(u32::from_be_bytes([r, g, b, a]));
            }
            if p.reach > 0.0 {
                o.reach(f(p.reach), u32::from(p.in_line));
            }
            if p.press[2] != 0.0 {
                o.press(f(p.press[0]), f(p.press[1]), f(p.press[2]));
            }
            if p.view != [1.0, 1.0, 0.0] {
                o.view(f(p.view[0]), f(p.view[1]), f(p.view[2]));
            }
        }
    }
    o.set();
}

impl State {
    /// Has this glass under a plane from its next commit on. Whether that is a change.
    pub(crate) fn set_glass(&mut self, surface: SurfaceId, list: &[Glass]) -> bool {
        let SurfaceId::Popup(id) = surface else {
            return false;
        };
        let (Some(manager), Some(p)) = (&self.glass_manager, self.popups.get_mut(&id)) else {
            return false;
        };
        if p.glass.as_ref().map_or(list.is_empty(), |g| g.list == list) {
            return false;
        }
        let glass = p.glass.get_or_insert_with(|| SurfaceGlass {
            object: manager.get_glass(&p.surface, &self.qh, ()),
            list: Vec::new(),
        });
        send(&glass.object, list);
        glass.list = list.to_vec();
        true
    }

    /// Applies what changed about a surface other than its picture.
    pub(crate) fn commit_as_it_is(&mut self, surface: SurfaceId) {
        // Nothing can be shown before its first picture.
        if !self.frame_state(surface).is_some_and(|f| f.mapped) {
            return;
        }
        self.prepare_commit(surface);
        if let Some(wl) = self.wl_surface(surface) {
            wl.commit();
        }
        self.committed(surface);
    }
}
