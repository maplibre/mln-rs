use super::{flipped_row, quadrant};

/// Flipping a row twice gives it back, for any row at any zoom.
#[kani::proof]
fn a_row_flipped_twice_is_the_row() {
    let (y, z): (i32, i8) = kani::any();
    assert!(flipped_row(flipped_row(y, z), z) == y);
}

/// A row of a zoom's rows flips to the row as far from the other edge.
#[kani::proof]
fn a_row_flips_to_the_row_as_far_from_the_other_edge() {
    let (y, z): (i32, i8) = kani::any();
    kani::assume((0..=31).contains(&z));
    let rows = 1i64 << z;
    kani::assume(0 <= y && i64::from(y) < rows);
    let flipped = i64::from(flipped_row(y, z));
    assert!(0 <= flipped && flipped < rows);
    assert!(flipped + i64::from(y) == rows - 1);
}

/// The quadrants of a tile's bits, read as base 4 digits, the column's bits
/// from 1 and the row's from 2, give back the tile, for any tile of zooms 0
/// to 31; any bit of any column and row has a quadrant from 0 to 3.
#[kani::proof]
#[kani::unwind(33)]
fn a_tiles_quadrants_read_back_as_the_tile() {
    let (x, y, bit): (i32, i32, u32) = kani::any();
    assert!(quadrant(x, y, bit) < 4);
    kani::assume(x >= 0 && y >= 0);
    let (mut column, mut row) = (0i32, 0i32);
    let mut bit = 31;
    while bit > 0 {
        bit -= 1;
        let digit = quadrant(x, y, bit);
        column = column * 2 + i32::from(digit & 1);
        row = row * 2 + i32::from(digit >> 1);
    }
    assert!(column == x && row == y);
}
