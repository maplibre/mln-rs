use super::*;

/// Every `u64` reads back from the varint it writes, which is at most ten
/// bytes, and the read takes all of them.
#[kani::proof]
#[kani::unwind(11)]
fn a_varint_reads_back_the_u64_it_was_written_from() {
    let value: u64 = kani::any();
    let mut w = Writer::new();
    write_varint(&mut w, value);
    let Ok(bytes) = w.finish() else { unreachable!() };
    assert!(!bytes.is_empty() && bytes.len() <= 10);
    let mut r = Reader::new(&bytes);
    assert_eq!(r.varint(), Some(value));
    assert!(r.rest().is_empty());
}

/// Reading a varint from any bytes returns a value or an error, without a
/// panic, and takes between one and ten bytes when it returns a value.
#[kani::proof]
#[kani::unwind(11)]
fn a_varint_read_of_any_bytes_is_a_value_or_an_error() {
    let bytes: [u8; 12] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let mut r = Reader::new(&bytes[..len]);
    match r.varint() {
        Some(_) => {
            let taken = len - r.rest().len();
            assert!((1..=10).contains(&taken));
        }
        None => {
            let _ = r.error();
        }
    }
}

/// Every `i64` reads back from its zigzag varint.
#[kani::proof]
#[kani::unwind(11)]
fn a_signed_integer_reads_back_from_its_zigzag_varint() {
    let value: i64 = kani::any();
    let mut w = Writer::new();
    value.write(&mut w);
    let Ok(bytes) = w.finish() else { unreachable!() };
    let mut r = Reader::new(&bytes);
    assert_eq!(i64::read(&mut r), Some(value));
}

/// An `i16` out of range is an error, not a wrapped value: reading an `i16`
/// from any `i64`'s bytes gives the same number or nothing.
#[kani::proof]
#[kani::unwind(11)]
fn a_narrow_integer_read_never_wraps() {
    let value: i64 = kani::any();
    let mut w = Writer::new();
    value.write(&mut w);
    let Ok(bytes) = w.finish() else { unreachable!() };
    let mut r = Reader::new(&bytes);
    match i16::read(&mut r) {
        Some(narrow) => assert_eq!(i64::from(narrow), value),
        None => assert!(i16::try_from(value).is_err()),
    }
}
