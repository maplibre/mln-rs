use super::Convertible;
use crate::geo::{LatLng, LatLngBounds};
use crate::layer::SourceKind;
use crate::math::clamp_f64;
use crate::tileset::{PartialTileset, RasterEncoding, Scheme, VectorEncoding};

#[cfg(target_family = "wasm")]
#[cold]
#[inline(never)]
fn invalid_tileset() -> String {
    "invalid tileset".to_owned()
}

#[cfg(target_family = "wasm")]
#[inline]
fn invalid_member(_name: &str) -> String {
    invalid_tileset()
}

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
fn invalid_member(name: &str) -> String {
    format!("invalid {name}")
}

/// The member `name` of `value` as `read` reads it, or `None` without one. The error names the
/// member when `read` rejects it.
pub(crate) fn optional_member<'v, T>(
    value: &'v Convertible<'_>,
    name: &str,
    read: impl FnOnce(&Convertible<'v>) -> Option<T>,
) -> Result<Option<T>, String> {
    value.object_member(name).map(|member| read(&member).ok_or_else(|| invalid_member(name))).transpose()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn opt_str(value: &Convertible<'_>, name: &str) -> Result<Option<String>, String> {
    match value.object_member(name) {
        None => Ok(None),
        Some(member) => member.to_string().map(Some).ok_or_else(|| invalid_member(name)),
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn opt_num(value: &Convertible<'_>, name: &str) -> Result<Option<f32>, String> {
    match value.object_member(name) {
        None => Ok(None),
        Some(member) => member.to_number().map(Some).ok_or_else(|| invalid_member(name)),
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn opt_zoom(value: &Convertible<'_>, name: &str) -> Result<Option<u8>, String> {
    match value.object_member(name) {
        None => Ok(None),
        Some(member) => zoom(&member).map(Some).ok_or_else(|| invalid_member(name)),
    }
}

/// The tileset members of `value`, a TileJSON document or a style source, whose tiles are of the
/// kind `tiles`, which decides the encodings it may have.
pub(crate) fn convert_tileset(value: &Convertible<'_>, tiles: SourceKind) -> Result<PartialTileset, String> {
    let mut out = PartialTileset::default();
    let (raster_encoding, vector_encoding) = encoding(value, tiles)?;
    out.raster_encoding = raster_encoding;
    out.vector_encoding = vector_encoding;
    out.tiles = match value.object_member("tiles") {
        None => None,
        Some(m) => Some(strings(&m).ok_or_else(|| invalid_member("tiles"))?),
    };
    out.min_zoom = opt_zoom(value, "minzoom")?;
    out.max_zoom = opt_zoom(value, "maxzoom")?;
    out.attribution = opt_str(value, "attribution")?;
    if let Some(scheme) = value.object_member("scheme") {
        out.scheme = Some(match scheme.to_string().as_deref() {
            Some("xyz") => Scheme::Xyz,
            Some("tms") => Scheme::Tms,
            _ => return Err(invalid_member("scheme")),
        });
    }
    out.bounds = match value.object_member("bounds") {
        None => None,
        Some(m) => Some(bounds(&m).ok_or_else(|| invalid_member("bounds"))?),
    };
    if let Some(sparse) = value.object_member("sparse") {
        out.sparse = Some(sparse.to_bool().ok_or_else(|| invalid_member("sparse"))?);
    }
    Ok(out)
}

/// A zoom level from 0 to 255.
fn zoom(value: &Convertible<'_>) -> Option<u8> {
    value.to_number().filter(|zoom| (0.0..=f32::from(u8::MAX)).contains(zoom)).map(|zoom| zoom as u8)
}

fn strings(value: &Convertible<'_>) -> Option<Vec<String>> {
    if !value.is_array() {
        return None;
    }
    let len = value.array_length();
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        out.push(value.array_member(i).to_string()?);
    }
    Some(out)
}

/// `[west, south, east, north]`, clamped to the world's longitudes and latitudes.
fn bounds(value: &Convertible<'_>) -> Option<LatLngBounds> {
    if !value.is_array() || value.array_length() != 4 {
        return None;
    }
    let mut c = [0.0; 4];
    for (i, slot) in c.iter_mut().enumerate() {
        *slot = value.array_member(i).to_double()?;
    }
    let [west, south, east, north] = c;
    let (south, north) = (clamp_f64(south, -90.0, 90.0), clamp_f64(north, -90.0, 90.0));
    if west > east || south > north {
        return None;
    }
    let southwest = LatLng::new(south, west.max(-180.0)).ok()?;
    let northeast = LatLng::new(north, east.min(180.0)).ok()?;
    Some(LatLngBounds::hull(southwest, northeast))
}

/// The `encoding` of a source of vector or raster-dem tiles; other sources have none. A `custom`
/// encoding's factors belong to it, so an object that sets `encoding` replaces another's whole,
/// factors included, and factors without an `encoding` beside them do nothing.
fn encoding(
    value: &Convertible<'_>,
    tiles: SourceKind,
) -> Result<(Option<RasterEncoding>, Option<VectorEncoding>), String> {
    let Some(encoding) = opt_str(value, "encoding")? else {
        return Ok((None, None));
    };
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::match_same_arms, reason = "wasm uses compact static diagnostics")
    )]
    Ok(match (tiles, encoding.as_str()) {
        (SourceKind::Geometry, "mvt") => (None, Some(VectorEncoding::Mapbox)),
        (SourceKind::Geometry, "mlt") => (None, Some(VectorEncoding::Mlt)),
        (SourceKind::RasterDem, "mapbox") => (Some(RasterEncoding::Mapbox), None),
        (SourceKind::RasterDem, "terrarium") => (Some(RasterEncoding::Terrarium), None),
        (SourceKind::RasterDem, "custom") => (
            Some(RasterEncoding::Custom {
                red_factor: opt_num(value, "redFactor")?.unwrap_or(1.0),
                green_factor: opt_num(value, "greenFactor")?.unwrap_or(1.0),
                blue_factor: opt_num(value, "blueFactor")?.unwrap_or(1.0),
                base_shift: opt_num(value, "baseShift")?.unwrap_or(0.0),
            }),
            None,
        ),
        (SourceKind::Geometry, _) => {
            #[cfg(target_family = "wasm")]
            return Err(invalid_tileset());
            #[cfg(not(target_family = "wasm"))]
            return Err("invalid encoding: a vector source's is 'mvt' or 'mlt'".to_owned());
        }
        (SourceKind::RasterDem, _) => {
            #[cfg(target_family = "wasm")]
            return Err(invalid_tileset());
            #[cfg(not(target_family = "wasm"))]
            return Err("invalid encoding: a raster-dem source's is 'mapbox', 'terrarium' or 'custom'".to_owned());
        }
        _ => (None, None),
    })
}

#[cfg(test)]
#[path = "tileset_test.rs"]
mod tests;
