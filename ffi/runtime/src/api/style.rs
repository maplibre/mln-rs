//! Read and change the sources, layers, and images of a map's style.

use mln_style::error::Error;
use mln_style::tile_id::CanonicalTileID;

use crate::ffi;

/// A tile's zoom level `z`, column `x`, and row `y`, with row 0 at the north.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CanonicalTileId {
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

impl CanonicalTileId {
    /// The tile, checked to have a zoom level from 0 to 32 and a column and
    /// row within it. `name` names it in the error.
    ///
    /// # Errors
    ///
    /// An invalid argument when the tile is outside those ranges.
    pub fn to_tile_id(self, name: &str) -> Result<CanonicalTileID, Error> {
        let Some(z) = u8::try_from(self.z).ok().filter(|z| *z <= 32) else {
            return Err(Error::invalid_argument(format!("{name}.z must be within [0, 32]")));
        };
        let limit = 1u64 << z;
        if u64::from(self.x) >= limit || u64::from(self.y) >= limit {
            return Err(Error::invalid_argument(format!("{name}.x and {name}.y must be less than 2^{name}.z")));
        }
        Ok(CanonicalTileID::new(z, self.x, self.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_ids_stay_within_their_zoom() {
        let tile = CanonicalTileId { z: 32, x: u32::MAX, y: 0 }.to_tile_id("tile").unwrap();
        assert_eq!((tile.z, tile.x), (32, u32::MAX));
        for z in [33, u32::MAX] {
            let error = CanonicalTileId { z, x: 0, y: 0 }.to_tile_id("tile").unwrap_err();
            assert_eq!(error.message, "tile.z must be within [0, 32]");
        }
        let outside = CanonicalTileId { z: 1, x: 2, y: 0 }.to_tile_id("tile_id").unwrap_err();
        assert_eq!(outside.message, "tile_id.x and tile_id.y must be less than 2^tile_id.z");
    }
}
