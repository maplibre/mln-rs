use std::sync::Arc;

#[cfg(not(target_family = "wasm"))]
use geojson::GeoJson;

#[cfg(not(target_family = "wasm"))]
use super::Converter;
use super::geojson_options::convert_geojson_options;
use super::{Convertible, Error};
use crate::expression::Functions;
use crate::source::SourceData;
use crate::sources::geojson::{GeoJSONOptions, GeoJsonSourceOptions, GeoJsonSourceType};
use crate::sources::image::{ImageSourceOptions, ImageSourceType};

/// A GeoJSON source's data from its style JSON: its options, and its
/// GeoJSON or the URL it loads it from.
pub(crate) fn convert_geojson_source(
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<SourceData<GeoJsonSourceType>> {
    let Some(data_value) = value.object_member("data") else {
        error.set(crate::error::diag_str!("invalid source", "GeoJSON source must have a data value"));
        return None;
    };

    let mut options = GeoJSONOptions::default_options();
    if let Some(converted) = convert_geojson_options(value, functions, error) {
        options = Arc::new(converted);
    }

    let mut options = GeoJsonSourceOptions::new(options);

    if data_value.is_object() {
        // GeoJSON that doesn't convert fails the source as it loads, not
        // the style.
        let mut geojson_error = Error::default();
        #[cfg(not(target_family = "wasm"))]
        let geojson = GeoJson::convert(&data_value, &mut geojson_error).ok_or_else(|| geojson_error.into_message());
        #[cfg(target_family = "wasm")]
        let geojson = data_value.to_parsed_geojson(&mut geojson_error).ok_or_else(|| geojson_error.into_message());
        options.inline = Some(Arc::new(geojson));
        Some(SourceData::new(options))
    } else if let Some(url) = data_value.to_string() {
        options.url = Some(url);
        Some(SourceData::new(options))
    } else {
        error.set(crate::error::diag_str!("invalid source", "GeoJSON data must be a URL or an object"));
        None
    }
}

/// An image source's data from its style JSON.
pub(crate) fn convert_image_source(value: &Convertible<'_>, error: &mut Error) -> Option<SourceData<ImageSourceType>> {
    // A source without a url starts empty, until it gets an image or a url.
    let url_string = match value.object_member("url") {
        Some(url_value) => {
            let Some(url_string) = url_value.to_string() else {
                error.set(crate::error::diag_str!("invalid source", "Image url must be a URL string"));
                return None;
            };
            Some(url_string)
        }
        None => None,
    };

    let Some(coordinates_value) = value.object_member("coordinates") else {
        error.set(crate::error::diag_str!("invalid source", "Image source must have a coordinates values"));
        return None;
    };

    if !coordinates_value.is_array() || coordinates_value.array_length() != 4 {
        error.set(crate::error::diag_str!(
            "invalid source",
            "Image coordinates must be an array of four longitude latitude pairs"
        ));
        return None;
    }

    let mut coordinates = [crate::geo::LatLng::default(); 4];
    for (i, coordinate) in coordinates.iter_mut().enumerate() {
        let lat_lng = super::convert::<crate::geo::LatLng>(&coordinates_value.array_member(i), error)?;
        *coordinate = lat_lng;
    }
    Some(SourceData::new(ImageSourceOptions { url: url_string, coordinates }))
}
