//! Liquid glass that the compositor draws, which bends the desktop as well as the window it is in. See
//! `docs/design/44-liquid-glass.md`.
//!
//! Glass is between two planes of a window. What is seen through it is on a lower one than the glass,
//! and what is on top of it on the same. Each plane but the lowest is a surface of its own, over the
//! window and as big, and is only there while something is on it.
//!
//! Where the compositor has no glass there are no planes: everything is painted into the window in the
//! order it always is, and nothing of the glass. [`glass_available`] says which it is.

use crate::geometry::{Affine, RectI};
use crate::scene::{Layer, Primitive, Scene};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

/// A piece of glass. Lengths are logical pixels from the top left of the element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassPiece {
    /// Left, top, width and height.
    pub rect: [f32; 4],
    pub radius: f32,
    /// 1 where what is written on it is light, so that the glass is dark, and 0 the other way round.
    pub ink: f32,
    pub opacity: f32,
    /// Red, green, blue and how much of it.
    pub tint: [f32; 4],
    /// How far it reaches for the pieces before it, up to the last one that doesn't reach. In line, what
    /// is between them is never thicker than they are.
    pub reach: f32,
    pub in_line: bool,
    /// Where it is pressed and how much.
    pub press: [f32; 3],
    /// How big things look in it across and down, and how far above and below its middle they stay as
    /// they are.
    pub view: [f32; 3],
}

impl Default for GlassPiece {
    fn default() -> Self {
        Self {
            rect: [0.0; 4],
            radius: 0.0,
            ink: 1.0,
            opacity: 1.0,
            tint: [0.0; 4],
            reach: 0.0,
            in_line: false,
            press: [0.0; 3],
            view: [1.0, 1.0, 0.0],
        }
    }
}

/// Where a group is cut off, and how far it fades towards the top and the bottom of that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassClip {
    pub rect: [f32; 4],
    pub fade: [f32; 2],
}

/// Pieces that are one body, up to 8 of them, in one of the looks that the compositor has: "regular",
/// "clear", "tinted", "tinted-clear", "theme", "theme-clear", "frosted" and "deep-frosted".
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    pub look: &'static str,
    pub pieces: Vec<GlassPiece>,
    pub clip: Option<GlassClip>,
}

impl Glass {
    pub fn new(look: &'static str, pieces: impl Into<Vec<GlassPiece>>) -> Self {
        Self {
            look,
            pieces: pieces.into(),
            clip: None,
        }
    }
}

/// Whether the compositor draws glass. Reading it tracks it: it is only known once the window is there.
pub fn glass_available() -> bool {
    crate::window::glass()
}

/// The glass of an element, and how it got to where it is.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct GlassDraw {
    pub glass: Arc<Vec<Glass>>,
    /// From logical pixels of the element to pixels of the scene it is in.
    pub at: Affine,
    pub clip: RectI,
    pub opacity: f32,
}

/// What is on a plane over the window, and the glass under that, in logical pixels of the window.
#[derive(Debug, Default)]
#[doc(hidden)]
pub struct PlaneFrame {
    pub plane: u8,
    pub scene: Scene,
    pub glass: Vec<Glass>,
}

/// What a layer is on each plane.
struct Parts {
    scenes: Vec<(u8, Arc<Scene>)>,
    glass: Vec<(u8, GlassDraw)>,
}

/// The content of a layer, what it is on each plane, and whether it was used in this frame.
type Kept = (Arc<Scene>, Rc<Parts>, bool);

/// Splits what was painted into planes. It remembers layers, as those that stay the same are to be the
/// same again: that is how it is known that they don't have to be drawn.
#[derive(Default)]
pub(crate) struct Planes {
    /// By the content and the plane that it is on by itself. The content is kept, so that no other one
    /// gets its address.
    layers: HashMap<(usize, u8), Kept>,
}

impl Planes {
    pub fn split(&mut self, scene: Scene, scale: f32) -> (Scene, Vec<PlaneFrame>) {
        let (width, height, clear) = (scene.width, scene.height, scene.clear);
        for (_, _, used) in self.layers.values_mut() {
            *used = false;
        }
        let (mut scenes, glass) = self.walk(&scene, 0);
        self.layers.retain(|_, (_, _, used)| *used);
        let mut window = scenes.remove(&0).unwrap_or_default();
        (window.width, window.height, window.clear) = (width, height, clear);
        let mut planes: BTreeMap<u8, PlaneFrame> = scenes
            .into_iter()
            .map(|(plane, scene)| {
                (
                    plane,
                    PlaneFrame {
                        plane,
                        scene,
                        glass: Vec::new(),
                    },
                )
            })
            .collect();
        for (plane, draw) in glass {
            // Under the window itself there is nothing to be under.
            let plane = plane.max(1);
            let frame = planes.entry(plane).or_insert_with(|| PlaneFrame {
                plane,
                ..PlaneFrame::default()
            });
            frame
                .glass
                .extend(draw.glass.iter().filter_map(|g| placed(g, &draw, scale)));
        }
        let planes = planes.into_values().map(|mut p| {
            (p.scene.width, p.scene.height) = (width, height);
            p
        });
        (window, planes.collect())
    }

    fn walk(&mut self, scene: &Scene, base: u8) -> (BTreeMap<u8, Scene>, Vec<(u8, GlassDraw)>) {
        let mut scenes: BTreeMap<u8, Scene> = BTreeMap::new();
        let mut glass = Vec::new();
        let mut on = vec![base];
        let mut chunks = scene.chunks.iter().peekable();
        let mut key = None;
        for (i, p) in scene.primitives.iter().enumerate() {
            while let Some(c) = chunks.next_if(|c| c.start <= i) {
                key = Some(c.key);
            }
            let plane = on.last().copied().unwrap_or(base);
            let mut put = |plane: u8, p: Primitive| {
                let scene = scenes.entry(plane).or_default();
                if let Some(key) = key
                    && scene.chunks.last().is_none_or(|c| c.key != key)
                {
                    scene.begin_chunk(key);
                }
                scene.primitives.push(p);
            };
            match p {
                Primitive::Plane(Some(n)) => on.push(*n),
                Primitive::Plane(None) => {
                    if on.len() > 1 {
                        on.pop();
                    }
                }
                Primitive::Glass(d) => glass.push((plane, (**d).clone())),
                Primitive::Layer(l) => {
                    let parts = self.layer(&l.content, plane);
                    for (plane, content) in &parts.scenes {
                        put(
                            *plane,
                            Primitive::Layer(Layer {
                                content: content.clone(),
                                ..l.clone()
                            }),
                        );
                    }
                    glass.extend(parts.glass.iter().map(|(plane, d)| (*plane, through(d, l))));
                }
                p => put(plane, p.clone()),
            }
        }
        (scenes, glass)
    }

    fn layer(&mut self, content: &Arc<Scene>, plane: u8) -> Rc<Parts> {
        let key = (Arc::as_ptr(content) as usize, plane);
        if let Some((_, parts, used)) = self.layers.get_mut(&key) {
            *used = true;
            return parts.clone();
        }
        let parts = if all_on_one(content) {
            Parts {
                scenes: vec![(plane, content.clone())],
                glass: Vec::new(),
            }
        } else {
            let (scenes, glass) = self.walk(content, plane);
            Parts {
                scenes: scenes.into_iter().map(|(p, s)| (p, Arc::new(s))).collect(),
                glass,
            }
        };
        let parts = Rc::new(parts);
        self.layers
            .insert(key, (content.clone(), parts.clone(), true));
        parts
    }
}

fn all_on_one(scene: &Scene) -> bool {
    scene.primitives.iter().all(|p| match p {
        Primitive::Plane(_) | Primitive::Glass(_) => false,
        Primitive::Layer(l) => all_on_one(&l.content),
        _ => true,
    })
}

/// The glass in a layer, in the scene that the layer is in.
fn through(d: &GlassDraw, l: &Layer) -> GlassDraw {
    let clip = if d.clip == RectI::INFINITE {
        l.clip.rect
    } else {
        l.parent_rect(d.clip).intersect(&l.clip.rect)
    };
    GlassDraw {
        glass: d.glass.clone(),
        at: l.matrix().then_apply(&d.at),
        clip,
        opacity: d.opacity * l.opacity,
    }
}

/// A group in logical pixels of the window. Turned glass stays upright.
fn placed(g: &Glass, d: &GlassDraw, scale: f32) -> Option<Glass> {
    if d.opacity <= 0.0 || d.clip.is_empty() {
        return None;
    }
    let a = &d.at;
    // How many times as big it is, and where a point goes.
    let k = ((a.a * a.d - a.b * a.c).abs().sqrt() / f64::from(scale)) as f32;
    let to = |x: f32, y: f32| {
        let (x, y) = (f64::from(x), f64::from(y));
        let s = f64::from(scale);
        (
            ((a.a * x + a.c * y + a.e) / s) as f32,
            ((a.b * x + a.d * y + a.f) / s) as f32,
        )
    };
    let rect = |[x, y, w, h]: [f32; 4]| {
        let (cx, cy) = to(x + w * 0.5, y + h * 0.5);
        [cx - w * k * 0.5, cy - h * k * 0.5, w * k, h * k]
    };
    let mut pieces: Vec<GlassPiece> = (g.pieces.iter())
        .map(|p| {
            let (x, y) = to(p.press[0], p.press[1]);
            GlassPiece {
                rect: rect(p.rect),
                radius: p.radius * k,
                reach: p.reach * k,
                opacity: p.opacity * d.opacity,
                press: [x, y, p.press[2]],
                view: [p.view[0], p.view[1], p.view[2] * k],
                ..*p
            }
        })
        .collect();
    pieces.retain(|p| p.rect.iter().all(|v| v.is_finite()));
    let own = g.clip.map(|c| GlassClip {
        rect: rect(c.rect),
        fade: c.fade.map(|f| f * k),
    });
    // Clips of elements cut off without a fade. Where the two end at the same place the fade stays.
    let outer = (d.clip != RectI::INFINITE).then(|| {
        let c = d.clip;
        [c.x, c.y, c.width, c.height].map(|v| v as f32 / scale)
    });
    let clip = match (own, outer) {
        (Some(own), Some(o)) => {
            let [x, y, w, h] = own.rect;
            let (left, top) = (x.max(o[0]), y.max(o[1]));
            let (right, bottom) = ((x + w).min(o[0] + o[2]), (y + h).min(o[1] + o[3]));
            Some(GlassClip {
                rect: [left, top, (right - left).max(0.0), (bottom - top).max(0.0)],
                ..own
            })
        }
        (own, None) => own,
        (None, Some(o)) => Some(GlassClip {
            rect: o,
            fade: [0.0; 2],
        }),
    };
    (!pieces.is_empty()).then_some(Glass {
        look: g.look,
        pieces,
        clip,
    })
}
