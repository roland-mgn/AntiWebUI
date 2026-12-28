//! Damage tracking: which pixels differ between two frames (see `docs/design/05-rendering.md`).

use crate::geometry::RectI;
use crate::scene::{ChunkKey, GlyphRun, Layer, Primitive, Scene};
use parley::FontData;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// More rectangles than this are merged; each one costs a scissored pass on the GPU.
pub const MAX_RECTS: usize = 8;

/// A set of changed rectangles in physical pixels. Rectangles may overlap.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Damage {
    rects: Vec<RectI>,
}

impl Damage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn full(width: u32, height: u32) -> Self {
        let mut d = Self::new();
        d.add(RectI::new(0, 0, width as i32, height as i32));
        d
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn rects(&self) -> &[RectI] {
        &self.rects
    }

    /// The same pixels, in rectangles of which no two share one. A renderer that paints rectangle
    /// by rectangle needs this: what lets through what is under it, such as a shadow, would be
    /// painted twice where two overlap, and come out darker.
    pub fn disjoint(&self) -> Vec<RectI> {
        let mut out: Vec<RectI> = Vec::with_capacity(self.rects.len());
        let (mut parts, mut left) = (Vec::new(), Vec::new());
        for r in &self.rects {
            parts.clear();
            parts.push(*r);
            for done in &out {
                left.clear();
                for part in &parts {
                    without(*part, *done, &mut left);
                }
                std::mem::swap(&mut parts, &mut left);
            }
            out.append(&mut parts);
        }
        out
    }

    /// The bounding box of all rectangles.
    pub fn bounds(&self) -> RectI {
        self.rects
            .iter()
            .fold(RectI::default(), |acc, r| acc.union(r))
    }

    /// Sum of the rectangle areas (overlaps counted twice).
    pub fn area(&self) -> i64 {
        self.rects.iter().map(RectI::area).sum()
    }

    pub fn add(&mut self, rect: RectI) {
        if rect.is_empty() {
            return;
        }
        let mut rect = rect;
        // Absorb rectangles that merge without much wasted area; the result may now merge with
        // others, so repeat.
        while let Some(i) = self.rects.iter().position(|r| cheap_to_merge(r, &rect)) {
            rect = self.rects.swap_remove(i).union(&rect);
        }
        self.rects.push(rect);
        while self.rects.len() > MAX_RECTS {
            self.merge_cheapest_pair();
        }
    }

    pub fn extend(&mut self, other: &Damage) {
        for r in &other.rects {
            self.add(*r);
        }
    }

    /// Restricts the damage to `bounds`.
    pub fn clip(&mut self, bounds: RectI) {
        for r in &mut self.rects {
            *r = r.intersect(&bounds);
        }
        self.rects.retain(|r| !r.is_empty());
    }

    fn merge_cheapest_pair(&mut self) {
        let mut best = (i64::MAX, 0, 1);
        for i in 0..self.rects.len() {
            for j in i + 1..self.rects.len() {
                let w = waste(&self.rects[i], &self.rects[j]);
                if w < best.0 {
                    best = (w, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let b = self.rects.swap_remove(j);
        self.rects[i] = self.rects[i].union(&b);
    }
}

/// What is left of `r` without `hole`: above it, below it, and on both sides.
fn without(r: RectI, hole: RectI, out: &mut Vec<RectI>) {
    let cut = r.intersect(&hole);
    if cut.is_empty() {
        out.push(r);
        return;
    }
    let parts = [
        RectI::new(r.x, r.y, r.width, cut.y - r.y),
        RectI::new(r.x, cut.bottom(), r.width, r.bottom() - cut.bottom()),
        RectI::new(r.x, cut.y, cut.x - r.x, cut.height),
        RectI::new(cut.right(), cut.y, r.right() - cut.right(), cut.height),
    ];
    out.extend(parts.into_iter().filter(|p| !p.is_empty()));
}

/// Area the union covers beyond the two rectangles.
fn waste(a: &RectI, b: &RectI) -> i64 {
    a.union(b).area() - (a.area() + b.area() - a.intersect(b).area())
}

fn cheap_to_merge(a: &RectI, b: &RectI) -> bool {
    waste(a, b) * 4 <= a.area() + b.area()
}

/// Damage of recent frames, for repainting buffers that are several frames old.
#[derive(Debug, Default)]
pub struct DamageHistory {
    frames: VecDeque<Damage>,
}

impl DamageHistory {
    const LEN: usize = 8;

    pub fn push(&mut self, damage: Damage) {
        if self.frames.len() == Self::LEN {
            self.frames.pop_front();
        }
        self.frames.push_back(damage);
    }

    /// The union of the last `frames` pushed damages, or `None` if they are not all known.
    pub fn last(&self, frames: usize) -> Option<Damage> {
        if frames == 0 || frames > self.frames.len() {
            return None;
        }
        let mut d = Damage::new();
        for f in self.frames.iter().rev().take(frames) {
            d.extend(f);
        }
        Some(d)
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

/// The pixels that differ between `old` and `new`.
///
/// Chunks are matched by key. A pixel outside the result is covered only by primitives that
/// are identical and in the same relative order in both scenes, so it renders identically.
pub fn diff(old: &Scene, new: &Scene) -> Damage {
    if old.width != new.width || old.height != new.height || old.clear != new.clear {
        return Damage::full(new.width, new.height);
    }
    let mut damage = diff_content(old, new);
    damage.clip(RectI::new(0, 0, new.width as i32, new.height as i32));
    damage
}

/// Like [`diff`], for the content of a layer: compares only the primitives, in their own
/// coordinates and without limiting the result to a window.
pub fn diff_content(old: &Scene, new: &Scene) -> Damage {
    let mut damage = Damage::new();

    let old_pre = old.chunks.first().map_or(old.primitives.len(), |c| c.start);
    let new_pre = new.chunks.first().map_or(new.primitives.len(), |c| c.start);
    diff_runs(
        &old.primitives[..old_pre],
        &new.primitives[..new_pre],
        &mut damage,
    );

    let index: HashMap<ChunkKey, usize> = old
        .chunks
        .iter()
        .enumerate()
        .map(|(i, c)| (c.key, i))
        .collect();
    let mut used = vec![false; old.chunks.len()];
    // Matched chunks must keep their relative order; one that moved before an already matched
    // chunk is treated as changed.
    let mut last_matched = None;
    for (j, chunk) in new.chunks.iter().enumerate() {
        let new_prims = &new.primitives[new.chunk_range(j)];
        match index.get(&chunk.key) {
            Some(&i) if !used[i] => {
                used[i] = true;
                let old_prims = &old.primitives[old.chunk_range(i)];
                if last_matched.is_some_and(|l| i < l) {
                    add_run(old_prims, &mut damage);
                    add_run(new_prims, &mut damage);
                } else {
                    last_matched = Some(i);
                    diff_runs(old_prims, new_prims, &mut damage);
                }
            }
            _ => add_run(new_prims, &mut damage),
        }
    }
    for (i, used) in used.iter().enumerate() {
        if !used {
            add_run(&old.primitives[old.chunk_range(i)], &mut damage);
        }
    }
    expand_for_backdrops(new, &mut damage);
    damage
}

/// What a primitive reads of what is drawn before it, where that decides how it looks.
pub fn backdrop_read(p: &Primitive) -> Option<RectI> {
    match p {
        Primitive::Backdrop(b) => Some(primitive_bounds(p).outset(b.image.read_px(b.scale))),
        Primitive::Shader(s) if s.paint.reads_backdrop() => Some(
            primitive_bounds(p).outset(s.paint.reach_px(s.scale) + s.paint.inputs_read_px(s.scale)),
        ),
        _ => None,
    }
}

/// Adds everything a backdrop reads when a change touches it: it looks different now, and to read
/// it, it has to be drawn again without what was on top of it. That can touch another one, so this
/// goes on until nothing more is added. See `docs/design/16-filters.md`.
pub fn expand_for_backdrops(scene: &Scene, damage: &mut Damage) {
    if damage.is_empty() {
        return;
    }
    let mut reads: Vec<RectI> = scene.primitives.iter().filter_map(backdrop_read).collect();
    loop {
        let before = reads.len();
        reads.retain(|read| {
            let touched = damage.rects().iter().any(|r| r.intersects(read));
            if touched {
                damage.add(*read);
            }
            !touched
        });
        if reads.len() == before || reads.is_empty() {
            return;
        }
    }
}

fn diff_runs(old: &[Primitive], new: &[Primitive], damage: &mut Damage) {
    if old.len() == new.len() {
        for (a, b) in old.iter().zip(new) {
            if let (Primitive::Layer(a), Primitive::Layer(b)) = (a, b) {
                diff_layers(a, b, damage);
            } else if a != b {
                damage.add(primitive_bounds(a));
                damage.add(primitive_bounds(b));
            }
        }
    } else {
        add_run(old, damage);
        add_run(new, damage);
    }
}

fn diff_layers(old: &Layer, new: &Layer, damage: &mut Damage) {
    if !old.same_placement(new) {
        // Everything in it moved on screen.
        damage.add(old.bounds_on_parent());
        damage.add(new.bounds_on_parent());
    } else if !Arc::ptr_eq(&old.content, &new.content) {
        let changed = diff_content(&old.content, &new.content);
        let reach = new.filter.as_ref().map_or(0, |f| f.reach);
        for r in changed.rects() {
            damage.add(new.parent_rect(r.outset(reach)).intersect(&new.clip.rect));
        }
    }
}

/// Adds each primitive on its own: the box around a whole run can be much bigger than the run
/// (scrollbars on two sides, say).
fn add_run(prims: &[Primitive], damage: &mut Damage) {
    for p in prims {
        damage.add(primitive_bounds(p));
    }
}

/// A rectangle containing every pixel the primitive can touch.
pub fn primitive_bounds(p: &Primitive) -> RectI {
    match p {
        Primitive::Quad(q) => q.rect.intersect(&q.clip.rect),
        Primitive::Image(i) => i.area(),
        Primitive::Video(v) => v.area(),
        Primitive::Canvas(c) => c.area(),
        Primitive::Path(d) => d.bounds.intersect(&d.clip.rect),
        Primitive::Shadow(s) => s.bounds().intersect(&s.clip.rect),
        Primitive::Glyphs(run) => glyph_run_bounds(run).intersect(&run.clip.rect),
        Primitive::Layer(l) => l.bounds_on_parent(),
        Primitive::Shader(s) => s.rect.intersect(&s.clip.rect),
        Primitive::Backdrop(b) => b.outer_rect().intersect(&b.clip.rect),
        Primitive::Plane(_) | Primitive::Glass(_) => RectI::default(),
    }
}

fn glyph_run_bounds(run: &GlyphRun) -> RectI {
    let Some(first) = run.glyphs.first() else {
        return RectI::default();
    };
    let mut origins = [first.x, first.x, first.y, first.y];
    for g in &run.glyphs[1..] {
        origins = spread_to(origins, g.x, g.y);
    }
    letters_bounds(
        origins,
        &run.font,
        run.size,
        run.embolden,
        run.skew,
        run.stroke,
    )
}

/// `[x0, x1, y0, y1]` taking in a glyph origin at (`x`, `y`) as well.
pub(crate) fn spread_to([x0, x1, y0, y1]: [f32; 4], x: f32, y: f32) -> [f32; 4] {
    [x0.min(x), x1.max(x), y0.min(y), y1.max(y)]
}

/// Where letters of `font` at `size` can paint, with their origins in `[x0, x1, y0, y1]`: what
/// [`primitive_bounds`] takes a run of them to reach before its clip, and so what culling has to
/// keep too.
pub(crate) fn letters_bounds(
    [x0, x1, y0, y1]: [f32; 4],
    font: &FontData,
    size: f32,
    embolden: bool,
    skew: Option<f32>,
    stroke: f32,
) -> RectI {
    let [ex0, ey0, ex1, ey1] = font_extents(font).map(|e| e * size);
    // Rasterization snaps outward by a pixel and positions in quarter pixels.
    let mut pad = 2.0;
    if embolden {
        pad += size / 24.0 + 1.0;
    }
    // Half of a stroke is outside the letters.
    pad += stroke.max(0.0) / 2.0;
    if let Some(skew) = skew {
        pad += skew.to_radians().tan().abs() * ey1.max(-ey0);
    }
    let left = (x0 + ex0 - pad).floor() as i32;
    let right = (x1 + ex1 + pad).ceil() as i32;
    let top = (y0 - ey1 - pad).floor() as i32;
    let bottom = (y1 - ey0 + pad).ceil() as i32;
    RectI::new(left, top, right - left, bottom - top)
}

thread_local! {
    static EXTENTS: RefCell<HashMap<(u64, u32), [f32; 4]>> = RefCell::new(HashMap::new());
}

/// The box containing every glyph of the font, in ems with y up: `[x_min, y_min, x_max, y_max]`.
fn font_extents(font: &FontData) -> [f32; 4] {
    let key = (font.data.id(), font.index);
    if let Some(e) = EXTENTS.with(|c| c.borrow().get(&key).copied()) {
        return e;
    }
    let e = read_extents(font).unwrap_or([-0.5, -0.5, 1.5, 1.5]);
    EXTENTS.with(|c| c.borrow_mut().insert(key, e));
    e
}

fn read_extents(font: &FontData) -> Option<[f32; 4]> {
    use read_fonts::TableProvider;
    let f = read_fonts::FontRef::from_index(font.data.data(), font.index).ok()?;
    let head = f.head().ok()?;
    let upem = head.units_per_em().max(1) as f32;
    // Include the em box (bitmap glyphs may not be in the outline bounds) and a margin for
    // variations, which can grow glyphs past the default instance's box.
    let m = 0.1;
    Some([
        (head.x_min() as f32 / upem).min(0.0) - m,
        (head.y_min() as f32 / upem).min(-0.3) - m,
        (head.x_max() as f32 / upem).max(1.0) + m,
        (head.y_max() as f32 / upem).max(1.0) + m,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Clip, Quad};
    use anti_webui_style::Color;

    fn quad(x: i32, y: i32, w: i32, h: i32, color: u32) -> Primitive {
        Primitive::Quad(Quad {
            rect: RectI::new(x, y, w, h),
            background: Color::from_rgb(color),
            border_widths: [0; 4],
            border_color: Color::TRANSPARENT,
            radii: [0.0; 4],
            clip: Clip::NONE,
        })
    }

    fn scene(chunks: &[(u64, Vec<Primitive>)]) -> Scene {
        let mut s = Scene {
            width: 200,
            height: 200,
            clear: Color::WHITE,
            ..Default::default()
        };
        for (node, prims) in chunks {
            s.begin_chunk(ChunkKey {
                node: *node,
                part: 0,
            });
            s.primitives.extend(prims.iter().cloned());
        }
        s
    }

    #[test]
    fn identical_scenes_have_no_damage() {
        let a = scene(&[(1, vec![quad(0, 0, 50, 50, 0xff0000)])]);
        assert!(diff(&a, &a.clone()).is_empty());
    }

    #[test]
    fn changed_primitive_damages_old_and_new_bounds() {
        let a = scene(&[
            (1, vec![quad(0, 0, 200, 200, 0xffffff)]),
            (2, vec![quad(10, 10, 20, 20, 0xff0000)]),
        ]);
        let b = scene(&[
            (1, vec![quad(0, 0, 200, 200, 0xffffff)]),
            (2, vec![quad(15, 10, 20, 20, 0xff0000)]),
        ]);
        let d = diff(&a, &b);
        assert_eq!(d.bounds(), RectI::new(10, 10, 25, 20));
    }

    #[test]
    fn inserted_and_removed_chunks_damage_their_bounds() {
        let a = scene(&[
            (1, vec![quad(0, 0, 10, 10, 0)]),
            (2, vec![quad(100, 100, 10, 10, 0)]),
        ]);
        let b = scene(&[
            (1, vec![quad(0, 0, 10, 10, 0)]),
            (3, vec![quad(50, 50, 10, 10, 0)]),
        ]);
        let d = diff(&a, &b);
        assert_eq!(d.rects().len(), 2);
        assert!(d.rects().contains(&RectI::new(50, 50, 10, 10)));
        assert!(d.rects().contains(&RectI::new(100, 100, 10, 10)));
    }

    #[test]
    fn reordered_chunks_are_damaged() {
        let a = scene(&[
            (1, vec![quad(0, 0, 20, 20, 0xff0000)]),
            (2, vec![quad(10, 10, 20, 20, 0x00ff00)]),
        ]);
        let b = scene(&[
            (2, vec![quad(10, 10, 20, 20, 0x00ff00)]),
            (1, vec![quad(0, 0, 20, 20, 0xff0000)]),
        ]);
        assert_eq!(diff(&a, &b).bounds(), RectI::new(0, 0, 20, 20));
    }

    #[test]
    fn size_or_clear_change_damages_everything() {
        let a = scene(&[(1, vec![quad(0, 0, 10, 10, 0)])]);
        let mut b = a.clone();
        b.clear = Color::BLACK;
        assert_eq!(diff(&a, &b).bounds(), RectI::new(0, 0, 200, 200));
    }

    #[test]
    fn disjoint_rectangles_cover_the_same_pixels_once() {
        let mut d = Damage::new();
        // A tall one, a wide one and a square over the corner that the two share.
        for r in [
            RectI::new(0, 0, 20, 200),
            RectI::new(0, 0, 200, 20),
            RectI::new(10, 10, 60, 60),
        ] {
            d.add(r);
        }
        assert_eq!(d.rects().len(), 3);
        let parts = d.disjoint();
        for y in 0..210 {
            for x in 0..210 {
                let inside = |r: &RectI| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
                let was = d.rects().iter().any(inside);
                let times = parts.iter().filter(|r| inside(r)).count();
                assert_eq!(times, usize::from(was), "{x},{y}");
            }
        }
    }

    #[test]
    fn damage_merges_and_stays_bounded() {
        let mut d = Damage::new();
        d.add(RectI::new(0, 0, 10, 10));
        d.add(RectI::new(10, 0, 10, 10));
        assert_eq!(d.rects(), &[RectI::new(0, 0, 20, 10)]);
        for i in 0..50 {
            d.add(RectI::new(i * 37 % 500, i * 53 % 500, 3, 3));
        }
        assert!(d.rects().len() <= MAX_RECTS);
    }

    #[test]
    fn history_unions_recent_frames() {
        let mut h = DamageHistory::default();
        assert!(h.last(1).is_none());
        let mut a = Damage::new();
        a.add(RectI::new(0, 0, 5, 5));
        let mut b = Damage::new();
        b.add(RectI::new(100, 100, 5, 5));
        h.push(a);
        h.push(b);
        assert_eq!(h.last(1).unwrap().rects(), &[RectI::new(100, 100, 5, 5)]);
        assert_eq!(h.last(2).unwrap().rects().len(), 2);
        assert!(h.last(3).is_none());
    }
}
