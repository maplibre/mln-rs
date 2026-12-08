//! Lines and runs of text in visual order.
//!
//! The `unicode-bidi` crate resolves levels and visual runs (UAX #9), and
//! this module writes them: runs in visual order, RTL runs reversed by
//! character with each character replaced by its `Bidi_Mirroring_Glyph`
//! (rule L4, which unicode-bidi leaves to the renderer; `crate::text::bidi_mirroring`,
//! from the same Unicode version as unicode-bidi's tables), and BiDi controls
//! removed.
//!
//! The line splitters take line break points as offsets into the text, in
//! characters. Each must end a nonempty line within the text (`0 < point <=
//! len`); the end of each paragraph is a line break point whether or not the
//! caller passes it.

use std::ops::Range;

use mln_style::collections::VecSet;
use unicode_bidi::BidiClass;
#[cfg(not(target_family = "wasm"))]
use unicode_bidi::BidiInfo;

use crate::text::bidi_mirroring::{BIDI_MIRRORING_ADJACENT, BIDI_MIRRORING_PAIRS};
use crate::text::tagged_string::{SectionIndex, StyledText};

/// Whether the first character in `text` with a strong direction runs right
/// to left.
#[must_use]
pub fn starts_right_to_left(text: &[char]) -> bool {
    for &ch in text {
        match unicode_bidi::bidi_class(ch) {
            BidiClass::L => return false,
            BidiClass::R | BidiClass::AL => return true,
            _ => {}
        }
    }
    false
}

/// The character's `Bidi_Mirroring_Glyph`, or the character itself if it has
/// none.
fn mirror(c: char) -> char {
    let Ok(cp) = u16::try_from(u32::from(c)) else {
        return c;
    };
    let mapped = match BIDI_MIRRORING_ADJACENT.binary_search(&cp) {
        Ok(_) => cp + 1,
        Err(i) if i > 0 && BIDI_MIRRORING_ADJACENT[i - 1] + 1 == cp => cp - 1,
        Err(_) => {
            for &(a, b) in &BIDI_MIRRORING_PAIRS {
                if cp == a {
                    return char::from_u32(u32::from(b)).unwrap_or(c);
                }
                if cp == b {
                    return char::from_u32(u32::from(a)).unwrap_or(c);
                }
            }
            return c;
        }
    };
    char::from_u32(u32::from(mapped)).unwrap_or(c)
}

/// Whether `c` is a BiDi control that visual-order text leaves out.
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        // ZWNJ, ZWJ, LRM and RLM
        '\u{200C}'..='\u{200F}'
        // LRE, RLE, PDF, LRO and RLO
        | '\u{202A}'..='\u{202E}'
        // LRI, RLI, FSI and PDI
        | '\u{2066}'..='\u{2069}'
    )
}

/// Appends the run `src` to `out` in visual order without BiDi controls: an
/// RTL run reversed, each character mirrored, and an LTR run as it is.
fn write_run(src: &[char], rtl: bool, out: &mut Vec<char>) {
    if rtl {
        for &c in src.iter().rev() {
            if !is_bidi_control(c) {
                out.push(mirror(c));
            }
        }
    } else {
        for &c in src {
            if !is_bidi_control(c) {
                out.push(c);
            }
        }
    }
}

/// Whether the bidi analysis leaves all of `text` at level 0, left to right
/// in logical order: no character in it runs right to left, is an Arabic
/// number, or opens an embedding, override or isolate.
fn is_pure_ltr(text: &[char]) -> bool {
    use BidiClass::{AL, AN, FSI, LRE, LRI, LRO, R, RLE, RLI, RLO};
    !text.iter().any(|&c| matches!(unicode_bidi::bidi_class(c), R | AL | AN | LRE | RLE | LRO | RLO | LRI | RLI | FSI))
}

/// The lines of text `len` characters long that end at `line_breaks` (which
/// must already include paragraph ends), so that no line crosses a paragraph
/// boundary.
fn line_ranges(len: usize, line_breaks: VecSet<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::with_capacity(line_breaks.len());
    let mut start = 0;
    // A release build drops points outside the text rather than panic.
    for end in line_breaks {
        if 0 < end && end <= len {
            out.push(start..end);
            start = end;
        }
    }
    out
}

/// Calls `visit` with the end of each paragraph of `text`: after each
/// paragraph separator, and at the end of the text.
fn for_each_paragraph_end(text: &[char], visit: &mut dyn FnMut(usize)) {
    for (i, &c) in text.iter().enumerate() {
        if unicode_bidi::bidi_class(c) == BidiClass::B {
            visit(i + 1);
        }
    }
    visit(text.len());
}

/// Inserts paragraph ends into `line_breaks` and returns the line ranges.
fn lines(len: usize, mut line_breaks: VecSet<usize>, text: &[char]) -> Vec<Range<usize>> {
    debug_assert!(
        line_breaks.iter().all(|&point| 0 < point && point <= len),
        "line breaks {line_breaks:?} outside 1..={len}"
    );
    for_each_paragraph_end(text, &mut |end| {
        line_breaks.insert(end);
    });
    line_ranges(len, line_breaks)
}

/// A run of text in one direction, in logical order.
#[derive(Clone, Debug, PartialEq)]
pub struct BiDiRun {
    pub(crate) text: Vec<char>,
    pub(crate) rtl: bool,
}

/// The bidi analysis of text given as characters. unicode-bidi reads text
/// as UTF-8 or UTF-16 and indexes it by code unit, so the text goes through
/// UTF-8, and this maps between its byte offsets and the characters'
/// indices.
#[cfg(not(target_family = "wasm"))]
struct Analysis<'text> {
    info: BidiInfo<'text>,
    /// The byte offset of each character and of the end of the text; empty
    /// when the text is ASCII, where the two are the same.
    offsets: Vec<usize>,
}

#[cfg(not(target_family = "wasm"))]
impl<'text> Analysis<'text> {
    fn new(text: &[char], utf8: &'text mut String) -> Self {
        let mut total_bytes = 0;
        for &c in text {
            total_bytes += c.len_utf8();
        }
        utf8.reserve(total_bytes);
        for &c in text {
            utf8.push(c);
        }
        let offsets = if utf8.len() == text.len() {
            Vec::new()
        } else {
            let mut offsets = Vec::with_capacity(text.len() + 1);
            let mut offset = 0;
            offsets.push(0);
            for &c in text {
                offset += c.len_utf8();
                offsets.push(offset);
            }
            offsets
        };
        Analysis { info: BidiInfo::new(utf8, None), offsets }
    }

    /// The byte offset of the character at `index`, or of the text's end.
    fn byte(&self, index: usize) -> usize {
        if self.offsets.is_empty() { index } else { self.offsets[index] }
    }

    /// The index of the character that starts at byte `offset`, or of the
    /// text's end.
    fn char(&self, offset: usize) -> usize {
        if self.offsets.is_empty() { offset } else { self.offsets.partition_point(|&o| o < offset) }
    }

    fn chars(&self, bytes: Range<usize>) -> Range<usize> {
        self.char(bytes.start)..self.char(bytes.end)
    }

    /// The text's paragraphs, as ranges of characters.
    fn paragraphs(&self) -> impl Iterator<Item = Range<usize>> {
        self.info.paragraphs.iter().map(|paragraph| self.chars(paragraph.range.clone()))
    }

    /// The lines of the text that end at `line_breaks` and at the ends of its
    /// paragraphs.
    fn lines(&self, mut line_breaks: VecSet<usize>) -> Vec<Range<usize>> {
        let len = self.char(self.info.text.len());
        debug_assert!(
            line_breaks.iter().all(|&point| 0 < point && point <= len),
            "line breaks {line_breaks:?} outside 1..={len}"
        );
        for paragraph in self.paragraphs() {
            line_breaks.insert(paragraph.end);
        }
        line_ranges(len, line_breaks)
    }

    /// The visual runs of `line`, a nonempty line of the text within one
    /// paragraph: whether each runs right to left, and its logical range, in
    /// visual order.
    fn line_runs(&self, line: Range<usize>) -> Vec<(bool, Range<usize>)> {
        let line = self.byte(line.start)..self.byte(line.end);
        let paragraphs = &self.info.paragraphs;
        let paragraph = &paragraphs[paragraphs.partition_point(|p| p.range.end <= line.start)];
        let (levels, runs) = self.info.visual_runs(paragraph, line);
        let mut out = Vec::with_capacity(runs.len());
        for run in runs {
            out.push((levels[run.start].is_rtl(), self.chars(run)));
        }
        out
    }
}

/// Compact UAX #9 bidi engine operating directly on `&[char]` for `wasm32`,
/// reusing `unicode_bidi`'s patched `bidi_class` and bracket tables without
/// pulling in `unicode_bidi`'s generic UTF-8/UTF-16 `BidiInfo` machinery.
#[cfg(any(target_family = "wasm", test))]
mod compact_bidi {
    use std::ops::Range;

    use mln_style::collections::VecSet;
    use unicode_bidi::{BidiClass, BidiDataSource as _, HardcodedBidiData};

    use super::line_ranges;

    const MAX_DEPTH: u8 = 125;

    pub(super) struct CompactAnalysis {
        orig_classes: Vec<BidiClass>,
        levels: Vec<u8>,
        paragraphs: Vec<(Range<usize>, u8)>,
    }

    impl CompactAnalysis {
        #[cfg_attr(target_family = "wasm", inline(never))]
        pub(super) fn new(text: &[char]) -> Self {
            let len = text.len();
            let orig_classes: Vec<BidiClass> = text.iter().map(|&c| unicode_bidi::bidi_class(c)).collect();
            let mut classes = orig_classes.clone();
            let mut levels = vec![0u8; len];
            let mut paragraphs = Vec::new();

            // P1: split into paragraphs at each BidiClass::B.
            let mut start = 0;
            for (i, &cls) in orig_classes.iter().enumerate() {
                if cls == BidiClass::B {
                    let end = i + 1;
                    let para_level = first_strong_level(&orig_classes[start..end]);
                    resolve_paragraph(text, &orig_classes, &mut classes, &mut levels, start..end, para_level);
                    paragraphs.push((start..end, para_level));
                    start = end;
                }
            }
            if start < len {
                let para_level = first_strong_level(&orig_classes[start..len]);
                resolve_paragraph(text, &orig_classes, &mut classes, &mut levels, start..len, para_level);
                paragraphs.push((start..len, para_level));
            }

            Self { orig_classes, levels, paragraphs }
        }

        pub(super) fn paragraphs(&self) -> impl Iterator<Item = Range<usize>> + '_ {
            self.paragraphs.iter().map(|(r, _)| r.clone())
        }

        pub(super) fn lines(&self, mut line_breaks: VecSet<usize>) -> Vec<Range<usize>> {
            let len = self.levels.len();
            for (r, _) in &self.paragraphs {
                line_breaks.insert(r.end);
            }
            line_ranges(len, line_breaks)
        }

        #[cfg_attr(target_family = "wasm", inline(never))]
        pub(super) fn line_runs(&self, line: Range<usize>) -> Vec<(bool, Range<usize>)> {
            let p_idx = self.paragraphs.partition_point(|(r, _)| r.end <= line.start);
            let para_level = self.paragraphs.get(p_idx).map_or(0, |&(_, l)| l);
            let mut line_levels = self.levels[line.clone()].to_vec();

            // L1: reset segment/paragraph separators and trailing whitespace/isolates/explicit controls.
            let mut reset_start: Option<usize> = None;
            for (offset, &orig) in self.orig_classes[line.clone()].iter().enumerate() {
                match orig {
                    BidiClass::B | BidiClass::S => {
                        line_levels[offset] = para_level;
                        if let Some(rs) = reset_start.take() {
                            line_levels[rs..offset].fill(para_level);
                        }
                    }
                    c if is_l1_resettable(c) => {
                        if reset_start.is_none() {
                            reset_start = Some(offset);
                        }
                    }
                    _ => reset_start = None,
                }
            }
            if let Some(rs) = reset_start {
                line_levels[rs..].fill(para_level);
            }

            // Build contiguous level runs.
            let mut runs: Vec<(u8, Range<usize>)> = Vec::new();
            let mut max_level = 0u8;
            let mut min_odd = u8::MAX;
            let mut pos = 0;
            while pos < line_levels.len() {
                let lvl = line_levels[pos];
                let run_start = pos;
                while pos < line_levels.len() && line_levels[pos] == lvl {
                    pos += 1;
                }
                max_level = max_level.max(lvl);
                if lvl & 1 == 1 {
                    min_odd = min_odd.min(lvl);
                }
                runs.push((lvl, (line.start + run_start)..(line.start + pos)));
            }

            // L2: reverse contiguous sequences of runs at >= lvl, from max_level down to min_odd.
            if min_odd <= max_level {
                let mut lvl = max_level;
                loop {
                    let mut idx = 0;
                    while idx < runs.len() {
                        if runs[idx].0 >= lvl {
                            let s = idx;
                            while idx < runs.len() && runs[idx].0 >= lvl {
                                idx += 1;
                            }
                            runs[s..idx].reverse();
                        } else {
                            idx += 1;
                        }
                    }
                    if lvl == min_odd {
                        break;
                    }
                    lvl -= 1;
                }
            }

            runs.into_iter().map(|(lvl, r)| (lvl & 1 == 1, r)).collect()
        }
    }

    fn is_removed_by_x9(c: BidiClass) -> bool {
        matches!(c, BidiClass::RLE | BidiClass::LRE | BidiClass::RLO | BidiClass::LRO | BidiClass::PDF | BidiClass::BN)
    }

    fn is_isolate_init(c: BidiClass) -> bool {
        matches!(c, BidiClass::LRI | BidiClass::RLI | BidiClass::FSI)
    }

    fn is_l1_resettable(c: BidiClass) -> bool {
        matches!(c, BidiClass::WS | BidiClass::FSI | BidiClass::LRI | BidiClass::RLI | BidiClass::PDI)
            || is_removed_by_x9(c)
    }

    fn is_ni(c: BidiClass) -> bool {
        matches!(
            c,
            BidiClass::B
                | BidiClass::S
                | BidiClass::WS
                | BidiClass::ON
                | BidiClass::FSI
                | BidiClass::LRI
                | BidiClass::RLI
                | BidiClass::PDI
        )
    }

    fn strong_dir(c: BidiClass) -> Option<BidiClass> {
        match c {
            BidiClass::L => Some(BidiClass::L),
            BidiClass::R | BidiClass::EN | BidiClass::AN => Some(BidiClass::R),
            _ => None,
        }
    }

    /// P2–P3: first strong character outside isolate pairs determines level 0 (L) or 1 (R/AL).
    fn first_strong_level(slice: &[BidiClass]) -> u8 {
        let mut depth = 0u32;
        for &c in slice {
            if is_isolate_init(c) {
                depth += 1;
            } else if c == BidiClass::PDI {
                if depth > 0 {
                    depth -= 1;
                } else {
                    break;
                }
            } else if depth == 0 {
                match c {
                    BidiClass::L => return 0,
                    BidiClass::R | BidiClass::AL => return 1,
                    _ => {}
                }
            }
        }
        0
    }

    fn resolve_paragraph(
        text: &[char],
        orig_classes: &[BidiClass],
        classes: &mut [BidiClass],
        levels: &mut [u8],
        range: Range<usize>,
        para_level: u8,
    ) {
        // X1–X8: explicit levels and directions using a fixed stack (MAX_DEPTH = 125).
        // Each entry packs: bits 0..8 = level, bits 8..10 = override (0=None, 1=L, 2=R), bit 10 = isolate.
        let mut stack = [0u16; 128];
        stack[0] = u16::from(para_level);
        let mut sp = 1usize;
        let mut overflow_isolate = 0u32;
        let mut overflow_embed = 0u32;
        let mut valid_isolate = 0u32;
        let mut has_isolates = false;
        let mut last_non_removed_level = para_level;
        let decode_ovr = |entry: u16| match (entry >> 8) & 3 {
            1 => Some(BidiClass::L),
            2 => Some(BidiClass::R),
            _ => None,
        };

        for i in range.clone() {
            let c = orig_classes[i];
            let top = stack[sp - 1];
            let top_level = (top & 0xff) as u8;
            let top_ovr = decode_ovr(top);
            let top_iso = (top & (1 << 10)) != 0;
            match c {
                BidiClass::RLE | BidiClass::LRE | BidiClass::RLO | BidiClass::LRO => {
                    let is_rtl = matches!(c, BidiClass::RLE | BidiClass::RLO);
                    let next = if is_rtl { (top_level + 1) | 1 } else { (top_level + 2) & !1 };
                    let ovr_bits: u16 = match c {
                        BidiClass::LRO => 1 << 8,
                        BidiClass::RLO => 2 << 8,
                        _ => 0,
                    };
                    if next <= MAX_DEPTH && overflow_isolate == 0 && overflow_embed == 0 {
                        stack[sp] = u16::from(next) | ovr_bits;
                        sp += 1;
                    } else if overflow_isolate == 0 {
                        overflow_embed += 1;
                    }
                    levels[i] = last_non_removed_level;
                }
                BidiClass::RLI | BidiClass::LRI | BidiClass::FSI => {
                    has_isolates = true;
                    levels[i] = top_level;
                    last_non_removed_level = top_level;
                    if let Some(o) = top_ovr {
                        classes[i] = o;
                    }
                    let is_rtl = match c {
                        BidiClass::RLI => true,
                        BidiClass::LRI => false,
                        _ => first_strong_level(&orig_classes[i + 1..range.end]) == 1,
                    };
                    let next = if is_rtl { (top_level + 1) | 1 } else { (top_level + 2) & !1 };
                    if next <= MAX_DEPTH && overflow_isolate == 0 && overflow_embed == 0 {
                        valid_isolate += 1;
                        stack[sp] = u16::from(next) | (1 << 10);
                        sp += 1;
                    } else {
                        overflow_isolate += 1;
                    }
                }
                BidiClass::PDI => {
                    has_isolates = true;
                    if overflow_isolate > 0 {
                        overflow_isolate -= 1;
                    } else if valid_isolate > 0 {
                        overflow_embed = 0;
                        while sp > 1 {
                            sp -= 1;
                            if (stack[sp] & (1 << 10)) != 0 {
                                break;
                            }
                        }
                        valid_isolate -= 1;
                    }
                    let cur = stack[sp - 1];
                    let new_lvl = (cur & 0xff) as u8;
                    levels[i] = new_lvl;
                    last_non_removed_level = new_lvl;
                    if let Some(o) = decode_ovr(cur) {
                        classes[i] = o;
                    }
                }
                BidiClass::PDF => {
                    levels[i] = last_non_removed_level;
                    if overflow_isolate == 0 {
                        if overflow_embed > 0 {
                            overflow_embed -= 1;
                        } else if !top_iso && sp >= 2 {
                            sp -= 1;
                        }
                    }
                }
                BidiClass::B => {
                    levels[i] = para_level;
                    last_non_removed_level = para_level;
                }
                BidiClass::BN => {
                    levels[i] = last_non_removed_level;
                }
                _ => {
                    levels[i] = top_level;
                    last_non_removed_level = top_level;
                    if let Some(o) = top_ovr {
                        classes[i] = o;
                    }
                }
            }
        }

        // X10: collect non-X9 indices into a flat buffer and split into level runs (start, end).
        let mut non_x9: Vec<usize> = Vec::with_capacity(range.len());
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in range.clone() {
            if is_removed_by_x9(orig_classes[i]) {
                continue;
            }
            let pos = non_x9.len();
            non_x9.push(i);
            if let Some(last) = runs.last_mut()
                && levels[non_x9[last.0]] == levels[i]
            {
                last.1 = pos + 1;
            } else {
                runs.push((pos, pos + 1));
            }
        }

        let n = runs.len();
        let mut next_run: Vec<usize> = Vec::new();
        let mut has_prev: Vec<u8> = Vec::new();
        if has_isolates {
            next_run.resize(n, usize::MAX);
            has_prev.resize(n, 0);
            for r in 0..n {
                let (rs, re) = runs[r];
                let lvl = levels[non_x9[rs]];
                if is_isolate_init(orig_classes[non_x9[re - 1]]) {
                    let mut depth = 0u32;
                    for (candidate, &(cs, ce)) in runs.iter().enumerate().skip(r + 1) {
                        if levels[non_x9[cs]] != lvl {
                            continue;
                        }
                        if orig_classes[non_x9[cs]] == BidiClass::PDI {
                            if depth == 0 {
                                next_run[r] = candidate;
                                has_prev[candidate] = 1;
                                break;
                            }
                            depth -= 1;
                        }
                        if is_isolate_init(orig_classes[non_x9[ce - 1]]) {
                            depth += 1;
                        }
                    }
                }
            }
        }

        let mut seq: Vec<usize> = Vec::new();
        for r in 0..n {
            if has_isolates && has_prev[r] != 0 {
                continue;
            }
            let seq_level = levels[non_x9[runs[r].0]];
            let seq_slice: &[usize] = if has_isolates && next_run[r] != usize::MAX {
                seq.clear();
                let mut cur = r;
                while cur != usize::MAX {
                    let (cs, ce) = runs[cur];
                    seq.extend_from_slice(&non_x9[cs..ce]);
                    cur = next_run[cur];
                }
                &seq
            } else {
                let (rs, re) = runs[r];
                &non_x9[rs..re]
            };

            let first_i = seq_slice[0];
            let last_i = seq_slice[seq_slice.len() - 1];
            let prev_lvl = (range.start..first_i)
                .rev()
                .find(|&j| !is_removed_by_x9(orig_classes[j]))
                .map_or(para_level, |j| levels[j]);
            let next_lvl = if is_isolate_init(orig_classes[last_i]) {
                para_level
            } else {
                ((last_i + 1)..range.end)
                    .find(|&j| !is_removed_by_x9(orig_classes[j]))
                    .map_or(para_level, |j| levels[j])
            };
            let sos = if prev_lvl.max(seq_level) & 1 == 1 { BidiClass::R } else { BidiClass::L };
            let eos = if next_lvl.max(seq_level) & 1 == 1 { BidiClass::R } else { BidiClass::L };

            resolve_weak(seq_slice, sos, classes);
            resolve_neutral(text, orig_classes, seq_slice, seq_level, sos, eos, classes);

            // I1–I2: implicit levels.
            for &idx in seq_slice {
                let c = classes[idx];
                if seq_level & 1 == 0 {
                    match c {
                        BidiClass::R => levels[idx] = seq_level + 1,
                        BidiClass::AN | BidiClass::EN => levels[idx] = seq_level + 2,
                        _ => {}
                    }
                } else if matches!(c, BidiClass::L | BidiClass::EN | BidiClass::AN) {
                    levels[idx] = seq_level + 1;
                }
            }
        }
    }

    fn resolve_weak(seq: &[usize], sos: BidiClass, classes: &mut [BidiClass]) {
        // W1: NSM takes previous class (or ON after isolate init/PDI).
        let mut prev = sos;
        for &idx in seq {
            let c = classes[idx];
            if c == BidiClass::NSM {
                classes[idx] = if is_isolate_init(prev) || prev == BidiClass::PDI { BidiClass::ON } else { prev };
            }
            prev = classes[idx];
        }
        // W2 & W3: EN -> AN after AL; AL -> R.
        let mut last_strong = sos;
        for &idx in seq {
            match classes[idx] {
                BidiClass::L | BidiClass::R | BidiClass::AL => {
                    last_strong = classes[idx];
                    if classes[idx] == BidiClass::AL {
                        classes[idx] = BidiClass::R;
                    }
                }
                BidiClass::EN if last_strong == BidiClass::AL => classes[idx] = BidiClass::AN,
                _ => {}
            }
        }
        // W4: single ES between EN, or single CS between two EN or two AN.
        for pos in 1..seq.len().saturating_sub(1) {
            let p = classes[seq[pos - 1]];
            let c = classes[seq[pos]];
            let n = classes[seq[pos + 1]];
            if (c == BidiClass::ES && p == BidiClass::EN && n == BidiClass::EN)
                || (c == BidiClass::CS && p == n && matches!(p, BidiClass::EN | BidiClass::AN))
            {
                classes[seq[pos]] = p;
            }
        }
        // W5: contiguous ET adjacent to EN -> EN.
        let mut pos = 0;
        while pos < seq.len() {
            if classes[seq[pos]] == BidiClass::ET {
                let start = pos;
                while pos < seq.len() && classes[seq[pos]] == BidiClass::ET {
                    pos += 1;
                }
                let before_en = start > 0 && classes[seq[start - 1]] == BidiClass::EN;
                let after_en = pos < seq.len() && classes[seq[pos]] == BidiClass::EN;
                if before_en || after_en {
                    for &idx in &seq[start..pos] {
                        classes[idx] = BidiClass::EN;
                    }
                }
            } else {
                pos += 1;
            }
        }
        // W6 & W7: remaining ES/ET/CS -> ON; EN -> L after strong L.
        let mut last_strong = sos;
        for &idx in seq {
            match classes[idx] {
                BidiClass::ES | BidiClass::ET | BidiClass::CS => classes[idx] = BidiClass::ON,
                BidiClass::L | BidiClass::R => last_strong = classes[idx],
                BidiClass::EN if last_strong == BidiClass::L => classes[idx] = BidiClass::L,
                _ => {}
            }
        }
    }

    fn resolve_neutral(
        text: &[char],
        orig_classes: &[BidiClass],
        seq: &[usize],
        seq_level: u8,
        sos: BidiClass,
        eos: BidiClass,
        classes: &mut [BidiClass],
    ) {
        let embed_dir = if seq_level & 1 == 1 { BidiClass::R } else { BidiClass::L };

        // N0: paired brackets (BD16, fixed stack capped at 63).
        let mut stack_pos = [0usize; 63];
        let mut stack_open = ['\0'; 63];
        let mut sp = 0usize;
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (pos, &idx) in seq.iter().enumerate() {
            if classes[idx] != BidiClass::ON {
                continue;
            }
            if let Some(m) = HardcodedBidiData.bidi_matched_opening_bracket(text[idx]) {
                if m.is_open {
                    if sp == 63 {
                        break;
                    }
                    stack_pos[sp] = pos;
                    stack_open[sp] = m.opening;
                    sp += 1;
                } else if let Some(k) = stack_open[..sp].iter().rposition(|&open| open == m.opening) {
                    pairs.push((stack_pos[k], pos));
                    sp = k;
                }
            }
        }
        for i in 1..pairs.len() {
            let key = pairs[i];
            let mut j = i;
            while j > 0 && pairs[j - 1].0 > key.0 {
                pairs[j] = pairs[j - 1];
                j -= 1;
            }
            pairs[j] = key;
        }
        for (open_pos, close_pos) in pairs {
            let mut found_embed = false;
            let mut found_opp = false;
            for &idx in &seq[(open_pos + 1)..close_pos] {
                if let Some(d) = strong_dir(classes[idx]) {
                    if d == embed_dir {
                        found_embed = true;
                        break;
                    }
                    found_opp = true;
                }
            }
            let dir = if found_embed {
                Some(embed_dir)
            } else if found_opp {
                let prev = seq[..open_pos].iter().rev().find_map(|&idx| strong_dir(classes[idx])).unwrap_or(sos);
                Some(prev)
            } else {
                None
            };
            if let Some(d) = dir {
                for pos in [open_pos, close_pos] {
                    classes[seq[pos]] = d;
                    for &next_idx in &seq[(pos + 1)..] {
                        if orig_classes[next_idx] == BidiClass::NSM {
                            classes[next_idx] = d;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        // N1–N2: resolve runs of neutrals and isolates.
        let mut pos = 0;
        while pos < seq.len() {
            if is_ni(classes[seq[pos]]) {
                let start = pos;
                while pos < seq.len() && is_ni(classes[seq[pos]]) {
                    pos += 1;
                }
                let before = if start > 0 { strong_dir(classes[seq[start - 1]]).unwrap_or(sos) } else { sos };
                let after = if pos < seq.len() { strong_dir(classes[seq[pos]]).unwrap_or(eos) } else { eos };
                let resolved = if before == after { before } else { embed_dir };
                for &idx in &seq[start..pos] {
                    classes[idx] = resolved;
                }
            } else {
                pos += 1;
            }
        }
    }
}

#[cfg(target_family = "wasm")]
struct Analysis {
    inner: compact_bidi::CompactAnalysis,
}

#[cfg(target_family = "wasm")]
impl Analysis {
    fn new(text: &[char], _utf8: &mut String) -> Self {
        Self { inner: compact_bidi::CompactAnalysis::new(text) }
    }

    fn paragraphs(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.inner.paragraphs()
    }

    fn lines(&self, line_breaks: VecSet<usize>) -> Vec<Range<usize>> {
        self.inner.lines(line_breaks)
    }

    fn line_runs(&self, line: Range<usize>) -> Vec<(bool, Range<usize>)> {
        self.inner.line_runs(line)
    }
}

/// Splits `text`, in logical order, into lines at `line_breaks`, and writes
/// each line in visual order.
pub(crate) fn reorder_lines(text: &[char], line_breaks: VecSet<usize>) -> Vec<Vec<char>> {
    if is_pure_ltr(text) {
        let ranges = lines(text.len(), line_breaks, text);
        let mut out = Vec::with_capacity(ranges.len());
        for line in ranges {
            let mut buf = Vec::with_capacity(line.len());
            write_run(&text[line], false, &mut buf);
            out.push(buf);
        }
        return out;
    }
    let mut utf8 = String::new();
    let analysis = Analysis::new(text, &mut utf8);
    let ranges = analysis.lines(line_breaks);
    let mut out = Vec::with_capacity(ranges.len());
    for line in ranges {
        let mut buf = Vec::with_capacity(line.len());
        for (rtl, run) in analysis.line_runs(line) {
            write_run(&text[run], rtl, &mut buf);
        }
        out.push(buf);
    }
    out
}

/// Like [`reorder_lines`], with each character's style, except that LTR runs
/// keep their BiDi controls, and an RTL run's first character takes the
/// style of the chunk after it unless either style is a block.
pub(crate) fn reorder_styled_lines(input: &StyledText, line_breaks: VecSet<usize>) -> Vec<StyledText> {
    reorder_styled_lines_with_blocks(input, line_breaks, &input.text, &[])
}

/// Like [`reorder_styled_lines`], but the bidi analysis reads `bidi_text`,
/// which is as long as the input's text, and a right-to-left run keeps the
/// order of the text in the styles that `block_styles` marks, which a shaper
/// already laid out in visual order.
pub(crate) fn reorder_styled_lines_with_blocks(
    input: &StyledText,
    line_breaks: VecSet<usize>,
    bidi_text: &[char],
    block_styles: &[bool],
) -> Vec<StyledText> {
    debug_assert_eq!(bidi_text.len(), input.text.len());
    let input_text = &input.text;
    let style_indices = &input.styles;
    let is_block = |style: SectionIndex| block_styles.get(style as usize).copied().unwrap_or(false);

    if is_pure_ltr(bidi_text) {
        let ranges = lines(bidi_text.len(), line_breaks, bidi_text);
        let mut out = Vec::with_capacity(ranges.len());
        for line in ranges {
            out.push(StyledText { text: input_text[line.clone()].to_vec(), styles: style_indices[line].to_vec() });
        }
        return out;
    }
    let mut utf8 = String::new();
    let analysis = Analysis::new(bidi_text, &mut utf8);
    let mut out = Vec::new();
    for line_range in analysis.lines(line_breaks) {
        let mut line = StyledText { text: Vec::new(), styles: Vec::with_capacity(line_range.len()) };

        for (is_reversed, run) in analysis.line_runs(line_range) {
            let logical_start = run.start;
            let logical_end = run.end;
            if is_reversed {
                // Within this reversed section, iterate logically
                // backwards. Each time we see a change in style, render
                // a reversed chunk of everything since the last change.
                //
                let mut style_run_start = logical_end;
                let mut current_style_index = style_indices[style_run_start - 1];
                let mut add_chunk = |start: usize, end: usize, style: SectionIndex| {
                    // A block's text is already in visual order.
                    let before = line.text.len();
                    if is_block(style) {
                        line.text.extend_from_slice(&input_text[start..end]);
                    } else {
                        write_run(&input_text[start..end], true, &mut line.text);
                    }
                    line.styles.resize(line.styles.len() + (line.text.len() - before), style);
                };
                let mut i = logical_end - 1;
                while i >= logical_start {
                    if current_style_index != style_indices[i] || i == logical_start {
                        // The run's first character joins the chunk
                        // after it even when its style differs, except
                        // next to a block, which
                        // holds only its own text.
                        let split_first = i == logical_start
                            && current_style_index != style_indices[i]
                            && (is_block(current_style_index) || is_block(style_indices[i]));
                        let style_run_end = if i == logical_start && !split_first { i } else { i + 1 };
                        add_chunk(style_run_end, style_run_start, current_style_index);
                        current_style_index = style_indices[i];
                        style_run_start = style_run_end;
                        if split_first {
                            add_chunk(i, i + 1, current_style_index);
                            style_run_start = i;
                        }
                    }
                    if i == 0 {
                        break;
                    }
                    i -= 1;
                }
            } else {
                line.text.extend_from_slice(&input_text[logical_start..logical_end]);
                line.styles.extend_from_slice(&style_indices[logical_start..logical_end]);
            }
        }

        out.push(line);
    }
    out
}

/// Splits text in logical order into runs of one direction each, and
/// returns the runs in visual order: each paragraph's runs in visual order,
/// the paragraphs in logical order. Each run keeps its logical order, so a
/// shaper such as HarfBuzz can lay it out in its direction. Text with no runs
/// is one LTR run.
#[must_use]
pub fn visual_runs(text: &[char]) -> Vec<BiDiRun> {
    let mut runs = Vec::new();
    if text.is_empty() {
        return runs;
    }
    if is_pure_ltr(text) {
        let mut start = 0;
        for_each_paragraph_end(text, &mut |end| {
            if start < end {
                runs.push(BiDiRun { text: text[start..end].to_vec(), rtl: false });
            }
            start = end;
        });
        return runs;
    }

    let mut utf8 = String::new();
    let analysis = Analysis::new(text, &mut utf8);
    for paragraph in analysis.paragraphs() {
        for (rtl, run) in analysis.line_runs(paragraph) {
            if run.is_empty() {
                continue;
            }
            runs.push(BiDiRun { text: text[run].to_vec(), rtl });
        }
    }

    if runs.is_empty() {
        runs.push(BiDiRun { text: text.to_vec(), rtl: false });
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::arabic::shape_arabic;

    fn u(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn set(v: &[usize]) -> VecSet<usize> {
        v.iter().copied().collect()
    }

    fn styled(text: Vec<char>, styles: Vec<SectionIndex>) -> StyledText {
        StyledText { text, styles }
    }

    const LIBRARY: &str = "مكتبة الإسكندرية\u{200E}\u{200E} Maktabat al-Iskandarīyah";

    #[test]
    fn lines_come_out_in_visual_order() {
        // (text, line breaks, lines)
        let cases: [(&str, &[usize], &[&str]); 5] = [
            ("سلام۳۹", &[], &["۳۹ﻡﻼﺳ"]),
            (LIBRARY, &[], &[" Maktabat al-Iskandarīyahﺔﻳﺭﺪﻨﻜﺳﻹﺍ ﺔﺒﺘﻜﻣ"]),
            (LIBRARY, &[18, 30], &[" ﺔﻳﺭﺪﻨﻜﺳﻹﺍ ﺔﺒﺘﻜﻣ", "Maktabat al-", "Iskandarīyah"]),
            // Line breaks count characters, whatever their length in UTF-8.
            ("é😀ab\nש😀", &[2], &["é😀", "ab\n", "😀ש"]),
            // Left-to-right text stays in logical order, without its controls,
            // and CR and LF each end a paragraph.
            ("a\u{200D}b\u{200E}\u{202C}\u{2069}c\r\nd", &[2], &["a", "bc\r", "\n", "d"]),
        ];
        for (text, breaks, lines) in cases {
            let lines: Vec<Vec<char>> = lines.iter().map(|line| u(line)).collect();
            assert_eq!(reorder_lines(&shape_arabic(&u(text)), set(breaks)), lines, "{text:?} at {breaks:?}");
        }
    }

    #[test]
    fn styled_lines_keep_each_character_s_style() {
        // The line breaks split and interleave sections that are contiguous
        // in the input.
        let input = styled(
            shape_arabic(&u(LIBRARY)).into_owned(),
            vec![
                0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 4, 5, 5, 5, 5, 6, 6, 6, 6, 6,
                6, 6, 6, 6, 6, 7, 7, 7,
            ],
        );
        let expected: Vec<StyledText> = vec![
            styled(u("ﺔﺒﺘﻜﻣ"), vec![0, 0, 0, 0, 0]),
            styled(u(" \u{200E}\u{200E}ﺔﻳﺭﺪﻨﻜﺳﻹﺍ "), vec![2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1]),
            styled(u("Maktabat al-"), vec![2, 3, 3, 3, 3, 3, 4, 5, 5, 5, 5, 6]),
            styled(u("Iskandarīyah"), vec![6, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7]),
        ];
        assert_eq!(reorder_styled_lines(&input, set(&[5, 18, 30])), expected);

        // Left-to-right lines keep their controls.
        let input = styled(u("a\u{200D}b\u{202C}c\nd"), vec![0, 0, 1, 1, 1, 1, 2]);
        let expected =
            [styled(u("a\u{200D}"), vec![0, 0]), styled(u("b\u{202C}c\n"), vec![1, 1, 1, 1]), styled(u("d"), vec![2])];
        assert_eq!(reorder_styled_lines(&input, set(&[2])), expected);
    }

    #[test]
    fn visual_runs_come_left_to_right_each_in_logical_order() {
        // (text, runs as (text, right to left))
        let cases = [
            ("Erbil هەولێر", vec![("Erbil ", false), ("هەولێر", true)]),
            ("هەولێر Erbil", vec![("Erbil", false), ("هەولێر ", true)]),
            ("a😀 שלום x", vec![("a😀 ", false), ("שלום", true), (" x", false)]),
            ("a\u{200E}\u{2069}b\r\nc", vec![("a\u{200E}\u{2069}b\r", false), ("\n", false), ("c", false)]),
        ];
        for (text, expected) in cases {
            let runs: Vec<(Vec<char>, bool)> =
                visual_runs(&u(text)).into_iter().map(|run| (run.text, run.rtl)).collect();
            let expected: Vec<(Vec<char>, bool)> = expected.into_iter().map(|(text, rtl)| (u(text), rtl)).collect();
            assert_eq!(runs, expected, "{text:?}");
        }
    }

    #[test]
    fn blocks_keep_their_order_in_right_to_left_runs() {
        // "XY" stands for glyphs that a shaper already laid out right to
        // left. Bidi sees them as Hebrew letters, and moves them without
        // reversing them.
        let input = styled(u("XY Erbil"), vec![0, 0, 1, 1, 1, 1, 1, 1]);
        let lines = reorder_styled_lines_with_blocks(&input, set(&[]), &u("אא Erbil"), &[true, false]);
        assert_eq!(lines, [styled(u("Erbil XY"), vec![1, 1, 1, 1, 1, 1, 0, 0])]);
    }

    #[test]
    fn block_at_the_start_of_a_run_takes_only_its_own_text() {
        // The run "-XY" reads right to left, and its first character, "-",
        // is not part of the block.
        let input = styled(u("-XY"), vec![0, 1, 1]);
        let lines = reorder_styled_lines_with_blocks(&input, set(&[]), &u("-אא"), &[false, true]);
        assert_eq!(lines, [styled(u("XY-"), vec![1, 1, 0])]);
    }

    #[test]
    fn starts_right_to_left_at_the_first_strong_character() {
        assert!(!starts_right_to_left(&u("1 abc שלום")));
        assert!(starts_right_to_left(&u("1 שלום abc")));
        assert!(starts_right_to_left(&u("(سلام)")));
        // A supplementary letter (Adlam).
        assert!(starts_right_to_left(&u("\u{1E900}")));
        assert!(!starts_right_to_left(&u("123 !?")));
    }

    #[test]
    fn runs_are_written_without_controls_and_rtl_runs_reversed_and_mirrored() {
        // (run, right to left, written)
        let cases = [
            ("א<ב(ג", true, "ג)ב>א"),
            ("א\u{1E900}ב", true, "ב\u{1E900}א"),
            ("«≤a»", true, "«a≥»"),
            ("a\u{200D}b\u{202A}c\u{2069}(\u{200F}", false, "abc("),
        ];
        for (run, rtl, expected) in cases {
            let mut out = Vec::new();
            write_run(&u(run), rtl, &mut out);
            assert_eq!(out, u(expected), "{run:?}");
        }
    }

    #[test]
    fn mirroring_table_is_sorted_and_symmetric() {
        assert!(BIDI_MIRRORING_ADJACENT.windows(2).all(|w| w[0] + 1 < w[1]));
        assert!(BIDI_MIRRORING_PAIRS.windows(2).all(|w| w[0].0 < w[1].0));
        for &a in &BIDI_MIRRORING_ADJACENT {
            let (from, to) = (char::from_u32(a.into()).unwrap(), char::from_u32(u32::from(a + 1)).unwrap());
            assert_eq!(mirror(from), to, "U+{a:04X}");
            assert_eq!(mirror(to), from, "U+{:04X}", a + 1);
        }
        for &(a, b) in &BIDI_MIRRORING_PAIRS {
            assert!(a + 1 < b);
            let (from, to) = (char::from_u32(a.into()).unwrap(), char::from_u32(b.into()).unwrap());
            assert_eq!(mirror(from), to, "U+{a:04X}");
            assert_eq!(mirror(to), from, "U+{b:04X}");
        }
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn compact_bidi_matches_unicode_bidi() {
        let cases: &[(&str, &[usize])] = &[
            ("سلام۳۹", &[]),
            (LIBRARY, &[]),
            (LIBRARY, &[18, 30]),
            ("é😀ab\nש😀", &[2]),
            ("Erbil هەولێر", &[]),
            ("هەولێر Erbil", &[]),
            ("a😀 שלום x", &[]),
            ("א 123-456 +78.90 ב", &[]),
            ("123,456 $78% שלום", &[]),
            ("العربية 123.45 + 67,89", &[]),
            ("(سلام) [hello (עברית)]", &[]),
            ("שלום (hello) עולם", &[]),
            ("hello (שלום) world", &[]),
            ("שלום ((123) abc) עולם", &[]),
            ("abc \u{2067}שלום 123\u{2069} def", &[]),
            ("שלום \u{2066}abc (123)\u{2069} עולם", &[]),
            ("שלום \u{2068}abc\u{2069} \u{2068}עולם\u{2069}", &[]),
            ("a \u{202E}abc\u{202C} d", &[]),
            ("שלום \u{202D}אבג\u{202C} עולם", &[]),
            ("שלום \u{202A}abc\u{202C} \u{202B}123\u{202C}", &[]),
            ("שלום\r\nhello\nעולם   ", &[]),
            ("שלום   \t  עולם", &[]),
            ("مَرحَباً (بِكُم) ١٢٣!", &[]),
            ("א\u{05B0}ב\u{05BC}ג (1-2) +3$", &[]),
            ("a\u{200F}b\u{200E}ש\u{200F}1", &[]),
        ];
        for &(raw, breaks) in cases {
            let chars = u(raw);
            let mut utf8 = String::new();
            let reference = Analysis::new(&chars, &mut utf8);
            let compact = compact_bidi::CompactAnalysis::new(&chars);
            let ref_paras: Vec<_> = reference.paragraphs().collect();
            let cmp_paras: Vec<_> = compact.paragraphs().collect();
            assert_eq!(cmp_paras, ref_paras, "paragraphs mismatch for {raw:?}");
            let ref_lines = reference.lines(set(breaks));
            let cmp_lines = compact.lines(set(breaks));
            assert_eq!(cmp_lines, ref_lines, "lines mismatch for {raw:?}");
            for line in ref_lines {
                let ref_runs = reference.line_runs(line.clone());
                let cmp_runs = compact.line_runs(line.clone());
                let render = |runs: &[(bool, Range<usize>)]| -> Vec<char> {
                    let mut out = Vec::new();
                    for (rtl, r) in runs {
                        write_run(&chars[r.clone()], *rtl, &mut out);
                    }
                    out
                };
                assert_eq!(
                    render(&cmp_runs),
                    render(&ref_runs),
                    "rendered line mismatch for {raw:?} line={line:?}\n  cmp={cmp_runs:?}\n  ref={ref_runs:?}"
                );
                assert_eq!(
                    cmp_runs, ref_runs,
                    "runs mismatch for {raw:?} line={line:?}\n  cmp={cmp_runs:?}\n  ref={ref_runs:?}"
                );
            }
        }
    }
}
