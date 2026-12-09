use super::{ImageType, expand_to_rgba, image_type};

/// Widens the pixels of `N` bytes at the front of `data` into a new buffer
/// that fills `data`'s length, a pixel at a time.
fn widened<const N: usize>(data: &[u8; 16], to_rgba: impl Fn([u8; N]) -> [u8; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    let mut i = 0;
    while i < 4 {
        let mut pixel = [0; N];
        let mut j = 0;
        while j < N {
            pixel[j] = data[i * N + j];
            j += 1;
        }
        let rgba = to_rgba(pixel);
        let mut j = 0;
        while j < 4 {
            out[i * 4 + j] = rgba[j];
            j += 1;
        }
        i += 1;
    }
    out
}

/// Widening pixels in place gives what widening them into a new buffer
/// does, though each wider pixel overwrites narrower ones: for four pixels
/// of one, two and three bytes.
#[kani::proof]
#[kani::unwind(17)]
fn widening_in_place_matches_widening_into_a_new_buffer() {
    let data: [u8; 16] = kani::any();
    let mut in_place = data;
    expand_to_rgba(&mut in_place, |[g]| [g, g, g, 0xff]);
    assert!(in_place == widened(&data, |[g]| [g, g, g, 0xff]));
    let mut in_place = data;
    expand_to_rgba(&mut in_place, |[g, a]| [g, g, g, a]);
    assert!(in_place == widened(&data, |[g, a]| [g, g, g, a]));
    let mut in_place = data;
    expand_to_rgba(&mut in_place, |[r, g, b]| [r, g, b, 0xff]);
    assert!(in_place == widened(&data, |[r, g, b]| [r, g, b, 0xff]));
}

/// Any bytes have the type their signature says, without a panic: a WebP
/// file starts `RIFF` and has `WEBP` at byte 8 of at least 16, a PNG starts
/// `\x89PNG` and a JPEG `\xFF\xD8`. For up to 17 bytes.
#[kani::proof]
fn an_image_type_is_the_signature_its_bytes_start_with() {
    let (bytes, len): ([u8; 17], usize) = kani::any();
    kani::assume(len <= bytes.len());
    let data = &bytes[..len];
    let expected = if len >= 16 && data.starts_with(b"RIFF") && data[8..12] == *b"WEBP" {
        Some(ImageType::Webp)
    } else if data.starts_with(b"\x89PNG") {
        Some(ImageType::Png)
    } else if data.starts_with(b"\xFF\xD8") {
        Some(ImageType::Jpeg)
    } else {
        None
    };
    assert!(image_type(data) == expected);
}
