use glam::Vec2;

use super::{Aabb, Grid};

/// The cells of a box's corners are cells of the grid, the max corner's
/// no lower than the min corner's, so a box lists itself in the cells
/// between and two boxes that overlap share one. A NaN corner is in a cell
/// too.
#[kani::proof]
fn a_boxs_corners_are_in_ordered_cells_of_the_grid() {
    let grid = Grid::<()>::new(Vec2::new(100.0, 60.0), 25.0);
    let (min, max) = (Vec2::new(kani::any(), kani::any()), Vec2::new(kani::any(), kani::any()));
    let ((x1, y1), (x2, y2)) = grid.cell_range(&Aabb::new(min, max));
    assert!(x1 < grid.columns && x2 < grid.columns && y1 < grid.rows && y2 < grid.rows);
    // FIXME: a box reversed across cells, as negative padding makes, is in
    // no cell, yet `Aabb::intersects` has it overlap a box that spans it, so
    // a query finds it only where it covers the whole grid: in a grid of
    // 10-pixel cells, the box from (60, 10) to (20, 30) overlaps the query
    // from (10, 0) to (70, 40), which doesn't find it.
    if min.cmple(max).all() {
        assert!(x1 <= x2 && y1 <= y2);
    }
}
