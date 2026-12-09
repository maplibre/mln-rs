use super::{BufferId, WindowRing};

/// How many windows the ring has, and how many steps a run takes.
const COUNT: usize = 2;
const STEPS: usize = 3;

/// For a buffer of two bytes in a ring of two windows, over any run of three
/// steps, each in the batch of the step before or the batch after it, that
/// opens the batch's window as the backends do and may write any byte: every
/// copy into the GPU memory lands in the open batch's window, and after each
/// step that window holds the buffer's latest contents, which the batch's
/// draws read.
#[kani::proof]
#[kani::unwind(5)]
fn the_open_window_holds_the_buffers_latest_contents() {
    let count = COUNT;
    let mut ring = WindowRing::new(count);
    let alignment: u64 = if kani::any() { 1 } else { 4 };
    let mut windows = ring.new_buffer(2, alignment);
    let stride = windows.stride() as usize;
    // The GPU's copy of each window, zeroed as the backends make it.
    let mut gpu = [0u8; COUNT * 4];
    let id = BufferId::default();
    let mut serial = 1u64;
    let mut step = 0;
    while step < STEPS {
        if step > 0 && kani::any() {
            serial += 1;
        }
        // The backends' `open_window`.
        let window = match ring.opened(serial) {
            Some(window) => window,
            None => ring.activate(serial, |_, sync| {
                sync.sync(&mut windows, |at, bytes| {
                    let window = serial as usize % count;
                    assert!(window * stride <= at && at + bytes.len() <= window * stride + stride);
                    gpu[at..at + bytes.len()].copy_from_slice(bytes);
                });
            }),
        };
        assert!(window == serial as usize % count);
        if kani::any() {
            let (offset, byte): (usize, u8) = kani::any();
            kani::assume(offset < 2);
            ring.write(id, &mut windows, window, offset, &[byte], |at, bytes| {
                assert!(window * stride <= at && at + bytes.len() <= window * stride + stride);
                gpu[at..at + bytes.len()].copy_from_slice(bytes);
            });
        }
        assert!(gpu[window * stride..window * stride + 2] == windows.contents[..]);
        step += 1;
    }
}
