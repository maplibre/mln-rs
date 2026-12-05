//! Checks of `style.h`'s inputs that the handwritten exports of other
//! headers share.

use mln_style::geo::LatLngBounds;
use mln_style::tile_id::CanonicalTileID;

use crate::completion::{self, PendingCompletion};
use crate::error::Error;
use crate::generated::types::{mln_buffer_view, mln_canonical_tile_id, mln_completion, mln_lat_lng_bounds, mln_map};
use crate::{buffer, geo, map};

/// The text of a view that must hold at least one byte, as IDs, URLs and
/// JSON must.
///
/// # Safety
///
/// As for [`buffer::text`].
pub(crate) unsafe fn required_text(view: mln_buffer_view, name: &str) -> Result<String, Error> {
    if view.size == 0 {
        return Err(Error::invalid_argument(format!("{name} must not be empty")));
    }
    // SAFETY: the caller's contract.
    unsafe { buffer::text(view, name) }.map(str::to_owned)
}

/// Fails a command in its place among the map's commands: the call
/// succeeds, and the completion reports `error` once the commands sent
/// before it have run. For inputs that the headers say a command, rather
/// than its call, refuses.
///
/// # Safety
///
/// `completion` is null or valid for the header's use of it.
pub(crate) unsafe fn fail_in_order(map: mln_map, completion: *const mln_completion, error: Error) -> Result<(), Error> {
    let object = map::resolve(map)?;
    // SAFETY: the caller's contract.
    let pending = unsafe { PendingCompletion::optional(completion) }?;
    let sent = object.inner().with_core(|_| ())?;
    completion::forward(sent, pending.map(PendingCompletion::accept), move |_| Err::<(), _>(error));
    Ok(())
}

/// A tile ID within its zoom level, checked in the command.
pub(crate) fn tile_id(tile: mln_canonical_tile_id) -> Result<CanonicalTileID, Error> {
    let z = u8::try_from(tile.z).ok().filter(|z| *z <= 32);
    match z {
        Some(z) if u64::from(tile.x) < 1u64 << z && u64::from(tile.y) < 1u64 << z => {
            Ok(CanonicalTileID::new(z, tile.x, tile.y))
        }
        _ => Err(Error::invalid_argument("tile_id must be a tile within zoom bounds, with z at most 32")),
    }
}

/// Bounds whose corners are on the globe, southwest of each other, checked
/// in the command.
pub(crate) fn bounds(bounds: mln_lat_lng_bounds) -> Result<LatLngBounds, Error> {
    let southwest = geo::lat_lng(bounds.southwest)?;
    let northeast = geo::lat_lng(bounds.northeast)?;
    if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
        return Err(Error::invalid_argument("bounds southwest must be less than or equal to northeast"));
    }
    Ok(LatLngBounds::hull(southwest, northeast))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::types::mln_lat_lng;

    #[test]
    fn tile_ids_and_bounds_stay_on_the_globe() {
        assert!(tile_id(mln_canonical_tile_id { z: 1, x: 1, y: 1 }).is_ok());
        let outside = tile_id(mln_canonical_tile_id { z: 1, x: 2, y: 0 }).unwrap_err();
        assert!(outside.message().contains("within zoom bounds"));
        let point = |latitude, longitude| mln_lat_lng { latitude, longitude };
        assert!(bounds(mln_lat_lng_bounds { southwest: point(-1.0, -1.0), northeast: point(1.0, 1.0) }).is_ok());
        let inverted = bounds(mln_lat_lng_bounds { southwest: point(1.0, 1.0), northeast: point(-1.0, -1.0) });
        assert!(inverted.unwrap_err().message().contains("southwest must be less than or equal"));
    }
}
