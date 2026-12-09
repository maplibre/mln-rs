use std::num::NonZero;

use super::*;

/// `value`'s bytes, written into room for them all, so that the solver
/// doesn't follow the vector's growth.
fn encode<T: Wire>(value: &T) -> Vec<u8> {
    let mut w = Writer::with_capacity(32);
    value.write(&mut w);
    let Ok(bytes) = w.finish() else { unreachable!() };
    bytes
}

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
    assert!(r.varint() == Some(value));
    assert!(r.rest().is_empty());
}

/// A varint read from any bytes, up to eleven, takes the bytes up to the
/// first without its high bit and gives the number that their low seven
/// bits spell, least significant first. More than ten bytes, or a number
/// past `u64::MAX`, is an error.
#[kani::proof]
#[kani::unwind(12)]
fn a_varint_read_is_the_number_its_bytes_spell() {
    let bytes: [u8; 11] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let input = &bytes[..len];

    let mut spelled = 0u128;
    let mut end = None;
    let mut i = 0;
    while i < len {
        spelled |= u128::from(input[i] & 0x7f) << (7 * i);
        if input[i] & 0x80 == 0 {
            end = Some(i + 1);
            break;
        }
        i += 1;
    }

    let mut r = Reader::new(input);
    match (r.varint(), end) {
        (Some(value), Some(end)) => {
            assert!(end <= 10 && u128::from(value) == spelled);
            assert!(r.rest().len() == len - end);
        }
        (None, end) => {
            assert!(end.is_none_or(|end| end > 10 || spelled > u128::from(u64::MAX)));
        }
        (Some(_), None) => unreachable!(),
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
    assert!(i64::read(&mut r) == Some(value));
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
        Some(narrow) => {
            assert!(i64::from(narrow) == value);
        }
        None => {
            assert!(i16::try_from(value).is_err());
        }
    }
}

/// A bool is one byte, 0 or 1: it reads back, and any other byte is an
/// error.
#[kani::proof]
fn a_bool_is_a_byte_of_zero_or_one() {
    let value: bool = kani::any();
    assert!(encode(&value) == [u8::from(value)]);
    let byte: u8 = kani::any();
    match from_slice::<bool>(&[byte]) {
        Ok(value) => {
            assert!(u8::from(value) == byte);
        }
        Err(_) => {
            assert!(byte > 1);
        }
    }
}

/// A char reads back from the varint of its code point, and any other
/// number is an error: a surrogate, or past U+10FFFF.
#[kani::proof]
#[kani::unwind(11)]
fn a_char_is_the_varint_of_its_code_point() {
    let value: char = kani::any();
    assert!(from_slice::<char>(&encode(&value)) == Ok(value));
    let number: u64 = kani::any();
    match from_slice::<char>(&encode(&number)) {
        Ok(value) => {
            assert!(u64::from(u32::from(value)) == number);
        }
        Err(_) => {
            assert!(number > 0x10_ffff || (0xd800..=0xdfff).contains(&number));
        }
    }
}

/// A float reads back with the same bits, a NaN's payload too.
#[kani::proof]
fn a_float_reads_back_bit_for_bit() {
    let single = f32::from_bits(kani::any());
    let bytes = encode(&single);
    assert!(bytes.len() == 4);
    assert!(from_slice::<f32>(&bytes).is_ok_and(|read| read.to_bits() == single.to_bits()));
    let double = f64::from_bits(kani::any());
    let bytes = encode(&double);
    assert!(bytes.len() == 8);
    assert!(from_slice::<f64>(&bytes).is_ok_and(|read| read.to_bits() == double.to_bits()));
}

/// A non-zero integer is its integer: it reads back, and a zero is an
/// error.
#[kani::proof]
#[kani::unwind(11)]
fn a_non_zero_integer_reads_back_and_zero_is_an_error() {
    let number: u64 = kani::any();
    match from_slice::<NonZero<u64>>(&encode(&number)) {
        Ok(value) => {
            assert!(value.get() == number);
        }
        Err(_) => {
            assert!(number == 0);
        }
    }
    let byte: u8 = kani::any();
    match from_slice::<NonZero<u8>>(&[byte]) {
        Ok(value) => {
            assert!(value.get() == byte);
        }
        Err(_) => {
            assert!(byte == 0);
        }
    }
}

/// `value` as a varint of ten bytes, the longest a reader takes, so that
/// what follows it is at a fixed offset.
fn long_varint(value: u64) -> [u8; 10] {
    let mut bytes = [0x80; 10];
    let mut i = 0;
    while i < 10 {
        bytes[i] |= ((value >> (7 * i)) & 0x7f) as u8;
        i += 1;
    }
    bytes[9] &= 0x7f;
    bytes
}

/// A duration reads as its seconds, then its nanoseconds, which it writes;
/// nanoseconds of a whole second or more are an error, not a carry into
/// seconds that could overflow.
#[kani::proof]
#[kani::unwind(11)]
fn a_duration_reads_back_and_rejects_a_second_of_nanos() {
    let (secs, nanos): (u64, u32) = kani::any();
    let mut bytes = [0; 20];
    bytes[..10].copy_from_slice(&long_varint(secs));
    bytes[10..].copy_from_slice(&long_varint(u64::from(nanos)));
    match from_slice::<Duration>(&bytes) {
        Ok(duration) => {
            assert!(duration.as_secs() == secs && duration.subsec_nanos() == nanos);
        }
        Err(_) => {
            assert!(nanos >= 1_000_000_000);
        }
    }
}

/// An `Option` is a byte 0 or 1, then the value: it reads back, and any
/// other first byte is an error.
#[kani::proof]
#[kani::unwind(4)]
fn an_option_is_a_byte_of_zero_or_one_then_the_value() {
    let value: Option<u8> = kani::any();
    assert!(from_slice::<Option<u8>>(&encode(&value)) == Ok(value));
    let tag: u8 = kani::any();
    let bytes = [tag, 7];
    let mut r = Reader::new(&bytes);
    match Option::<u8>::read(&mut r) {
        Some(None) => {
            assert!(tag == 0 && r.rest() == [7]);
        }
        Some(Some(value)) => {
            assert!(tag == 1 && value == 7);
        }
        None => {
            assert!(tag > 1);
        }
    }
}

/// A string read from any bytes, up to three, is the bytes after its length,
/// borrowed, or an error: a length past the end, or bytes that aren't
/// UTF-8.
#[kani::proof]
#[kani::unwind(5)]
fn a_string_read_of_any_bytes_is_its_bytes_or_an_error() {
    let bytes: [u8; 3] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let input = &bytes[..len];
    let mut r = Reader::new(input);
    if let Some(value) = read_str(&mut r) {
        let mut header = Reader::new(input);
        assert!(header.varint() == Some(value.len() as u64));
        assert!(value.as_bytes().as_ptr() == header.rest().as_ptr());
        assert!(r.rest().len() == header.rest().len() - value.len());
    }
}

/// A sequence of two items reads back, as a `Vec` and as a boxed slice.
/// A read of any length is the next proof's.
#[kani::proof]
#[kani::unwind(4)]
fn a_sequence_reads_back() {
    let items: [bool; 2] = kani::any();
    let Ok(read) = from_slice::<Vec<bool>>(&encode(&items.to_vec())) else { unreachable!() };
    assert!(read.len() == 2 && read[0] == items[0] && read[1] == items[1]);
    let Ok(read) = from_slice::<Box<[bool]>>(&encode(&Box::<[bool]>::from(items))) else { unreachable!() };
    assert!(read.len() == 2 && read[0] == items[0] && read[1] == items[1]);
}

/// A sequence read from any bytes, up to four, is a value or an error
/// after at most one item per byte: a length past the input fails at the
/// input's end rather than reading for the length it claims. Kani proves
/// the bound when it checks that the loop unwinds enough.
#[kani::proof]
#[kani::unwind(6)]
fn a_sequence_read_takes_at_most_one_item_per_byte() {
    let bytes: [u8; 4] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let input = &bytes[..len];
    let mut r = Reader::new(input);
    if let Some(items) = Vec::<bool>::read(&mut r) {
        let mut header = Reader::new(input);
        assert!(header.length() == Some(items.len()));
        assert!(r.rest().len() == header.rest().len() - items.len());
    }
}

/// A tuple and an array are their items in order: they read back.
#[kani::proof]
#[kani::unwind(4)]
fn a_tuple_and_an_array_read_back() {
    let tuple: (u8, bool, f32, i8) = kani::any();
    kani::assume(tuple == tuple);
    assert!(from_slice(&encode(&tuple)) == Ok(tuple));
    let array: [u8; 3] = kani::any();
    assert!(from_slice(&encode(&array)) == Ok(array));
}

#[derive(Debug, PartialEq, Wire)]
struct Named<T> {
    a: u8,
    b: Option<T>,
    #[wire(skip)]
    c: u8,
}

#[derive(Debug, PartialEq, Wire)]
enum Shape {
    Empty,
    Point(i8, bool),
    Named { name: bool, sides: Option<u8> },
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
enum Fieldless {
    A,
    B,
    C,
}

#[derive(Debug, Default, PartialEq, Wire)]
#[wire(default)]
struct Defaults {
    a: u8,
    #[wire(skip)]
    b: u16,
    #[wire(with = "as_u16")]
    c: u8,
}

mod as_u16 {
    use crate::{Reader, Wire, Writer};

    pub(super) fn write(value: &u8, w: &mut Writer<'_>) {
        u16::from(*value).write(w);
    }

    pub(super) fn read(r: &mut Reader<'_>) -> Option<u8> {
        u8::try_from(u16::read(r)?).ok()
    }
}

fn any_shape() -> Shape {
    match kani::any::<u8>() {
        0 => Shape::Empty,
        1 => Shape::Point(kani::any(), kani::any()),
        _ => Shape::Named { name: kani::any(), sides: kani::any() },
    }
}

/// Any value of a derived struct of an enum reads back, with its skipped
/// field as its default.
#[kani::proof]
#[kani::unwind(11)]
fn a_derived_value_reads_back() {
    let value = Named { a: kani::any(), b: kani::any::<bool>().then(any_shape), c: kani::any() };
    let bytes = encode(&value);
    let expected = Named { c: 0, ..value };
    assert!(from_slice::<Named<Shape>>(&bytes).is_ok_and(|read| read == expected));

    let defaults = Defaults { a: kani::any(), b: 0, c: kani::any() };
    assert!(from_slice::<Defaults>(&encode(&defaults)).is_ok_and(|read| read == defaults));
}

/// A proper prefix of a derived value's encoding is an error: a value
/// ends where its last field does.
#[kani::proof]
#[kani::unwind(11)]
fn a_proper_prefix_of_an_encoding_is_an_error() {
    let value = Named { a: kani::any(), b: kani::any::<bool>().then(any_shape), c: 0 };
    let bytes = encode(&value);
    let end: usize = kani::any();
    kani::assume(end < bytes.len());
    assert!(from_slice::<Named<Shape>>(&bytes[..end]).is_err());
}

/// A derived enum reads the variant its index names, and an index past its
/// variants is an error, both for an enum with fields and for a fieldless
/// one, which reads from a table.
#[kani::proof]
#[kani::unwind(11)]
fn a_derived_enum_reads_the_variant_its_index_names() {
    let tag: u64 = kani::any();
    let bytes = encode(&tag);
    match from_slice::<Fieldless>(&bytes) {
        Ok(variant) => {
            assert!(tag < 3 && variant as u64 == tag);
        }
        Err(_) => {
            assert!(tag >= 3);
        }
    }
    // Without the fields of the variants that have them.
    match from_slice::<Shape>(&bytes) {
        Ok(shape) => {
            assert!(tag == 0 && shape == Shape::Empty);
        }
        Err(_) => {
            assert!(tag != 0);
        }
    }
}

/// An enum's variant index writes as the varint of its number, its one-byte
/// shortcut too.
#[kani::proof]
#[kani::unwind(6)]
fn a_tag_writes_as_its_varint() {
    let tag: u32 = kani::any();
    let mut w = Writer::with_capacity(8);
    write_tag(&mut w, tag);
    let mut expected = Writer::with_capacity(8);
    write_varint(&mut expected, u64::from(tag));
    let (Ok(bytes), Ok(expected)) = (w.finish(), expected.finish()) else { unreachable!() };
    assert!(bytes == expected);
}

/// Plain values written in a message, without payloads, read back from
/// their bytes, and bytes that aren't a whole number of values are an
/// error, as is an index of a payload the message doesn't have.
#[kani::proof]
#[kani::unwind(6)]
fn plain_values_read_back_and_a_partial_one_is_an_error() {
    let values: [u16; 2] = kani::any();
    let mut w = Writer::with_capacity(8);
    payload::pod::write(&values, &mut w);
    let Ok(bytes) = w.finish() else { unreachable!() };
    assert!(payload::pod::read::<u16>(&mut Reader::new(&bytes)).is_some_and(|read| read == values));

    let inline: [u8; 3] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= inline.len());
    let mut message = vec![0, len as u8];
    message.extend_from_slice(&inline[..len]);
    let read = payload::pod::read::<u16>(&mut Reader::new(&message));
    assert!(read.is_some() == len.is_multiple_of(2));

    let index: u8 = kani::any();
    kani::assume(index < 0x80);
    assert!(payload::pod::read::<u16>(&mut Reader::new(&[1, index])).is_none());
}
