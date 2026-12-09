use std::alloc::{Layout, alloc, dealloc};

use super::*;

/// A header struct whose first version ended after `first`, so that a
/// caller of either version may pass it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Options {
    size: u32,
    first: u32,
    second: u64,
}

// SAFETY: `size` is first, and the fields are integers.
unsafe impl Versioned for Options {
    const NAME: &'static str = "options";
    const FIRST_SIZE: usize = 8;
}

const SIZE: usize = size_of::<Options>();

/// The most bytes a caller's struct holds here: a later version's, with a
/// member that this library doesn't know.
const MAX: usize = SIZE + 8;

/// A caller's struct: an allocation of exactly the `size` bytes it declares,
/// at least the four of `size` itself and at most [`MAX`], holding `bytes`
/// after `size`.
struct Caller {
    pointer: *mut u8,
    layout: Layout,
}

impl Caller {
    fn new(size: usize, bytes: &[u8; MAX]) -> Self {
        let layout = Layout::from_size_align(size, align_of::<Options>()).unwrap();
        // SAFETY: `size` is at least 4.
        let pointer = unsafe { alloc(layout) };
        // SAFETY: `size` bytes, the first four for the `u32` size, aligned.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, size);
            pointer.cast::<u32>().write(size as u32);
        }
        Self { pointer, layout }
    }

    /// Byte `i`, below the size.
    fn byte(&self, i: usize) -> u8 {
        // SAFETY: the caller's bound.
        unsafe { self.pointer.add(i).read() }
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        // SAFETY: allocated with this layout.
        unsafe { dealloc(self.pointer, self.layout) };
    }
}

fn any_size() -> usize {
    let size: usize = kani::any();
    kani::assume((4..=MAX).contains(&size));
    size
}

/// A read of a caller's struct of any `size` reads only the bytes it
/// declares, fails when they don't cover the first version, and otherwise
/// gives the struct's bytes up to that size and zeros after.
#[kani::proof]
#[kani::unwind(25)]
fn a_read_takes_the_declared_bytes_and_zeros_the_rest() {
    let size = any_size();
    let caller = Caller::new(size, &kani::any());
    // SAFETY: a struct of the `size` it declares.
    let read = unsafe { read_sized(caller.pointer.cast::<Options>()) };
    let Ok(read) = read else {
        assert!(size < Options::FIRST_SIZE);
        return;
    };
    assert!(size >= Options::FIRST_SIZE);
    // SAFETY: plain integers.
    let read: [u8; SIZE] = unsafe { core::mem::transmute(read) };
    for (i, byte) in read.into_iter().enumerate() {
        assert_eq!(byte, if i < size { caller.byte(i) } else { 0 });
    }
}

/// A write to a caller's struct of any `size` writes only the bytes it
/// declares, leaves its `size` and anything past this library's struct as
/// they were, and fails without a write when `size` doesn't cover the first
/// version.
#[kani::proof]
#[kani::unwind(25)]
fn a_write_stays_within_the_declared_bytes() {
    let size = any_size();
    let bytes: [u8; MAX] = kani::any();
    let caller = Caller::new(size, &bytes);
    let value: [u8; SIZE] = kani::any();
    // SAFETY: plain integers.
    let value_struct: Options = unsafe { core::mem::transmute(value) };
    // SAFETY: a struct of the `size` it declares.
    let written = unsafe { write_sized(caller.pointer.cast::<Options>(), &value_struct) };
    assert_eq!(written.is_ok(), size >= Options::FIRST_SIZE);
    for i in 0..size {
        let expected = if i < 4 {
            (size as u32).to_ne_bytes()[i]
        } else if written.is_ok() && i < SIZE {
            value[i]
        } else {
            bytes[i]
        };
        assert_eq!(caller.byte(i), expected);
    }
}

/// A null struct is an error, for a read and a write.
#[kani::proof]
fn a_null_struct_is_an_error() {
    // SAFETY: null.
    unsafe {
        assert!(read_sized::<Options>(core::ptr::null()).is_err());
        assert!(write_sized::<Options>(core::ptr::null_mut(), &core::mem::zeroed()).is_err());
    }
}
