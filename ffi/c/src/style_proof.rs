use super::*;

/// Any caller's image of `byte_length` bytes, with a null or dangling
/// pointer to its pixels, which checking it doesn't read.
fn any_image(byte_length: usize) -> mln_premultiplied_rgba8_image {
    let pixels = if kani::any() { core::ptr::null() } else { core::ptr::dangling() };
    let (width, height, stride) = kani::any();
    let size = size_of::<mln_premultiplied_rgba8_image>() as u32;
    mln_premultiplied_rgba8_image { size, width, height, stride, pixels, byte_length }
}

/// A caller's image of any width, stride and length, and a height up to 4,
/// is accepted exactly when its dimensions are positive, its rows' bytes fit
/// a `u32`, its stride covers a row, and its pixels are non-null and cover
/// every row, the last without its padding.
#[kani::proof]
#[kani::unwind(5)]
fn an_image_is_accepted_exactly_when_its_pixels_cover_its_rows() {
    let image = any_image(kani::any());
    kani::assume(image.height <= 4);
    let row = u64::from(image.width) * 4;
    // Where the last row ends: a stride for each row before it, then a row.
    let mut end = row;
    for _ in 1..image.height {
        end += u64::from(image.stride);
    }
    let valid = image.width > 0
        && image.height > 0
        && row <= u64::from(u32::MAX)
        && u64::from(image.stride) >= row
        && !image.pixels.is_null()
        && end <= image.byte_length as u64;
    match image_rows(&image) {
        Ok((rows, stride)) => assert!(valid && (rows as u64, stride as u32) == (row, image.stride)),
        Err(_) => assert!(!valid),
    }
}
