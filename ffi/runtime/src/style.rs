//! The checks and conversions of what callers give and read of a map's
//! style: images, GeoJSON source options, transitions, and what the style
//! reports of its sources, layers and images.

use std::sync::Arc;
use std::time::Duration;

use mln_runtime::{GeoJsonSourceOptions as RuntimeGeoJsonOptions, LayerInfo, SourceInfo};
use mln_style::TransitionOptions;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::expression::Functions;
use mln_style::image::{ImageContent as StyleImageContent, StyleImage, TextFit};
use mln_style::size::Size;
use mln_style::source::StyleSourceType as _;
use mln_style::sources::{GeoJsonSourceType, ImageSourceType, RasterDemSourceType, RasterSourceType, VectorSourceType};
use mln_style::tileset::{RasterEncoding, Scheme, VectorEncoding};

use crate::api::map::{LatLng, LatLngBounds, UnitBezier};
use crate::api::style::{
    GeoJsonSourceInfo, GeoJsonSourceOptions, ImageContent, ImageStretch, PremultipliedRgba8Image, StyleImageInfo,
    StyleImageOptions, StyleImageTextFit, StyleLayerInfo, StyleLayerVisibility, StyleRasterDemEncoding,
    StyleSourceInfo, StyleSourceTileInfo, StyleSourceType, StyleTileScheme, StyleTransitionOptions,
    StyleVectorTileEncoding,
};
use crate::geojson_source;
use crate::vocab::Json;

/// Checks that `text`, named `name`, isn't empty, as IDs, URLs and names
/// must not be.
///
/// # Errors
///
/// An invalid argument when it is.
pub fn require_text(text: &str, name: &str) -> Result<(), Error> {
    if text.is_empty() { Err(Error::invalid_argument(format!("{name} must not be empty"))) } else { Ok(()) }
}

/// The geographic bounds, checked to have finite corners on the globe, the
/// southwest one southwest of the other.
///
/// # Errors
///
/// An invalid argument for bounds outside the globe or inverted.
pub fn bounds(bounds: LatLngBounds) -> Result<mln_style::geo::LatLngBounds, Error> {
    let southwest = mln_style::geo::LatLng::try_from(bounds.southwest)?;
    let northeast = mln_style::geo::LatLng::try_from(bounds.northeast)?;
    if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
        return Err(Error::invalid_argument("bounds southwest must be less than or equal to northeast"));
    }
    Ok(mln_style::geo::LatLngBounds::hull(southwest, northeast))
}

/// A copy of an image, with its rows packed.
///
/// # Errors
///
/// An invalid argument for an image without pixels, a stride shorter than
/// its rows, or fewer bytes than its rows need.
pub fn image(image: PremultipliedRgba8Image) -> Result<PremultipliedImage, Error> {
    let PremultipliedRgba8Image { width, height, stride, pixels } = image;
    if width == 0 || height == 0 {
        return Err(Error::invalid_argument("image dimensions must be positive"));
    }
    let row = usize::try_from(width).ok().and_then(|width| width.checked_mul(4));
    let Some(row) = row.filter(|row| u32::try_from(*row).is_ok()) else {
        return Err(Error::invalid_argument("image row byte length overflows"));
    };
    let stride = stride as usize;
    if stride < row {
        return Err(Error::invalid_argument("image stride must be at least width * 4"));
    }
    let required = (height as usize - 1).checked_mul(stride).and_then(|rows| rows.checked_add(row));
    if required.is_none_or(|required| pixels.len() < required) {
        return Err(Error::invalid_argument("image pixels are too short for its rows"));
    }
    let packed = if stride == row {
        let mut pixels = pixels;
        pixels.truncate(row * height as usize);
        pixels
    } else {
        let mut packed = Vec::with_capacity(row * height as usize);
        for line in pixels.chunks(stride).take(height as usize) {
            packed.extend_from_slice(&line[..row]);
        }
        packed
    };
    Ok(PremultipliedImage::from_vec(Size::new(width, height), packed))
}

/// The four corners of an image source, clockwise from the top left.
///
/// # Errors
///
/// An invalid argument for other than four corners, a corner off the globe,
/// or corners that all match.
pub fn corners(coordinates: &[LatLng]) -> Result<[mln_style::geo::LatLng; 4], Error> {
    let corners: [LatLng; 4] =
        coordinates.try_into().map_err(|_| Error::invalid_argument("an image source must have 4 coordinates"))?;
    let corners = corners.map(mln_style::geo::LatLng::try_from);
    let [a, b, c, d] = corners;
    let corners = [a?, b?, c?, d?];
    if corners.iter().all(|corner| *corner == corners[0]) {
        return Err(Error::invalid_argument("image source coordinates must not all match"));
    }
    Ok(corners)
}

/// The stretch intervals of one axis, named `name`: finite, each wider than
/// nothing, in increasing order without overlap. The map divides by their
/// summed width.
fn stretches(stretches: &[ImageStretch], name: &str) -> Result<Vec<(f32, f32)>, Error> {
    let mut last = f32::NEG_INFINITY;
    stretches
        .iter()
        .map(|stretch| {
            if !stretch.from.is_finite() || !stretch.to.is_finite() {
                return Err(Error::invalid_argument(format!("{name} intervals must be finite")));
            }
            if stretch.from >= stretch.to {
                return Err(Error::invalid_argument(format!("{name} intervals must have a positive width")));
            }
            if stretch.from < last {
                return Err(Error::invalid_argument(format!("{name} intervals must increase and must not overlap")));
            }
            last = stretch.to;
            Ok((stretch.from, stretch.to))
        })
        .collect()
}

impl From<StyleImageTextFit> for TextFit {
    fn from(fit: StyleImageTextFit) -> Self {
        match fit {
            StyleImageTextFit::StretchOrShrink => Self::StretchOrShrink,
            StyleImageTextFit::StretchOnly => Self::StretchOnly,
            StyleImageTextFit::Proportional => Self::Proportional,
        }
    }
}

impl From<TextFit> for StyleImageTextFit {
    fn from(fit: TextFit) -> Self {
        match fit {
            TextFit::StretchOrShrink => Self::StretchOrShrink,
            TextFit::StretchOnly => Self::StretchOnly,
            TextFit::Proportional => Self::Proportional,
        }
    }
}

/// A style image named `id` of `pixels`, as `options` describe it.
///
/// # Errors
///
/// An invalid argument for an image that [`image`] refuses, a pixel ratio
/// that isn't finite and positive, stretches that aren't finite, increasing
/// and apart, or content insets that aren't finite or run backwards.
pub fn style_image(
    id: String,
    pixels: PremultipliedRgba8Image,
    options: StyleImageOptions,
) -> Result<StyleImage, Error> {
    let StyleImageOptions {
        stretch_x,
        stretch_y,
        content,
        text_fit_width,
        text_fit_height,
        pixel_ratio,
        sdf,
        keep_unused,
    } = options;
    let pixels = image(pixels)?;
    let pixel_ratio = pixel_ratio.unwrap_or(1.0);
    if !pixel_ratio.is_finite() || pixel_ratio <= 0.0 {
        return Err(Error::invalid_argument("pixel_ratio must be finite and positive"));
    }
    let stretch_x = stretches(&stretch_x, "stretch_x")?;
    let stretch_y = stretches(&stretch_y, "stretch_y")?;
    let content = match content {
        None => None,
        Some(ImageContent { left, top, right, bottom }) => {
            if ![left, top, right, bottom].iter().all(|inset| inset.is_finite()) {
                return Err(Error::invalid_argument("content insets must be finite"));
            }
            if left > right || top > bottom {
                return Err(Error::invalid_argument("content insets must not run backwards"));
            }
            Some(StyleImageContent { left, top, right, bottom })
        }
    };
    let mut image = StyleImage::new(
        id,
        pixels,
        pixel_ratio,
        sdf.unwrap_or(false),
        stretch_x,
        stretch_y,
        content,
        text_fit_width.map(TextFit::from),
        text_fit_height.map(TextFit::from),
    )?;
    image.keep_unused = keep_unused.unwrap_or(false);
    Ok(image)
}

/// What the style reports of `image`.
#[must_use]
pub fn image_info(image: &StyleImage) -> StyleImageInfo {
    let intervals =
        |stretches: &[(f32, f32)]| stretches.iter().map(|&(from, to)| ImageStretch { from, to }).collect::<Vec<_>>();
    StyleImageInfo {
        width: image.image.size.width,
        height: image.image.size.height,
        pixels: image.image.data.clone(),
        stretch_x: intervals(&image.stretch_x),
        stretch_y: intervals(&image.stretch_y),
        content: image.content.map(|StyleImageContent { left, top, right, bottom }| ImageContent {
            left,
            top,
            right,
            bottom,
        }),
        text_fit_width: image.text_fit_width.map(StyleImageTextFit::from),
        text_fit_height: image.text_fit_height.map(StyleImageTextFit::from),
        pixel_ratio: image.pixel_ratio,
        sdf: image.sdf,
        keep_unused: image.keep_unused,
    }
}

/// A zoom level, named `name`, as a whole number, which saturates at the
/// largest `u8`, so that the runtime reports a level past its limit.
fn whole_zoom_level(zoom: f64, name: &str) -> Result<u8, Error> {
    if zoom.is_finite() && zoom >= 0.0 && zoom.fract() == 0.0 {
        Ok(zoom.min(f64::from(u8::MAX)) as u8)
    } else {
        Err(Error::invalid_argument(format!("{name} must be a whole zoom level")))
    }
}

/// The runtime's options of a GeoJSON source, with the defaults for the
/// fields that `options` leaves out, and its `attribution`. Its cluster
/// properties are checked against `functions`.
///
/// # Errors
///
/// An invalid argument for a zoom level that isn't whole, a count that
/// doesn't fit this platform, or cluster properties that aren't a
/// `clusterProperties` object.
pub fn geojson_options(
    options: GeoJsonSourceOptions,
    attribution: Option<&str>,
    functions: &Arc<Functions>,
) -> Result<RuntimeGeoJsonOptions, Error> {
    let mut result = RuntimeGeoJsonOptions::default();
    if let Some(zoom) = options.max_zoom {
        result.max_zoom = whole_zoom_level(zoom, "max_zoom")?;
    }
    if let Some(zoom) = options.min_zoom {
        result.min_zoom = whole_zoom_level(zoom, "min_zoom")?;
    }
    if let Some(zoom) = options.cluster_max_zoom {
        result.cluster_max_zoom = whole_zoom_level(zoom, "cluster_max_zoom")?;
    }
    if let Some(tolerance) = options.tolerance {
        result.tolerance = tolerance;
    }
    // A width past the runtime's limit saturates, and the runtime reports it.
    if let Some(buffer) = options.buffer {
        result.buffer = u16::try_from(buffer).unwrap_or(u16::MAX);
    }
    if let Some(radius) = options.cluster_radius {
        result.cluster_radius = u16::try_from(radius).unwrap_or(u16::MAX);
    }
    if let Some(points) = options.cluster_min_points {
        result.cluster_min_points = usize::try_from(points)
            .map_err(|_| Error::invalid_argument(format!("cluster_min_points must be at most {}", usize::MAX)))?;
    }
    result.line_metrics = options.line_metrics.unwrap_or(false);
    result.cluster = options.cluster.unwrap_or(false);
    result.cluster_properties = options.cluster_properties.map(|Json(json)| json).filter(|json| !json.is_empty());
    result.attribution = attribution.filter(|text| !text.is_empty()).map(str::to_owned);
    // The call refuses malformed cluster properties itself, so they parse
    // here first.
    geojson_source::check_cluster_properties(&result, functions)?;
    Ok(result)
}

/// The type of sources of the type `name`.
fn source_type(name: &str) -> StyleSourceType {
    [
        (VectorSourceType::INFO, StyleSourceType::Vector),
        (RasterSourceType::INFO, StyleSourceType::Raster),
        (RasterDemSourceType::INFO, StyleSourceType::RasterDem),
        (GeoJsonSourceType::INFO, StyleSourceType::GeoJson),
        (ImageSourceType::INFO, StyleSourceType::Image),
    ]
    .into_iter()
    .find_map(|(info, kind)| (info.name == name).then_some(kind))
    .unwrap_or(StyleSourceType::Unknown)
}

/// What the style reports of a source.
#[must_use]
pub fn source_info(info: SourceInfo) -> StyleSourceInfo {
    let SourceInfo { id, source_type: name, is_volatile, attribution, url, tiles, tile_size, vector_encoding, geojson } =
        info;
    let bounds = tiles
        .as_ref()
        .and_then(|tiles| tiles.bounds)
        .map(|bounds| LatLngBounds { southwest: bounds.southwest().into(), northeast: bounds.northeast().into() });
    // A custom encoding has no value of its own, so it reports none.
    let raster_encoding = tiles.as_ref().and_then(|tiles| match tiles.raster_encoding {
        Some(RasterEncoding::Mapbox) => Some(StyleRasterDemEncoding::Mapbox),
        Some(RasterEncoding::Terrarium) => Some(StyleRasterDemEncoding::Terrarium),
        Some(RasterEncoding::Custom { .. }) | None => None,
    });
    StyleSourceInfo {
        id,
        source_type: source_type(name),
        is_volatile,
        attribution,
        url,
        tile_json: tiles.map(|tiles| StyleSourceTileInfo {
            tile_urls: tiles.urls,
            min_zoom: tiles.zoom_range.min.into(),
            max_zoom: tiles.zoom_range.max.into(),
            scheme: match tiles.scheme {
                Scheme::Xyz => StyleTileScheme::Xyz,
                Scheme::Tms => StyleTileScheme::Tms,
            },
        }),
        bounds,
        tile_size: tile_size.map(u32::from),
        vector_encoding: vector_encoding.map(|encoding| match encoding {
            VectorEncoding::Mapbox => StyleVectorTileEncoding::Mvt,
            VectorEncoding::Mlt => StyleVectorTileEncoding::Mlt,
        }),
        raster_encoding,
        geo_json: geojson.map(|options| GeoJsonSourceInfo {
            min_zoom: options.min_zoom.into(),
            max_zoom: options.max_zoom.into(),
            tolerance: options.tolerance,
            cluster_max_zoom: options.cluster_max_zoom.into(),
            cluster_properties: options.cluster_properties.map(Json),
            buffer: options.buffer.into(),
            cluster_radius: options.cluster_radius.into(),
            cluster_min_points: options.cluster_min_points as u64,
            line_metrics: options.line_metrics,
            cluster: options.cluster,
        }),
    }
}

/// What the style reports of a layer.
#[must_use]
pub fn layer_info(info: LayerInfo) -> StyleLayerInfo {
    StyleLayerInfo {
        id: info.id,
        layer_type: info.layer_type.to_owned(),
        source_id: info.source_id,
        source_layer: info.source_layer,
        min_zoom: info.min_zoom.unwrap_or(f64::NEG_INFINITY),
        max_zoom: info.max_zoom.unwrap_or(f64::INFINITY),
        visibility: if info.visible { StyleLayerVisibility::Visible } else { StyleLayerVisibility::None },
    }
}

/// A span of `milliseconds`, named `name`.
fn duration_ms(milliseconds: f64, name: &str) -> Result<Duration, Error> {
    let nanos = milliseconds * 1e6;
    if milliseconds.is_finite() && milliseconds >= 0.0 && nanos < u64::MAX as f64 {
        Ok(Duration::from_nanos(nanos.round() as u64))
    } else {
        Err(Error::invalid_argument(format!("{name} must be finite, not negative, and fit the native duration range")))
    }
}

/// A transition's easing, named `name`: every control point finite, and
/// `x1` and `x2` within [0, 1].
fn easing(bezier: UnitBezier, name: &str) -> Result<[f64; 4], Error> {
    let UnitBezier { x1, y1, x2, y2 } = bezier;
    if [x1, y1, x2, y2].iter().all(|value| value.is_finite()) && (0.0..=1.0).contains(&x1) && (0.0..=1.0).contains(&x2)
    {
        Ok([x1, y1, x2, y2])
    } else {
        Err(Error::invalid_argument(format!("{name} x values must be within [0, 1] and all values must be finite")))
    }
}

/// The style's transition of `options`.
///
/// # Errors
///
/// An invalid argument for a duration or delay that is negative or not
/// finite, or an easing whose x values are outside [0, 1].
pub fn transition_options(options: StyleTransitionOptions) -> Result<TransitionOptions, Error> {
    let duration = options.duration_ms.map(|duration| duration_ms(duration, "transition duration_ms")).transpose()?;
    let delay = options.delay_ms.map(|delay| duration_ms(delay, "transition delay_ms")).transpose()?;
    let placement = options.enable_placement_transitions.unwrap_or(true);
    let easing = options.easing.map(|bezier| easing(bezier, "transition easing")).transpose()?;
    Ok(TransitionOptions { easing, ..TransitionOptions::new(duration, delay, placement) })
}

/// The options of the style's transition. The style always holds whether
/// placements fade.
#[must_use]
pub fn from_transition_options(options: TransitionOptions) -> StyleTransitionOptions {
    let milliseconds = |duration: Duration| duration.as_nanos() as f64 / 1e6;
    StyleTransitionOptions {
        duration_ms: options.duration.map(milliseconds),
        delay_ms: options.delay.map(milliseconds),
        enable_placement_transitions: Some(options.enable_placement_transitions),
        easing: options.easing.map(|[x1, y1, x2, y2]| UnitBezier { x1, y1, x2, y2 }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(width: u32, height: u32, stride: u32, bytes: &[u8]) -> PremultipliedRgba8Image {
        PremultipliedRgba8Image { width, height, stride, pixels: bytes.to_vec() }
    }

    #[test]
    fn padded_rows_pack_and_short_pixels_fail() {
        let padded = [1, 2, 3, 4, 9, 9, 5, 6, 7, 8, 9, 9];
        assert_eq!(image(pixels(1, 2, 6, &padded)).unwrap().data, [1, 2, 3, 4, 5, 6, 7, 8]);
        // The last row needs no padding.
        assert!(image(pixels(1, 2, 6, &padded[..10])).is_ok());
        let cases = [
            (pixels(1, 2, 6, &padded[..9]), "image pixels are too short for its rows"),
            (pixels(1, 2, 3, &padded), "image stride must be at least width * 4"),
            (pixels(0, 2, 6, &padded), "image dimensions must be positive"),
        ];
        for (image, message) in cases {
            assert_eq!(super::image(image).unwrap_err().message, message);
        }
    }

    #[test]
    fn stretches_widen_and_increase() {
        let check = |intervals: &[(f32, f32)]| {
            let intervals: Vec<_> = intervals.iter().map(|&(from, to)| ImageStretch { from, to }).collect();
            stretches(&intervals, "stretch_x").map_err(|error| error.message)
        };
        assert_eq!(check(&[(0.0, 1.0), (1.0, 2.0)]).unwrap(), [(0.0, 1.0), (1.0, 2.0)]);
        let cases = [
            (&[(2.0, 1.0)][..], "stretch_x intervals must have a positive width"),
            (&[(0.0, 2.0), (1.0, 3.0)][..], "stretch_x intervals must increase and must not overlap"),
            (&[(0.0, f32::NAN)][..], "stretch_x intervals must be finite"),
        ];
        for (intervals, message) in cases {
            assert_eq!(check(intervals).unwrap_err(), message);
        }
    }

    #[test]
    fn bounds_stay_on_the_globe_and_in_order() {
        let point = |latitude, longitude| LatLng { latitude, longitude };
        assert!(bounds(LatLngBounds { southwest: point(-1.0, -1.0), northeast: point(1.0, 1.0) }).is_ok());
        let inverted = bounds(LatLngBounds { southwest: point(1.0, 1.0), northeast: point(-1.0, -1.0) });
        assert!(inverted.unwrap_err().message.contains("southwest must be less than or equal"));
    }

    #[test]
    fn transitions_round_trip_in_milliseconds_and_with_their_easing() {
        let easing = UnitBezier { x1: 0.1, y1: -0.5, x2: 0.25, y2: 1.5 };
        let options = StyleTransitionOptions {
            duration_ms: Some(250.0),
            delay_ms: Some(0.5),
            enable_placement_transitions: None,
            easing: Some(easing),
        };
        let read = from_transition_options(transition_options(options).unwrap());
        assert_eq!(
            (read.duration_ms, read.delay_ms, read.enable_placement_transitions),
            (Some(250.0), Some(0.5), Some(true))
        );
        assert_eq!(read.easing, Some(easing));
        let refused = [
            StyleTransitionOptions { easing: Some(UnitBezier { x1: -0.1, ..easing }), ..options },
            StyleTransitionOptions { easing: Some(UnitBezier { x2: 1.1, ..easing }), ..options },
            StyleTransitionOptions { easing: Some(UnitBezier { y1: f64::NAN, ..easing }), ..options },
            StyleTransitionOptions { duration_ms: Some(-1.0), ..options },
            StyleTransitionOptions { delay_ms: Some(f64::INFINITY), ..options },
            StyleTransitionOptions { duration_ms: Some(1e20), ..options },
        ];
        for options in refused {
            assert!(transition_options(options).is_err(), "{options:?}");
        }
    }

    #[test]
    fn geojson_options_refuse_malformed_cluster_properties_at_once() {
        let check = |properties: &str| {
            let options = GeoJsonSourceOptions {
                cluster_properties: Some(Json(properties.to_owned())),
                ..GeoJsonSourceOptions::default()
            };
            geojson_options(options, None, &Functions::with_builtins()).map_err(|error| error.message)
        };
        let parsed = check(r#"{"total":["+",["get","weight"]]}"#).unwrap();
        assert_eq!(parsed.cluster_properties.as_deref(), Some(r#"{"total":["+",["get","weight"]]}"#));
        assert!(check("[]").unwrap_err().contains("must contain a JSON object"));
        assert!(check(r#"{"total":5}"#).unwrap_err().contains("GeoJSON source options"));
        assert!(check(r#"{"total":NaN}"#).unwrap_err().contains("cluster_properties"));
        assert_eq!(check("").unwrap(), RuntimeGeoJsonOptions::default());
    }
}
