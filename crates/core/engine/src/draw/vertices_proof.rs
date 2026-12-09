use std::ops::Range;

use super::copy_changed_runs;

/// The bytes a run of the proof takes: few, so that the vertices stay
/// small. The code is the same for every size of run.
const RUN: usize = 2;

/// The most bytes the proof's vertices take: two whole runs and part of a
/// third, so a change can skip a run between two others.
const MAX_LEN: usize = 2 * RUN + 1;

/// Copying the changes of `from` into `to` leaves `to` equal to `from`, and
/// widens the dirty span to hold every byte that differed, from a run's
/// start to a run's end or the last byte, as buffer writes take: from the
/// first run that changed to the last, where there was no span. Without a
/// change, the span stays as it was. For runs of 2 bytes and vertices of up
/// to `MAX_LEN` bytes.
#[kani::proof]
#[kani::unwind(7)]
fn copying_changes_marks_every_changed_byte_dirty() {
    let len: usize = kani::any();
    kani::assume(len <= MAX_LEN);
    let at_a_run_edge = |at: usize| at.is_multiple_of(RUN) || at == len;
    let mut to: [u8; MAX_LEN] = kani::any();
    let from: [u8; MAX_LEN] = kani::any();
    let before = to;
    let existing: Option<Range<usize>> = if kani::any() {
        let (start, end): (usize, usize) = kani::any();
        kani::assume(start < end && end <= len && at_a_run_edge(start) && at_a_run_edge(end));
        Some(start..end)
    } else {
        None
    };
    let mut dirty = existing.clone();

    copy_changed_runs::<RUN>(&mut to[..len], &from[..len], &mut dirty);

    assert!(to[..len] == from[..len]);
    if before[..len] == from[..len] {
        assert!(dirty == existing);
        return;
    }
    let Some(dirty) = dirty else { panic!("a change without a dirty span") };
    assert!(dirty.start < dirty.end && dirty.end <= len);
    assert!(at_a_run_edge(dirty.start) && at_a_run_edge(dirty.end));
    match existing {
        Some(existing) => assert!(dirty.start <= existing.start && existing.end <= dirty.end),
        None => {
            let changed_in = |run: Range<usize>| run.into_iter().any(|i| before[i] != from[i]);
            assert!(changed_in(dirty.start..(dirty.start + RUN).min(len)));
            assert!(changed_in((dirty.end - 1) / RUN * RUN..dirty.end));
        }
    }
    let changed: usize = kani::any();
    kani::assume(changed < len && before[changed] != from[changed]);
    assert!(dirty.contains(&changed));
}
