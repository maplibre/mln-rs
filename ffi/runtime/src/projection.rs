//! Projections of a map's views, which convert coordinates as the map does.

use mln_engine::camera::{MapProjection, ViewProjection};
use mln_style::error::Error;

use crate::api::map::{Map, MapView};

/// A projection of `view`, or of the map's view without one. A view records
/// only a built-in projection, so one converts in the registered projection
/// that the map draws in, when it draws in one.
pub(crate) fn create(map: &Map, view: Option<MapView>) -> Result<MapProjection, Error> {
    let view = view
        .map(|view| -> Result<_, Error> {
            let view = mln_engine::camera::MapView::try_from(view)?;
            Ok(match map.inner().snapshot()?.view.projection {
                registered @ ViewProjection::Registered(_) => {
                    mln_engine::camera::MapView { projection: registered, ..view }
                }
                ViewProjection::BuiltIn(_) => view,
            })
        })
        .transpose()?;
    map.inner().projection(view.as_ref())
}
