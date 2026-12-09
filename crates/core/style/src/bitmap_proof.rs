use super::{ImageError, PremultipliedImage};
use crate::geometry::Point;
use crate::size::Size;

// The images have fixed sizes: a size the solver could choose would make it
// multiply unknown numbers in every pixel's offset, which takes it minutes.

/// An image of `size`, up to four pixels, with any pixels.
fn any_image(size: Size) -> PremultipliedImage {
    let mut image = PremultipliedImage::new(size);
    let pixels: [u8; 16] = kani::any();
    let bytes = image.data.len();
    image.data.copy_from_slice(&pixels[..bytes]);
    image
}

/// Coordinates of rectangles: `near`, all up to 3, enough to place a
/// rectangle anywhere in the proofs' images or across their edges; or else
/// with one past 2, up to `u32::MAX`, so that the rectangle fits none of
/// them. The two cases together are every rectangle; splitting them keeps
/// the solver from multiplying large numbers in the offsets of pixels, which
/// only a rectangle that fits reaches.
fn any_coordinates<const N: usize>(near: bool) -> [u32; N] {
    let coordinates: [u32; N] = kani::any();
    if near {
        kani::assume(coordinates.iter().all(|&c| c <= 3));
    } else {
        kani::assume(coordinates.iter().any(|&c| c > 2));
    }
    coordinates
}

/// Whether the `size` rectangle at `point` lies within an image of
/// `image_size`, in arithmetic that can't overflow.
fn fits(point: Point<u32>, size: Size, image_size: Size) -> bool {
    u64::from(point.x) + u64::from(size.width) <= u64::from(image_size.width)
        && u64::from(point.y) + u64::from(size.height) <= u64::from(image_size.height)
}

/// Whether pixel (`x`, `y`) is in the `size` rectangle at `point`.
fn inside(x: u32, y: u32, point: Point<u32>, size: Size) -> bool {
    let (x, y) = (u64::from(x), u64::from(y));
    let (left, top) = (u64::from(point.x), u64::from(point.y));
    (left..left + u64::from(size.width)).contains(&x) && (top..top + u64::from(size.height)).contains(&y)
}

fn pixel(image: &PremultipliedImage, x: u32, y: u32) -> &[u8] {
    let i = 4 * (y * image.size.width + x) as usize;
    &image.data[i..i + 4]
}

/// Copying a rectangle from a 1x2 image into a 2x1 one writes the source's
/// pixels into the destination's rectangle and leaves the rest of it as it
/// was, or fails when the rectangle leaves either image. An empty rectangle
/// copies nothing.
fn check_copy(near: bool) {
    let src = any_image(Size::new(1, 2));
    let before = any_image(Size::new(2, 1));
    let mut dst = before.clone();
    let [sx, sy, dx, dy, width, height] = any_coordinates(near);
    let (src_pt, dst_pt, size) = (Point::new(sx, sy), Point::new(dx, dy), Size::new(width, height));
    let result = PremultipliedImage::copy(&src, &mut dst, src_pt, dst_pt, size);
    let fits_both = fits(src_pt, size, src.size) && fits(dst_pt, size, before.size);
    let expected = if size.is_empty() || fits_both { Ok(()) } else { Err(ImageError::OutsideImage) };
    assert!(result == expected);
    assert!(dst.data.len() == before.data.len());
    let y = 0;
    for x in 0..2 {
        let from = if result.is_ok() && inside(x, y, dst_pt, size) {
            pixel(&src, x - dst_pt.x + src_pt.x, y - dst_pt.y + src_pt.y)
        } else {
            pixel(&before, x, y)
        };
        assert!(pixel(&dst, x, y) == from);
    }
}

/// [`check_copy`] for rectangles near the images.
#[kani::proof]
#[kani::unwind(7)]
fn copy_writes_exactly_a_near_rectangle_or_fails() {
    check_copy(true);
}

/// [`check_copy`] for rectangles past the images, at any point.
#[kani::proof]
#[kani::unwind(7)]
fn copy_of_a_far_rectangle_fails_and_writes_nothing() {
    check_copy(false);
}

/// Clearing a rectangle of a 2x2 image zeroes it and leaves the rest of the
/// image as it was, or fails when the rectangle leaves the image. An empty
/// rectangle clears nothing.
fn check_clear(near: bool) {
    let before = any_image(Size::new(2, 2));
    let mut image = before.clone();
    let [x, y, width, height] = any_coordinates(near);
    let (pt, size) = (Point::new(x, y), Size::new(width, height));
    let result = PremultipliedImage::clear(&mut image, pt, size);
    let expected = if size.is_empty() || fits(pt, size, before.size) { Ok(()) } else { Err(ImageError::OutsideImage) };
    assert!(result == expected);
    assert!(image.data.len() == before.data.len());
    for y in 0..2 {
        for x in 0..2 {
            let expected: &[u8] = if result.is_ok() && inside(x, y, pt, size) { &[0; 4] } else { pixel(&before, x, y) };
            assert!(pixel(&image, x, y) == expected);
        }
    }
}

/// [`check_clear`] for rectangles near the image.
#[kani::proof]
#[kani::unwind(7)]
fn clear_zeroes_exactly_a_near_rectangle_or_fails() {
    check_clear(true);
}

/// [`check_clear`] for rectangles past the image, at any point.
#[kani::proof]
#[kani::unwind(7)]
fn clear_of_a_far_rectangle_fails_and_writes_nothing() {
    check_clear(false);
}
