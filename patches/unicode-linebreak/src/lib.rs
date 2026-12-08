//! Implementation of the Line Breaking Algorithm described in [Unicode Standard Annex #14][UAX14].
//!
//! Given an input text, locates "line break opportunities", or positions appropriate for wrapping
//! lines when displaying text.
//!
//! # Example
//!
//! ```
//! use unicode_linebreak::{linebreaks, BreakOpportunity::{Mandatory, Allowed}};
//!
//! let text = "a b \nc";
//! assert!(linebreaks(text).eq([
//!     (2, Allowed),   // May break after first space
//!     (5, Mandatory), // Must break after line feed
//!     (6, Mandatory)  // Must break at end of text, so that there always is at least one LB
//! ]));
//! ```
//!
//! [UAX14]: https://www.unicode.org/reports/tr14/

#![no_std]
#![deny(missing_docs, missing_debug_implementations)]

/// The [Unicode version](https://www.unicode.org/versions/) conformed to.
pub const UNICODE_VERSION: (u8, u8, u8) = (15, 0, 0);

include!("shared.rs");
include!("tables.rs");

#[cfg(not(target_family = "wasm"))]
const fn build_break_index() -> ([u32; 2681], [u8; 128]) {
    let mut index = [0u32; 2681];
    let mut ascii = [0u8; 128];
    let mut cp = 0u32;
    let mut lp = 0usize;
    let mut i = 0usize;
    while i < 2681 {
        let val = BREAK_VALS[i];
        index[i] = (cp << 8) | (val as u32);
        let mut run_m1 = 0u32;
        let mut shift = 0u32;
        while lp < BREAK_LENS.len() {
            let b = BREAK_LENS[lp];
            lp += 1;
            run_m1 |= ((b & 0x7F) as u32) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        let end = cp + run_m1 + 1;
        let mut c = cp;
        while c < end && c < 128 {
            ascii[c as usize] = val;
            c += 1;
        }
        cp = end;
        i += 1;
    }
    (index, ascii)
}

#[cfg(not(target_family = "wasm"))]
static BREAK_INDEX: ([u32; 2681], [u8; 128]) = build_break_index();

/// Returns the line break property of the specified code point.
///
/// # Examples
///
/// ```
/// use unicode_linebreak::{BreakClass, break_property};
/// assert_eq!(break_property(0x2CF3), BreakClass::Alphabetic);
/// ```
pub fn break_property(codepoint: u32) -> BreakClass {
    #[cfg(not(target_family = "wasm"))]
    if codepoint < 128 {
        return BREAK_CLASS_BY_ID[BREAK_INDEX.1[codepoint as usize] as usize];
    }
    if (0xAC00..=0xD7A3).contains(&codepoint) {
        return if (codepoint - 0xAC00) % 28 == 0 {
            BreakClass::HangulLvSyllable
        } else {
            BreakClass::HangulLvtSyllable
        };
    }
    if codepoint < 0x20000 {
        #[cfg(not(target_family = "wasm"))]
        {
            let key = (codepoint << 8) | 0xFF;
            let idx = BREAK_INDEX.0.partition_point(|&entry| entry <= key).saturating_sub(1);
            return BREAK_CLASS_BY_ID[(BREAK_INDEX.0[idx] & 0xFF) as usize];
        }
        #[cfg(target_family = "wasm")]
        {
            let mut rem = codepoint;
            let mut lp = 0usize;
            for &val in &BREAK_VALS {
                let mut run_m1 = 0u32;
                let mut shift = 0u32;
                while let Some(&b) = BREAK_LENS.get(lp) {
                    lp += 1;
                    run_m1 |= u32::from(b & 0x7F) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                }
                let run = run_m1 + 1;
                if rem < run {
                    return BREAK_CLASS_BY_ID
                        .get(val as usize)
                        .copied()
                        .unwrap_or(XX);
                }
                rem -= run;
            }
            return XX;
        }
    }
    match codepoint {
        0x20000..=0x2FFFD | 0x30000..=0x3FFFD => ID,
        0xE0001 | 0xE0020..=0xE007F | 0xE0100..=0xE01EF => CM,
        _ => XX,
    }
}

/// Break opportunity type.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum BreakOpportunity {
    /// A line must break at this spot.
    Mandatory,
    /// A line is allowed to end at this spot.
    Allowed,
}

#[derive(Clone)]
struct Linebreaks<'a> {
    chars: core::str::CharIndices<'a>,
    len: usize,
    state: u8,
    prev_zwj: bool,
    done: bool,
}

impl Iterator for Linebreaks<'_> {
    type Item = (usize, BreakOpportunity);

    fn next(&mut self) -> Option<Self::Item> {
        use BreakOpportunity::{Allowed, Mandatory};

        while !self.done {
            let (i, cls) = match self.chars.next() {
                Some((i, c)) => (i, break_property(c as u32) as u8),
                None => {
                    self.done = true;
                    (self.len, eot)
                }
            };
            // ZWJ is handled outside the table to reduce its size
            let val = PAIR_TABLE[self.state as usize][cls as usize].wrapping_add(cls);
            let is_mandatory = val & MANDATORY_BREAK_BIT != 0;
            let is_break = val & ALLOWED_BREAK_BIT != 0 && (!self.prev_zwj || is_mandatory);
            self.state = val & !(ALLOWED_BREAK_BIT | MANDATORY_BREAK_BIT);
            self.prev_zwj = cls == BreakClass::ZeroWidthJoiner as u8;
            if is_break {
                return Some((i, if is_mandatory { Mandatory } else { Allowed }));
            }
        }
        None
    }
}

/// Returns an iterator over line break opportunities in the specified string.
///
/// Break opportunities are given as tuples of the byte index of the character succeeding the break
/// and the type.
///
/// Uses the default Line Breaking Algorithm with the tailoring that Complex-Context Dependent
/// (SA) characters get resolved to Ordinary Alphabetic and Symbol Characters (AL) regardless of
/// General_Category.
///
/// # Examples
///
/// ```
/// use unicode_linebreak::{linebreaks, BreakOpportunity::{Mandatory, Allowed}};
/// assert!(linebreaks("Hello world!").eq(vec![(6, Allowed), (12, Mandatory)]));
/// ```
pub fn linebreaks(s: &str) -> impl Iterator<Item = (usize, BreakOpportunity)> + Clone + '_ {
    Linebreaks {
        chars: s.char_indices(),
        len: s.len(),
        state: sot,
        prev_zwj: false,
        done: false,
    }
}

/// Divides the string at the last index where further breaks do not depend on prior context.
///
/// The trivial index at `eot` is excluded.
///
/// A common optimization is to determine only the nearest line break opportunity before the first
/// character that would cause the line to become overfull, requiring backward traversal, of which
/// there are two approaches:
///
/// * Cache breaks from forward traversals
/// * Step backward and with `split_at_safe` find a pos to safely search forward from, repeatedly
///
/// # Examples
///
/// ```
/// use unicode_linebreak::{linebreaks, split_at_safe};
/// let s = "Not allowed to break within em dashes: — —";
/// let (prev, safe) = split_at_safe(s);
/// let n = prev.len();
/// assert!(linebreaks(safe).eq(linebreaks(s).filter_map(|(i, x)| i.checked_sub(n).map(|i| (i, x)))));
/// ```
pub fn split_at_safe(s: &str) -> (&str, &str) {
    let mut chars = s.char_indices().rev().scan(None, |state, (i, c)| {
        let cls = break_property(c as u32);
        let is_safe_pair = state
            .replace(cls)
            .map_or(false, |prev| is_safe_pair(cls, prev)); // Reversed since iterating backwards
        Some((i, is_safe_pair))
    });
    chars.find(|&(_, is_safe_pair)| is_safe_pair);
    // Include preceding char for `linebreaks` to pick up break before match (disallowed after sot)
    s.split_at(chars.next().map_or(0, |(i, _)| i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        assert_eq!(break_property(0xA), BreakClass::LineFeed);
        assert_eq!(break_property(0xDB80), BreakClass::Surrogate);
        assert_eq!(break_property(0xe01ef), BreakClass::CombiningMark);
        assert_eq!(break_property(0x10ffff), BreakClass::Unknown);
    }
}
