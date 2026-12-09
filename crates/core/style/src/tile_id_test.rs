use super::*;

fn c(z: u8, x: u32, y: u32) -> CanonicalTileID {
    CanonicalTileID::new(z, x, y)
}

#[test]
fn ids_order_by_zoom_then_x_then_y() {
    let sorted = [c(0, 0, 0), c(1, 0, 1), c(1, 1, 0), c(4, 2, 3), c(4, 3, 2), c(5, 0, 0)];
    assert!(sorted.is_sorted_by(|a, b| a < b), "{sorted:?}");
}

#[test]
fn children_come_in_column_then_row_order() {
    assert_eq!(c(4, 2, 3).children(), [c(5, 4, 6), c(5, 4, 7), c(5, 5, 6), c(5, 5, 7)]);
    assert_eq!(c(0, 0, 0).children(), [c(1, 0, 0), c(1, 0, 1), c(1, 1, 0), c(1, 1, 1)]);
}

#[test]
fn displays_as_z_x_y() {
    assert_eq!(c(4, 2, 3).to_string(), "4/2/3");
}
