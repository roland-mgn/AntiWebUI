//! Fonts that come over the network in pieces, where there are no fonts of a system to use: the
//! `@font-face` rules of a style sheet, of which only what the text shown needs is fetched, by
//! `unicode-range`, as browsers do. See "フォント" in `docs/design/42-platform-web.md`.

use super::{TextSystem, with_text};
use anti_webui_style::{FontFamily, FontStyle, FontWeight};
use icu_properties::CodePointSetData;
use icu_properties::props::EmojiPresentation;
use parley::fontique::{Blob, FallbackKey, FontInfoOverride, GenericFamily};
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

/// A `@font-face` rule.
#[derive(Clone, Debug, PartialEq)]
struct Face {
    family: String,
    italic: bool,
    weights: (f32, f32),
    url: String,
    /// Sorted. Everything, if the rule doesn't say.
    ranges: Vec<RangeInclusive<u32>>,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unused,
    Wanted,
    Loading,
    Loaded,
    Failed,
}

impl Face {
    fn covers(&self, c: u32) -> bool {
        let after = self.ranges.partition_point(|r| *r.end() < c);
        self.ranges.get(after).is_some_and(|r| r.contains(&c))
    }

    /// How far off a style is from the one asked for.
    fn distance(&self, weight: f32, italic: bool) -> f32 {
        let off = (self.weights.0 - weight).max(weight - self.weights.1);
        off.max(0.0) + if self.italic == italic { 0.0 } else { 10_000.0 }
    }
}

/// A file to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceRequest {
    pub id: usize,
    pub url: String,
}

/// What text was looked at for: its families, weight and whether it is italic.
type Look = (FontFamily, u16, bool);

#[derive(Default)]
pub(super) struct Faces {
    faces: Vec<Face>,
    /// The families in the order of the style sheets, and the names of their pieces that are here.
    families: Vec<(String, Vec<String>)>,
    /// The characters that were already looked at.
    seen: HashMap<Look, HashSet<char>>,
    /// Goes up as fonts come in.
    pub arrivals: u64,
}

fn is_emoji_family(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("emoji")
}

fn is_mono_family(name: &str) -> bool {
    name.to_ascii_lowercase().contains("mono")
}

/// Whether a family stands for `generic`, going by its name.
fn stands_for(name: &str, generic: GenericFamily) -> bool {
    match generic {
        GenericFamily::Emoji => is_emoji_family(name),
        _ => !is_emoji_family(name),
    }
}

impl Faces {
    fn family(&self, name: &str) -> Option<usize> {
        self.families
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// The families in the order text without one of its own goes through them.
    fn order(&self, mono: bool) -> impl Iterator<Item = &str> {
        let pass = move |n: &&str, first: bool| (is_mono_family(n) == mono) == first;
        let names = || self.families.iter().map(|(n, _)| n.as_str());
        let text = move |first| names().filter(move |n| !is_emoji_family(n) && pass(n, first));
        text(true)
            .chain(text(false))
            .chain(names().filter(|n| is_emoji_family(n)))
    }

    /// Asks for the pieces of `family` with the character, in the closest style. Whether the family
    /// has it.
    fn want(&mut self, family: &str, c: char, weight: f32, italic: bool) -> Option<State> {
        let mut best: Option<(f32, usize)> = None;
        for (i, f) in self.faces.iter().enumerate() {
            if f.state != State::Failed
                && f.family.eq_ignore_ascii_case(family)
                && f.covers(c as u32)
            {
                let d = f.distance(weight, italic);
                if best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, i));
                }
            }
        }
        let face = &mut self.faces[best?.1];
        if face.state == State::Unused {
            face.state = State::Wanted;
        }
        Some(face.state)
    }
}

impl TextSystem {
    /// Asks for what fonts the text needs and aren't here. Whether something is on its way.
    pub(super) fn want_faces(
        &mut self,
        text: &str,
        family: &FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> bool {
        if self.faces.faces.is_empty() {
            return false;
        }
        let italic = style == FontStyle::Italic;
        let look = (family.clone(), weight.0, italic);
        let seen = self.faces.seen.entry(look.clone()).or_default();
        let mut new: Vec<char> = text
            .chars()
            .filter(|c| !c.is_control() && !seen.contains(c))
            .collect();
        if new.is_empty() {
            return false;
        }
        new.sort_unstable();
        new.dedup();
        let mut waits = false;
        for c in new {
            let state = self.want_char(c, family, weight.0 as f32, italic);
            let waiting = matches!(state, Some(State::Wanted | State::Loading));
            waits |= waiting;
            // What is on its way is looked at again, so that all text with it knows that it waits.
            if !waiting && let Some(seen) = self.faces.seen.get_mut(&look) {
                seen.insert(c);
            }
        }
        waits
    }

    fn want_char(
        &mut self,
        c: char,
        family: &FontFamily,
        weight: f32,
        italic: bool,
    ) -> Option<State> {
        use parley::FontFamilyName;
        // These show in color even where the font of the text has them.
        if CodePointSetData::new::<EmojiPresentation>().contains(c) {
            let emoji = self.faces.order(false).find(|n| is_emoji_family(n));
            if let Some(name) = emoji.map(str::to_owned)
                && let Some(state) = self.faces.want(&name, c, weight, italic)
            {
                return Some(state);
            }
        }
        let mut mono = false;
        for name in FontFamilyName::parse_css_list(&family.0).map_while(Result::ok) {
            match name {
                FontFamilyName::Named(name) => {
                    if self.faces.family(&name).is_some() {
                        if let Some(state) = self.faces.want(&name, c, weight, italic) {
                            return Some(state);
                        }
                    } else if self.program_font_has(&name, c) {
                        return None;
                    }
                }
                FontFamilyName::Generic(g) => {
                    mono |= matches!(g, GenericFamily::Monospace | GenericFamily::UiMonospace);
                    break;
                }
            }
        }
        let order: Vec<String> = self.faces.order(mono).map(str::to_owned).collect();
        order
            .iter()
            .find_map(|name| self.faces.want(name, c, weight, italic))
    }

    /// Whether a font the program registered has the character.
    fn program_font_has(&mut self, name: &str, c: char) -> bool {
        let collection = &mut self.fcx.collection;
        let Some(family) = collection
            .family_id(name)
            .and_then(|id| collection.family(id))
        else {
            return false;
        };
        family.fonts().iter().any(|font| {
            font.load(Some(&mut self.fcx.source_cache))
                .is_some_and(|blob| {
                    font.charmap_index()
                        .charmap(blob.as_ref())
                        .is_some_and(|map| map.map(c as u32).is_some_and(|g| g != 0))
                })
        })
    }

    /// The names to look fonts up by for a family of the style sheets: one for each piece here.
    pub(super) fn piece_names(&self, name: &str) -> Option<&[String]> {
        let at = self.faces.family(name)?;
        Some(&self.faces.families[at].1)
    }

    /// Puts the pieces that are here behind the generic names, and after everything else.
    pub(super) fn use_faces(&mut self) {
        if self.faces.families.is_empty() {
            return;
        }
        let faces = &self.faces;
        let collection = &mut self.fcx.collection;
        let mut ids = |mono: bool, generic: GenericFamily| -> Vec<_> {
            faces
                .order(mono)
                .filter(|n| stands_for(n, generic))
                .filter_map(|n| faces.family(n))
                .flat_map(|at| &faces.families[at].1)
                .filter_map(|piece| collection.family_id(piece))
                .collect()
        };
        let text = ids(false, GenericFamily::SansSerif);
        let mono = ids(true, GenericFamily::Monospace);
        let emoji = ids(false, GenericFamily::Emoji);
        for generic in GenericFamily::all() {
            let ids = match generic {
                GenericFamily::Monospace | GenericFamily::UiMonospace => &mono,
                GenericFamily::Emoji => &emoji,
                _ => &text,
            };
            collection.set_generic_families(*generic, ids.iter().copied());
        }
        for script in self.prepared.clone() {
            self.use_faces_for(script);
        }
    }

    /// What text in a script falls back to.
    pub(super) fn use_faces_for(&mut self, script: super::IcuScript) {
        if self.faces.families.is_empty() {
            return;
        }
        let Some(script) = super::fontique_script(script) else {
            return;
        };
        let collection = &mut self.fcx.collection;
        let mut ids: Vec<_> = collection
            .generic_families(GenericFamily::SansSerif)
            .collect();
        ids.extend(collection.generic_families(GenericFamily::Emoji));
        let with_locale = FallbackKey::new(script, self.locale.as_ref());
        for key in [Some(FallbackKey::from(script)), Some(with_locale)] {
            let key = key.filter(|k| k.is_tracked() || *k == FallbackKey::from(script));
            if let Some(key) = key {
                collection.set_fallbacks(key, ids.iter().copied());
            }
        }
    }
}

/// Adds the `@font-face` rules of a style sheet. `resolve` makes an address in it absolute. The
/// families come in order: text without a font of its own takes the first that has the character,
/// `monospace` the first with "mono" in its name, and emoji the first with "emoji" in its. Returns
/// how many rules there were.
#[doc(hidden)]
pub fn add_font_faces(css: &str, resolve: impl Fn(&str) -> String) -> usize {
    let mut faces = parse(css);
    for f in &mut faces {
        f.url = resolve(&f.url);
    }
    let count = faces.len();
    with_text(|ts| {
        for f in &faces {
            if ts.faces.family(&f.family).is_none() {
                ts.faces.families.push((f.family.clone(), Vec::new()));
            }
        }
        ts.faces.faces.append(&mut faces);
        ts.faces.seen.clear();
        ts.with_stand_ins.clear();
        ts.fonts_generation += 1;
    });
    crate::tree::with_doc(|d| d.invalidate_all_layout());
    count
}

/// The files that text laid out since the last time needs.
#[doc(hidden)]
pub fn take_font_requests() -> Vec<FaceRequest> {
    with_text(|ts| {
        let wanted = ts.faces.faces.iter_mut().enumerate();
        wanted
            .filter(|(_, f)| f.state == State::Wanted)
            .map(|(id, f)| {
                f.state = State::Loading;
                FaceRequest {
                    id,
                    url: f.url.clone(),
                }
            })
            .collect()
    })
}

/// Whether some files haven't come yet.
#[doc(hidden)]
pub fn fonts_loading() -> bool {
    with_text(|ts| {
        let mut faces = ts.faces.faces.iter();
        faces.any(|f| matches!(f.state, State::Wanted | State::Loading))
    })
}

/// Whether there is any font to show text with.
#[doc(hidden)]
pub fn has_fonts() -> bool {
    with_text(|ts| ts.fcx.collection.family_names().next().is_some())
}

/// Takes in files that came, as TrueType or OpenType, or `None` for those that couldn't be had. Only
/// text that was waiting for some is shaped again.
#[doc(hidden)]
pub fn fonts_arrived(files: Vec<(usize, Option<Vec<u8>>)>) {
    let mut changed = false;
    with_text(|ts| {
        for (id, data) in files {
            let Some(face) = ts.faces.faces.get(id).cloned() else {
                continue;
            };
            let piece = data.and_then(|data| ts.add_piece(id, &face, data));
            ts.faces.faces[id].state = match piece {
                Some(_) => State::Loaded,
                None => State::Failed,
            };
            if let Some(piece) = piece
                && let Some(at) = ts.faces.family(&face.family)
            {
                let pieces = &mut ts.faces.families[at].1;
                if !pieces.contains(&piece) {
                    pieces.push(piece);
                }
            }
            changed = true;
        }
        if changed {
            ts.faces.arrivals += 1;
            // What failed may be in another family.
            ts.faces.seen.clear();
            ts.with_stand_ins.clear();
            ts.centrals.clear();
            ts.averages.clear();
            ts.use_faces();
        }
    });
    if changed {
        crate::tree::with_doc(|d| d.invalidate_waiting_text());
    }
}

impl TextSystem {
    /// Registers a piece under a name of its own: fontique takes one font of a family by its style,
    /// without looking for the character in the others. The same piece in other weights shares it.
    fn add_piece(&mut self, id: usize, face: &Face, data: Vec<u8>) -> Option<String> {
        let first = self
            .faces
            .faces
            .iter()
            .position(|f| f.family == face.family && f.ranges == face.ranges)
            .unwrap_or(id);
        let name = format!("{}#{first}", face.family);
        let info = FontInfoOverride {
            family_name: Some(&name),
            ..Default::default()
        };
        let blob = Blob::new(Arc::new(data));
        let found = self.fcx.collection.register_fonts(blob, Some(info));
        (!found.is_empty()).then_some(name)
    }
}

/// The `@font-face` rules of a style sheet. What it doesn't understand it leaves out, as CSS does.
fn parse(css: &str) -> Vec<Face> {
    let css = without_comments(css);
    let mut out = Vec::new();
    let mut rest = css.as_str();
    while let Some(at) = rest.find("@font-face") {
        rest = &rest[at + "@font-face".len()..];
        let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) else {
            break;
        };
        if open < close
            && let Some(face) = parse_rule(&rest[open + 1..close])
        {
            out.push(face);
        }
        rest = &rest[close + 1..];
    }
    out
}

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..]
            .find("*/")
            .map_or("", |end| &rest[at + 4 + end..]);
    }
    out.push_str(rest);
    out
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches(['"', '\''])
}

fn parse_rule(body: &str) -> Option<Face> {
    let mut face = Face {
        family: String::new(),
        italic: false,
        weights: (400.0, 400.0),
        url: String::new(),
        ranges: vec![0..=0x10_FFFF],
        state: State::Unused,
    };
    for declaration in declarations(body) {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "font-family" => face.family = unquote(value).to_owned(),
            "font-style" => {
                face.italic = value.starts_with("italic") || value.starts_with("oblique")
            }
            "font-weight" => {
                let mut numbers = value.split_whitespace().filter_map(|w| match w {
                    "normal" => Some(400.0),
                    "bold" => Some(700.0),
                    n => n.parse().ok(),
                });
                if let Some(low) = numbers.next() {
                    face.weights = (low, numbers.next().unwrap_or(low));
                }
            }
            "src" => face.url = parse_src(value)?,
            "unicode-range" => face.ranges = parse_ranges(value),
            _ => {}
        }
    }
    (!face.family.is_empty() && !face.url.is_empty() && !face.ranges.is_empty()).then_some(face)
}

/// Splits at the semicolons that aren't in quotes or parentheses, as in a `data:` address.
fn declarations(body: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth, mut quote) = (Vec::new(), 0, 0, None);
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ';') if depth <= 0 => {
                out.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&body[start..]);
    out
}

/// The first address in a format that can be read: not WOFF 1, SVG or EOT.
fn parse_src(value: &str) -> Option<String> {
    let mut rest = value;
    while let Some(at) = rest.find("url(") {
        rest = &rest[at + 4..];
        let end = rest.find(')')?;
        let url = unquote(&rest[..end]);
        rest = &rest[end + 1..];
        // What the source says of itself is before the next comma.
        let says = rest.split(',').next().unwrap_or("");
        let format = says.find("format(").map(|i| {
            let f = &says[i + 7..];
            unquote(f.split(')').next().unwrap_or("")).to_ascii_lowercase()
        });
        let readable = match format.as_deref() {
            Some(f) => ["woff2", "truetype", "opentype"]
                .iter()
                .any(|k| f.starts_with(k)),
            None => !url.ends_with(".woff") && !url.ends_with(".eot") && !url.ends_with(".svg"),
        };
        if readable {
            return Some(url.to_owned());
        }
    }
    None
}

fn parse_ranges(value: &str) -> Vec<RangeInclusive<u32>> {
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    let mut out: Vec<_> = value
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            let part = part.strip_prefix("U+").or(part.strip_prefix("u+"))?;
            let (low, high) = match part.split_once('-') {
                Some((low, high)) => (hex(low)?, hex(high)?),
                None => (hex(&part.replace('?', "0"))?, hex(&part.replace('?', "F"))?),
            };
            (low <= high).then_some(low..=high)
        })
        .collect();
    out.sort_by_key(|r| *r.start());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = "/* [0] */ @font-face { font-family: 'Noto Sans JP'; font-style: normal;
        font-weight: 100 900; src: url(a.woff2) format('woff2'); unicode-range: U+3042, U+4E00-4E8C; }
        @font-face { font-family: 'Noto Sans JP'; font-weight: 100 900;
        src: url('old.woff') format('woff'), url(\"b.ttf\") format('truetype');
        unicode-range: U+0-FF, U+26??; }
        @font-face { font-family: \"Some Mono\"; src: url(m.woff2); unicode-range: U+0-7F }
        @font-face { font-family: Broken; }";

    #[test]
    fn reads_font_face_rules() {
        let faces = parse(CSS);
        assert_eq!(faces.len(), 3);
        assert_eq!(faces[0].url, "a.woff2");
        assert_eq!(faces[0].weights, (100.0, 900.0));
        assert!(faces[0].covers(0x4e01) && !faces[0].covers(0x4e8d) && !faces[0].covers(0x41));
        // WOFF 1 isn't read, and `?` is any digit.
        assert_eq!(faces[1].url, "b.ttf");
        assert!(faces[1].covers(0x2665) && !faces[1].covers(0x2700));
        assert_eq!(faces[2].weights, (400.0, 400.0));
        assert_eq!(faces[2].family, "Some Mono");
    }

    #[test]
    fn a_data_address_is_one_value() {
        let faces = parse("@font-face{font-family:A;src:url(data:font/ttf;base64,AAEA)}");
        assert_eq!(faces[0].url, "data:font/ttf;base64,AAEA");
        assert!(faces[0].covers(0x1f600));
    }

    fn want(text: &str, family: &str) -> bool {
        with_text(|ts| {
            ts.want_faces(
                text,
                &FontFamily::from(family),
                FontWeight(400),
                FontStyle::Normal,
            )
        })
    }

    fn urls() -> Vec<String> {
        take_font_requests().into_iter().map(|r| r.url).collect()
    }

    #[test]
    fn only_what_the_text_needs_is_asked_for() {
        assert_eq!(add_font_faces(CSS, |u| format!("fonts/{u}")), 3);
        assert!(want("あ", "sans-serif"));
        assert_eq!(urls(), ["fonts/a.woff2"]);
        assert!(fonts_loading());
        // The same piece isn't fetched twice, but the text still waits for it.
        assert!(want("一あ", "sans-serif"));
        assert!(urls().is_empty());
        // Nothing has this one: nothing to wait for.
        assert!(!want("ก", "sans-serif"));
        assert!(want("x", "monospace"));
        assert_eq!(urls(), ["fonts/m.woff2"]);
        assert!(want("é", "monospace"));
        assert_eq!(urls(), ["fonts/b.ttf"]);
    }

    #[test]
    fn text_goes_on_without_what_cannot_be_had() {
        add_font_faces(CSS, str::to_owned);
        assert!(want("あ", "sans-serif"));
        let id = take_font_requests()[0].id;
        fonts_arrived(vec![(id, None)]);
        assert!(!fonts_loading());
        assert!(!want("あ", "sans-serif"));
        assert!(urls().is_empty());
    }
}
