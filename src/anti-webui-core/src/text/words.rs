//! Whole words of scripts written without spaces, where finding them takes a dictionary that isn't
//! built in: a browser has one of its own. See "辞書" in `docs/design/42-platform-web.md`.

use icu_properties::CodePointMapData;
use icu_properties::props::Script;
use std::cell::RefCell;
use std::rc::Rc;

/// Where the words of a text begin, in bytes.
type Segmenter = Rc<dyn Fn(&str) -> Vec<usize>>;

thread_local! {
    static SEGMENTER: RefCell<Option<Segmenter>> = const { RefCell::new(None) };
}

/// How far around a point words are looked for, in bytes.
const AROUND: usize = 300;

/// Says how to find words.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[doc(hidden)]
pub fn set_word_segmenter(segmenter: Segmenter) {
    SEGMENTER.with(|s| *s.borrow_mut() = Some(segmenter));
}

fn has_no_spaces(c: char) -> bool {
    matches!(
        CodePointMapData::<Script>::new().get(c),
        Script::Han
            | Script::Hiragana
            | Script::Katakana
            | Script::Thai
            | Script::Lao
            | Script::Khmer
            | Script::Myanmar
    )
}

/// The word at `range`, which was found without a dictionary, as the segmenter has it.
pub(crate) fn whole_word(text: &str, range: (usize, usize)) -> (usize, usize) {
    let (start, _) = range;
    let Some(first) = text.get(start..).and_then(|t| t.chars().next()) else {
        return range;
    };
    if !has_no_spaces(first) {
        return range;
    }
    let Some(segmenter) = SEGMENTER.with(|s| s.borrow().clone()) else {
        return range;
    };
    let edge = |c: char| c.is_whitespace() || c.is_control();
    let mut from = start.saturating_sub(AROUND);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let mut to = (start + AROUND).min(text.len());
    while !text.is_char_boundary(to) {
        to -= 1;
    }
    let before = &text[from..start];
    if let Some((i, c)) = before.char_indices().rev().find(|(_, c)| edge(*c)) {
        from += i + c.len_utf8();
    }
    let to = text[start..to].find(edge).map_or(to, |i| start + i);
    let begins = segmenter(&text[from..to]);
    let at = start - from;
    let a = begins
        .iter()
        .rev()
        .find(|b| **b <= at)
        .copied()
        .unwrap_or(0);
    let b = begins.iter().find(|b| **b > at).copied();
    (from + a, from + b.unwrap_or(to - from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_segmenter_decides_where_there_are_no_spaces() {
        let text = "Hi 日本語です。";
        let at = text.find('語').unwrap();
        let alone = (at, at + 3);
        assert_eq!(whole_word(text, alone), alone);
        set_word_segmenter(Rc::new(|t| {
            assert_eq!(t, "日本語です。");
            vec![0, 9, 15]
        }));
        assert_eq!(&text[3..12], "日本語");
        assert_eq!(whole_word(text, alone), (3, 12));
        assert_eq!(whole_word(text, (0, 2)), (0, 2));
        assert_eq!(whole_word(text, (18, 21)), (18, 21));
        assert_eq!(whole_word(text, (text.len(), text.len())), (21, 21));
    }
}
