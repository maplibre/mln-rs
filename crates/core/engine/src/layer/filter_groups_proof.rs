use super::{Selected, SelectedIter};

/// The words of the proof's bitsets.
const WORDS: usize = 3;

/// From any place in a bitset's features, the next candidate is the first
/// feature before `len` that the bitset contains, and the iterator stays at
/// the feature after it. A bitset's candidates start at feature 0, so by
/// induction they are the features before `len` that it contains, in order.
/// For bitsets of three words.
#[kani::proof]
#[kani::unwind(4)]
fn the_next_candidate_is_the_next_feature_a_bitset_contains() {
    let words: [u64; WORDS] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= WORDS * 64);
    let selected = Selected::Bits(words.to_vec());
    let Selected::Bits(bits) = &selected else { unreachable!() };
    // The iterator at `position`: in its word, with the bits before it
    // taken.
    let position: usize = kani::any();
    kani::assume(position < WORDS * 64);
    let at = |position: usize| (position / 64, bits[position / 64] & (u64::MAX << (position % 64)));
    let (word_index, current) = at(position);
    let mut iter = SelectedIter::Bits { words: bits, word_index, current, len };

    let next = iter.next();

    let skipped: usize = kani::any();
    kani::assume(position <= skipped && skipped < next.unwrap_or(len));
    assert!(!selected.contains(skipped));
    let Some(index) = next else { return };
    assert!(position <= index && index < len && selected.contains(index));
    if index + 1 < WORDS * 64 {
        let SelectedIter::Bits { word_index: after, current: left, .. } = iter else { unreachable!() };
        let (word_index, current) = at(index + 1);
        // The iterator stays in the word of the feature after `index`, or in
        // the word before it with none of its bits left.
        assert!(
            (after, left) == (word_index, current)
                || (after + 1 == word_index && left == 0 && current == bits[word_index])
        );
    }
}

/// A bitset's candidates start at its first feature.
#[kani::proof]
fn a_bitsets_candidates_start_at_its_first_feature() {
    let words: [u64; WORDS] = kani::any();
    let len: usize = kani::any();
    let selected = Selected::Bits(words.to_vec());
    let SelectedIter::Bits { word_index, current, .. } = selected.candidates(len) else { unreachable!() };
    assert!(word_index == 0 && current == words[0]);
}
