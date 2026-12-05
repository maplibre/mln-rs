//! `projection.h`: the handles of map projections. The binding surface's
//! exports (`exports::projection`) implement the header's functions.

use mln_ffi_runtime::api::projection::MapProjection;

use crate::error::Error;
use crate::generated::types::mln_map_projection;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static PROJECTIONS: HandleTable<MapProjection> = HandleTable::new(HandleKind::MapProjection);

impl CObject for MapProjection {
    type Entry = MapProjection;

    fn table() -> &'static HandleTable<MapProjection> {
        &PROJECTIONS
    }

    fn object(entry: &MapProjection) -> Self {
        entry.clone()
    }

    fn adopt(projection: Self) -> Result<MapProjection, Error> {
        Ok(projection)
    }
}

/// Releases `projection`, as `mln_map_projection_release()` does.
pub(crate) fn release(projection: mln_map_projection) -> Result<(), Error> {
    // A call that is running finishes with its own reference.
    handles::remove::<MapProjection>(projection).map(drop)
}

#[cfg(test)]
mod tests {
    use approx::assert_relative_eq;

    use crate::exports::map::{mln_map_get_snapshot, mln_map_set_style_json};
    use crate::exports::projection::{
        mln_map_projection_create, mln_map_projection_pixel_for_lat_lng, mln_map_projection_release,
    };
    use crate::generated::types::{
        MLN_PROJECTION_TYPE_VERTICAL_PERSPECTIVE, MLN_STATUS_OK, mln_diagnostic, mln_lat_lng, mln_map_projection,
        mln_map_snapshot, mln_screen_point,
    };
    use crate::handles;
    use crate::map::tests::{create_map, options, release_map, view};
    use crate::runtime::tests::{Waiter, create, release};

    const NULL_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    fn pixel(projection: mln_map_projection, latitude: f64, longitude: f64) -> mln_screen_point {
        let mut point = mln_screen_point { x: -1.0, y: -1.0 };
        let coordinate = mln_lat_lng { latitude, longitude };
        // SAFETY: a local output and a null diagnostic.
        let status =
            unsafe { mln_map_projection_pixel_for_lat_lng(projection, coordinate, &raw mut point, NULL_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        point
    }

    /// A view that a map drew on the globe, kept until after the map's style
    /// switched to a registered projection, converts flat in that
    /// projection, as the header promises of any view: a degree of latitude
    /// at 20 N spans 2048 / 180 pixels at zoom 2, where the identity's 180
    /// degrees are 2048 pixels, about twice what it spans on the globe.
    #[test]
    fn a_globe_view_converts_flat_in_the_registered_projection_the_map_switched_to() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let set_style = |projection: &str| {
            let styled = Waiter::new();
            let style = format!(
                r#"{{"version":8,"projection":{{"type":"{projection}"}},"center":[10,20],"zoom":2,"sources":{{}},"layers":[]}}"#
            );
            // SAFETY: local arguments.
            unsafe { mln_map_set_style_json(map, view(&style), &raw const styled.descriptor, NULL_DIAGNOSTIC) };
            assert_eq!(styled.status(), MLN_STATUS_OK);
        };
        let degree_of_latitude = |projection| pixel(projection, 21.0, 10.0).y - pixel(projection, 20.0, 10.0).y;
        set_style("globe");
        // SAFETY: zeros are a valid snapshot to overwrite.
        let mut snapshot: mln_map_snapshot = unsafe { core::mem::zeroed() };
        snapshot.size = size_of_val(&snapshot) as u32;
        // SAFETY: a local snapshot.
        let status = unsafe { mln_map_get_snapshot(map, &raw mut snapshot, NULL_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        assert_eq!(snapshot.view.projection.to, MLN_PROJECTION_TYPE_VERTICAL_PERSPECTIVE);
        let mut on_the_globe = handles::NULL;
        // SAFETY: locals, and a null diagnostic.
        let status =
            unsafe { mln_map_projection_create(map, &raw const snapshot.view, &raw mut on_the_globe, NULL_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        assert!(degree_of_latitude(on_the_globe).abs() < 7.0);

        set_style("identity");
        let mut flat = handles::NULL;
        // SAFETY: locals, and a null diagnostic.
        let status =
            unsafe { mln_map_projection_create(map, &raw const snapshot.view, &raw mut flat, NULL_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        assert_relative_eq!(degree_of_latitude(flat).abs(), 2048.0 / 180.0, max_relative = 1e-6);

        mln_map_projection_release(on_the_globe);
        mln_map_projection_release(flat);
        release_map(map);
        release(runtime);
    }
}
