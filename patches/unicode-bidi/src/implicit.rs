// Copyright 2015 The Servo Project Developers. See the
// COPYRIGHT file at the top-level directory of this distribution.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// http://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or http://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! 3.3.4 - 3.3.6. Resolve implicit levels and types.

use alloc::vec::Vec;
use core::cmp::max;
#[cfg(feature = "smallvec")]
use smallvec::SmallVec;

use super::char_data::BidiClass::{self, *};
use super::level::Level;
use super::prepare::{not_removed_by_x9, IsolatingRunSequence, SeqIter};
use super::{BidiDataSource, TextSource};

/// 3.3.4 Resolving Weak Types
///
/// <http://www.unicode.org/reports/tr9/#Resolving_Weak_Types>
#[cfg_attr(feature = "flame_it", flamer::flame)]
pub fn resolve_weak<'a, T: TextSource<'a> + ?Sized>(
    text: &'a T,
    sequence: &IsolatingRunSequence,
    processing_classes: &mut [BidiClass],
) {
    // Note: The spec treats these steps as individual passes that are applied one after the other
    // on the entire IsolatingRunSequence at once. We instead collapse it into a single iteration,
    // which is straightforward for rules that are based on the state of the current character, but not
    // for rules that care about surrounding characters. To deal with them, we retain additional state
    // about previous character classes that may have since been changed by later rules.

    // The previous class for the purposes of rule W4/W6, not tracking changes made after or during W4.
    let mut prev_class_before_w4 = sequence.sos;
    // The previous class for the purposes of rule W5.
    let mut prev_class_before_w5 = sequence.sos;
    // The previous class for the purposes of rule W1, not tracking changes from any other rules.
    let mut prev_class_before_w1 = sequence.sos;
    let mut last_strong_is_al = false;
    #[cfg(feature = "smallvec")]
    let mut et_run_indices = SmallVec::<[usize; 8]>::new(); // for W5
    #[cfg(not(feature = "smallvec"))]
    let mut et_run_indices = Vec::new(); // for W5
    #[cfg(feature = "smallvec")]
    let mut bn_run_indices = SmallVec::<[usize; 8]>::new(); // for W5 +  <https://www.unicode.org/reports/tr9/#Retaining_Explicit_Formatting_Characters>
    #[cfg(not(feature = "smallvec"))]
    let mut bn_run_indices = Vec::new(); // for W5 +  <https://www.unicode.org/reports/tr9/#Retaining_Explicit_Formatting_Characters>

    for (run_index, level_run) in sequence.runs.iter().enumerate() {
        for i in level_run.clone() {
            let mut cls = processing_classes[i];
            if cls == BN {
                // <https://www.unicode.org/reports/tr9/#Retaining_Explicit_Formatting_Characters>
                // Keeps track of bn runs for W5 in case we see an ET.
                bn_run_indices.push(i);
                // BNs aren't real, skip over them.
                continue;
            }

            // <http://www.unicode.org/reports/tr9/#W1>
            if cls == NSM {
                cls = match prev_class_before_w1 {
                    RLI | LRI | FSI | PDI => ON,
                    _ => prev_class_before_w1,
                };
            }
            let w2_processing_class = cls;
            prev_class_before_w1 = cls;

            // <http://www.unicode.org/reports/tr9/#W2>
            // <http://www.unicode.org/reports/tr9/#W3>
            if cls == EN && last_strong_is_al {
                cls = AN;
            } else if cls == AL {
                cls = R;
            }

            // update last_strong_is_al.
            match w2_processing_class {
                L | R => last_strong_is_al = false,
                AL => last_strong_is_al = true,
                _ => {}
            }

            let class_before_w456 = cls;

            // <http://www.unicode.org/reports/tr9/#W4>
            // <http://www.unicode.org/reports/tr9/#W5>
            // <http://www.unicode.org/reports/tr9/#W6> (separators only)
            match cls {
                EN => set_classes(processing_classes, &mut et_run_indices, EN),
                ES | CS => {
                    if let Some((_, char_len)) = text.char_at(i) {
                        let mut next_class = sequence
                            .iter_forwards_from(i + char_len, run_index)
                            .map(|j| processing_classes[j])
                            .find(not_removed_by_x9)
                            .unwrap_or(sequence.eos);
                        if next_class == EN && last_strong_is_al {
                            next_class = AN;
                        }
                        cls = match (prev_class_before_w4, cls, next_class) {
                            (EN, ES | CS, EN) => EN,
                            (AN, CS, AN) => AN,
                            _ => ON,
                        };
                        if cls == ON {
                            fill_bn(sequence.iter_backwards_from(i, run_index), processing_classes, ON);
                            fill_bn(sequence.iter_forwards_from(i + char_len, run_index), processing_classes, ON);
                        }
                    } else {
                        cls = processing_classes[i - 1];
                    }
                }
                ET => {
                    if prev_class_before_w5 == EN {
                        cls = EN;
                    } else {
                        et_run_indices.extend_from_slice(&bn_run_indices);
                        et_run_indices.push(i);
                    }
                }
                _ => {}
            }

            processing_classes[i] = cls;
            bn_run_indices.clear();
            prev_class_before_w5 = cls;

            if cls != ET {
                set_classes(processing_classes, &mut et_run_indices, ON);
            }

            prev_class_before_w4 = class_before_w456;
        }
    }
    set_classes(processing_classes, &mut et_run_indices, ON);

    // W7. If the previous strong char was L, change EN to L.
    let mut last_strong_is_l = sequence.sos == L;
    for run in &sequence.runs {
        for i in run.clone() {
            match processing_classes[i] {
                EN if last_strong_is_l => processing_classes[i] = L,
                L => last_strong_is_l = true,
                R | AL => last_strong_is_l = false,
                _ => {}
            }
        }
    }
}

#[inline(never)]
fn set_classes(processing_classes: &mut [BidiClass], indices: &mut Vec<usize>, class: BidiClass) {
    for &j in indices.iter() {
        processing_classes[j] = class;
    }
    indices.clear();
}

#[inline(never)]
fn fill_bn(iter: SeqIter<'_>, processing_classes: &mut [BidiClass], class: BidiClass) {
    for idx in iter {
        let c = &mut processing_classes[idx];
        if *c != BN {
            break;
        }
        *c = class;
    }
}

#[cfg(feature = "smallvec")]
type BracketPairVec = SmallVec<[BracketPair; 8]>;
#[cfg(not(feature = "smallvec"))]
type BracketPairVec = Vec<BracketPair>;

/// 3.3.5 Resolving Neutral Types
///
/// <http://www.unicode.org/reports/tr9/#Resolving_Neutral_Types>
#[cfg_attr(feature = "flame_it", flamer::flame)]
pub fn resolve_neutral<'a, D: BidiDataSource, T: TextSource<'a> + ?Sized>(
    text: &'a T,
    data_source: &D,
    sequence: &IsolatingRunSequence,
    levels: &[Level],
    original_classes: &[BidiClass],
    processing_classes: &mut [BidiClass],
) {
    // e = embedding direction
    let e: BidiClass = levels[sequence.runs[0].start].bidi_class();
    let not_e = if e == BidiClass::L {
        BidiClass::R
    } else {
        BidiClass::L
    };
    // N0. Process bracket pairs.

    // > Identify the bracket pairs in the current isolating run sequence according to BD16.
    // We use processing_classes, not original_classes, due to BD14/BD15
    let mut bracket_pairs = BracketPairVec::new();
    identify_bracket_pairs(
        text,
        data_source,
        sequence,
        processing_classes,
        &mut bracket_pairs,
    );

    // > For each bracket-pair element in the list of pairs of text positions
    //
    // Note: Rust ranges are interpreted as [start..end), be careful using `pair` directly
    // for indexing as it will include the opening bracket pair but not the closing one.
    for pair in bracket_pairs {
        #[cfg(feature = "std")]
        debug_assert!(
            pair.start < processing_classes.len(),
            "identify_bracket_pairs returned a range that is out of bounds!"
        );
        #[cfg(feature = "std")]
        debug_assert!(
            pair.end < processing_classes.len(),
            "identify_bracket_pairs returned a range that is out of bounds!"
        );
        let mut found_e = false;
        let mut found_not_e = false;
        let mut class_to_set = None;

        let start_char_len = text.char_at(pair.start).map_or(1, |(_, l)| l);
        for enclosed_i in sequence.iter_forwards_from(pair.start + start_char_len, pair.start_run) {
            if enclosed_i >= pair.end {
                break;
            }
            let class = processing_classes[enclosed_i];
            if class == e {
                found_e = true;
                break;
            } else if class == not_e {
                found_not_e = true;
            } else if matches!(class, BidiClass::EN | BidiClass::AN) {
                if e == BidiClass::L {
                    found_not_e = true;
                } else {
                    found_e = true;
                    break;
                }
            }
        }
        if found_e {
            class_to_set = Some(e);
        } else if found_not_e {
            let mut previous_strong = sequence
                .iter_backwards_from(pair.start, pair.start_run)
                .map(|i| processing_classes[i])
                .find(|class| {
                    matches!(
                        class,
                        BidiClass::L | BidiClass::R | BidiClass::EN | BidiClass::AN
                    )
                })
                .unwrap_or(sequence.sos);

            if matches!(previous_strong, BidiClass::EN | BidiClass::AN) {
                previous_strong = BidiClass::R;
            }
            class_to_set = Some(previous_strong);
        }

        if let Some(class_to_set) = class_to_set {
            fill_bn(sequence.iter_backwards_from(pair.start, pair.start_run), processing_classes, class_to_set);
            for (pos, len, run) in [
                (pair.start, start_char_len, pair.start_run),
                (pair.end, text.char_at(pair.end).map_or(1, |(_, l)| l), pair.end_run),
            ] {
                processing_classes[pos..pos + len].fill(class_to_set);
                for idx in sequence.iter_forwards_from(pos + len, run) {
                    if original_classes[idx] == BidiClass::NSM || processing_classes[idx] == BN {
                        processing_classes[idx] = class_to_set;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    // N1 and N2.
    let mut prev_class = sequence.sos;
    let mut ni_run = Vec::new();
    let mut indices = sequence.iter_forwards_from(sequence.runs[0].start, 0);
    while let Some(mut i) = indices.next() {
        if is_NI(processing_classes[i]) || processing_classes[i] == BN {
            ni_run.push(i);
            let mut next_class = sequence.eos;
            for j in indices.by_ref() {
                i = j;
                let c = processing_classes[j];
                if is_NI(c) || c == BN {
                    ni_run.push(i);
                } else {
                    next_class = c;
                    break;
                }
            }
            let new_class = match (prev_class, next_class) {
                (L, L) => L,
                (R | AN | EN, R | AN | EN) => R,
                _ => e,
            };
            set_classes(processing_classes, &mut ni_run, new_class);
        }
        prev_class = processing_classes[i];
    }
}

struct BracketPair {
    /// The text-relative index of the opening bracket.
    start: usize,
    /// The text-relative index of the closing bracket.
    end: usize,
    /// The index of the run (in the run sequence) that the opening bracket is in.
    start_run: usize,
    /// The index of the run (in the run sequence) that the closing bracket is in.
    end_run: usize,
}
/// 3.1.3 Identifying Bracket Pairs
///
/// Returns all paired brackets in the source, as indices into the
/// text source.
///
/// <https://www.unicode.org/reports/tr9/#BD16>
fn identify_bracket_pairs<'a, T: TextSource<'a> + ?Sized, D: BidiDataSource>(
    text: &'a T,
    data_source: &D,
    run_sequence: &IsolatingRunSequence,
    original_classes: &[BidiClass],
    bracket_pairs: &mut BracketPairVec,
) {
    #[cfg(feature = "smallvec")]
    let mut stack = SmallVec::<[(char, usize, usize); 8]>::new();
    #[cfg(not(feature = "smallvec"))]
    let mut stack = Vec::new();

    for (run_index, level_run) in run_sequence.runs.iter().enumerate() {
        for (i, ch) in text.subrange(level_run.clone()).char_indices() {
            let actual_index = level_run.start + i;

            // All paren characters are ON.
            // From BidiBrackets.txt:
            // > The Unicode property value stability policy guarantees that characters
            // > which have bpt=o or bpt=c also have bc=ON and Bidi_M=Y
            if original_classes[actual_index] != BidiClass::ON {
                continue;
            }

            if let Some(matched) = data_source.bidi_matched_opening_bracket(ch) {
                if matched.is_open {
                    // > If an opening paired bracket is found ...

                    // > ... and there is no room in the stack,
                    // > stop processing BD16 for the remainder of the isolating run sequence.
                    if stack.len() >= 63 {
                        break;
                    }
                    // > ... push its Bidi_Paired_Bracket property value and its text position onto the stack
                    stack.push((matched.opening, actual_index, run_index))
                } else {
                    // > If a closing paired bracket is found, do the following

                    // > Declare a variable that holds a reference to the current stack element
                    // > and initialize it with the top element of the stack.
                    // AND
                    // > Else, if the current stack element is not at the bottom of the stack
                    for (stack_index, element) in stack.iter().enumerate().rev() {
                        // > Compare the closing paired bracket being inspected or its canonical
                        // > equivalent to the bracket in the current stack element.
                        if element.0 == matched.opening {
                            // > If the values match, meaning the two characters form a bracket pair, then

                            // > Append the text position in the current stack element together with the
                            // > text position of the closing paired bracket to the list.
                            let pair = BracketPair {
                                start: element.1,
                                end: actual_index,
                                start_run: element.2,
                                end_run: run_index,
                            };
                            bracket_pairs.push(pair);

                            // > Pop the stack through the current stack element inclusively.
                            stack.truncate(stack_index);
                            break;
                        }
                    }
                }
            }
        }
    }
    // > Sort the list of pairs of text positions in ascending order based on
    // > the text position of the opening paired bracket.
    // Insertion sort avoids pulling in `core::slice::sort::stable` machinery;
    // bracket counts per isolating run sequence are small (at most a handful).
    for i in 1..bracket_pairs.len() {
        let mut j = i;
        while j > 0 && bracket_pairs[j - 1].start > bracket_pairs[j].start {
            bracket_pairs.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// 3.3.6 Resolving Implicit Levels
///
/// Returns the maximum embedding level in the paragraph.
///
/// <http://www.unicode.org/reports/tr9/#Resolving_Implicit_Levels>
#[cfg_attr(feature = "flame_it", flamer::flame)]
pub fn resolve_levels(processing_classes: &[BidiClass], levels: &mut [Level]) -> Level {
    let mut max_level = Level::ltr();
    debug_assert_eq!(processing_classes.len(), levels.len());
    for (lvl, &cls) in levels.iter_mut().zip(processing_classes) {
        let bump = match (lvl.is_rtl(), cls) {
            (false, AN | EN) => 2,
            (false, R) | (true, L | EN | AN) => 1,
            _ => 0,
        };
        if bump != 0 {
            let _ = lvl.raise(bump);
        }
        max_level = max(max_level, *lvl);
    }

    max_level
}

/// Neutral or Isolate formatting character (B, S, WS, ON, FSI, LRI, RLI, PDI)
///
/// <http://www.unicode.org/reports/tr9/#NI>
#[allow(non_snake_case)]
fn is_NI(class: BidiClass) -> bool {
    matches!(class, B | S | WS | ON | FSI | LRI | RLI | PDI)
}
