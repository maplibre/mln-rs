//! `query.h`: the features that a render session drew or loaded, and the
//! clusters of its clustered GeoJSON sources.

use std::sync::Arc;

use ::mln_runtime::{RenderSession, RenderedQueryGeometry, RenderedQueryOptions, SourceQueryOptions};
use mln_engine::geo::ScreenCoordinate;
use mln_style::expression::Functions;
use mln_style::filter::Filter;

use crate::abi::{self, Fields};
use crate::buffer::LentText;
use crate::completion::{self, CompletionValue, ErasedCompletionValue};
use crate::error::Error;
use crate::generated::abi::{KNOWN_RENDERED_FEATURE_QUERY_OPTION_FIELDS, KNOWN_SOURCE_FEATURE_QUERY_OPTION_FIELDS};
use crate::generated::types::{
    MLN_RENDERED_FEATURE_QUERY_OPTION_LAYER_IDS, MLN_RENDERED_QUERY_GEOMETRY_TYPE_BOX,
    MLN_RENDERED_QUERY_GEOMETRY_TYPE_LINE_STRING, MLN_RENDERED_QUERY_GEOMETRY_TYPE_POINT,
    MLN_SOURCE_FEATURE_QUERY_OPTION_SOURCE_LAYER_IDS, mln_buffer_view, mln_completion, mln_diagnostic,
    mln_render_session, mln_rendered_feature, mln_rendered_feature_query_options, mln_rendered_query_geometry,
    mln_screen_point, mln_source_feature, mln_source_feature_query_options, mln_status,
};
#[cfg(not(target_family = "wasm"))]
use crate::parse_thread;
use crate::{buffer, render_session};

fn point(point: mln_screen_point) -> ScreenCoordinate {
    ScreenCoordinate::new(point.x, point.y)
}

/// The runtime's form of a caller's query geometry. The runtime checks its
/// points.
///
/// # Safety
///
/// `geometry` is null or points to a readable struct of the size it
/// declares, whose line string points are valid.
#[inline(never)]
unsafe fn geometry(geometry: *const mln_rendered_query_geometry) -> Result<RenderedQueryGeometry, Error> {
    // SAFETY: the caller's contract.
    let geometry = unsafe { abi::read_sized(geometry) }?;
    // SAFETY: each arm reads the member that `type_` names.
    Ok(unsafe {
        match geometry.type_ {
            MLN_RENDERED_QUERY_GEOMETRY_TYPE_POINT => RenderedQueryGeometry::Point(point(geometry.data.point)),
            MLN_RENDERED_QUERY_GEOMETRY_TYPE_BOX => {
                let screen_box = geometry.data.box_;
                RenderedQueryGeometry::Box { min: point(screen_box.min), max: point(screen_box.max) }
            }
            MLN_RENDERED_QUERY_GEOMETRY_TYPE_LINE_STRING => {
                let line = geometry.data.line_string;
                if line.point_count == 0 {
                    return Err(crate::error::c_err!(InvalidArgument, "query line string must contain points"));
                }
                if line.points.is_null() {
                    return Err(crate::error::c_err!(InvalidArgument, "query line string points must not be null"));
                }
                // SAFETY: non-null, and the caller's contract.
                let points = core::slice::from_raw_parts(line.points, line.point_count);
                let mut out = Vec::with_capacity(points.len());
                for &p in points {
                    out.push(point(p));
                }
                RenderedQueryGeometry::LineString(out)
            }
            _ => return Err(crate::error::c_err!(InvalidArgument, "rendered query geometry type is invalid")),
        }
    })
}

/// The texts of `count` views at `views`, which `name` names.
///
/// # Safety
///
/// `views` is null or points to `count` readable views, each valid for
/// [`buffer::text`].
#[inline]
unsafe fn texts(views: *const mln_buffer_view, count: usize, name: &str) -> Result<Vec<String>, Error> {
    #[cfg(target_family = "wasm")]
    let _ = name;
    // SAFETY: the caller's contract.
    unsafe {
        texts_inner(
            views,
            count,
            #[cfg(not(target_family = "wasm"))]
            name,
        )
    }
}

#[inline(never)]
unsafe fn texts_inner(
    views: *const mln_buffer_view,
    count: usize,
    #[cfg(not(target_family = "wasm"))] name: &str,
) -> Result<Vec<String>, Error> {
    #[cfg(target_family = "wasm")]
    let name = "";
    if count == 0 {
        return Ok(Vec::new());
    }
    if views.is_null() {
        return Err(crate::error::c_fmt!(InvalidArgument, "{name} must not be null"));
    }
    // SAFETY: non-null, and the caller's contract.
    let views = unsafe { core::slice::from_raw_parts(views, count) };
    let mut out = Vec::with_capacity(views.len());
    for view in views {
        #[cfg(not(target_family = "wasm"))]
        if view.data.is_null() && view.size != 0 {
            return Err(crate::error::c_fmt!(InvalidArgument, "{name} has a view without bytes"));
        }
        // SAFETY: the caller's contract.
        out.push(unsafe { buffer::text(*view, name) }?.to_owned());
    }
    Ok(out)
}

/// The filter that a caller's JSON names, parsed against `functions` on the
/// parse thread, or none for an empty view.
///
/// # Safety
///
/// As for [`buffer::text`].
#[inline(never)]
unsafe fn filter(view: mln_buffer_view, functions: &Arc<Functions>) -> Result<Option<Filter>, Error> {
    // SAFETY: the caller's contract.
    let json = unsafe { buffer::text(view, "query filter") }?;
    if json.is_empty() {
        return Ok(None);
    }
    let parse = |json: &str, functions: &Arc<Functions>| {
        let document = mln_style::conversion::json_write::parse_borrowed(json)
            .map_err(|error| crate::error::c_fmt!(InvalidArgument, "query filter is not valid JSON: {error}"))?;
        let mut error = mln_style::conversion::Error::default();
        mln_style::filter::convert_filter(&mln_style::conversion::Convertible::from(&document), functions, &mut error)
            .map(Some)
            .ok_or_else(|| crate::error::c_fmt!(InvalidArgument, "query filter is invalid: {}", error.message))
    };
    #[cfg(target_family = "wasm")]
    {
        parse(json, functions)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let (json, functions) = (json.to_owned(), Arc::clone(functions));
        parse_thread::run(move || parse(&json, &functions))?
    }
}

/// The options that `options` names, its filter parsed against `functions`.
///
/// # Safety
///
/// `options` is null or points to a readable struct of the size it
/// declares, whose views are valid.
#[inline(never)]
unsafe fn rendered_options(
    options: *const mln_rendered_feature_query_options,
    functions: &Arc<Functions>,
) -> Result<RenderedQueryOptions, Error> {
    if options.is_null() {
        return Ok(RenderedQueryOptions::default());
    }
    // SAFETY: non-null, and the caller's contract.
    let options = unsafe { abi::read_sized(options) }?;
    let fields = Fields::new(
        options.fields,
        KNOWN_RENDERED_FEATURE_QUERY_OPTION_FIELDS,
        "mln_rendered_feature_query_options.fields",
    )?;
    let layer_ids = fields
        .get(MLN_RENDERED_FEATURE_QUERY_OPTION_LAYER_IDS, ())
        // SAFETY: the caller's contract.
        .map(|()| unsafe { texts(options.layer_ids, options.layer_id_count, "query layer IDs") })
        .transpose()?;
    // SAFETY: the caller's contract.
    let filter = unsafe { filter(options.filter, functions) }?;
    Ok(RenderedQueryOptions::new(layer_ids, filter))
}

/// The options that `options` names, its filter parsed against `functions`.
///
/// # Safety
///
/// `options` is null or points to a readable struct of the size it
/// declares, whose views are valid.
#[inline(never)]
unsafe fn source_options(
    options: *const mln_source_feature_query_options,
    functions: &Arc<Functions>,
) -> Result<SourceQueryOptions, Error> {
    if options.is_null() {
        return Ok(SourceQueryOptions::default());
    }
    // SAFETY: non-null, and the caller's contract.
    let options = unsafe { abi::read_sized(options) }?;
    let fields = Fields::new(
        options.fields,
        KNOWN_SOURCE_FEATURE_QUERY_OPTION_FIELDS,
        "mln_source_feature_query_options.fields",
    )?;
    let source_layers = fields
        .get(MLN_SOURCE_FEATURE_QUERY_OPTION_SOURCE_LAYER_IDS, ())
        // SAFETY: the caller's contract.
        .map(|()| unsafe { texts(options.source_layer_ids, options.source_layer_id_count, "query source layer IDs") })
        .transpose()?;
    // SAFETY: the caller's contract.
    let filter = unsafe { filter(options.filter, functions) }?;
    Ok(SourceQueryOptions::new(source_layers, filter))
}

/// A source ID that a query names, which must not be empty.
///
/// # Safety
///
/// As for [`buffer::text`].
#[inline]
unsafe fn source_id(view: mln_buffer_view) -> Result<String, Error> {
    // SAFETY: the caller's contract.
    unsafe { crate::style::required_text(view, "source_id") }
}

fn feature_json(feature: &mln_engine::tile::feature::Feature) -> LentText {
    LentText::new(&mln_style::conversion::json_write::feature_to_geojson_string(&feature.to_geojson_feature()))
}

/// The texts of rendered features, which their result lends.
struct RenderedFeatures(Vec<[LentText; 5]>);

impl RenderedFeatures {
    #[inline(never)]
    fn new(features: &[mln_engine::tile::feature::Feature]) -> Self {
        let mut out = Vec::with_capacity(features.len());
        for feature in features {
            let state = if feature.state.is_empty() {
                LentText::default()
            } else {
                let state = mln_style::feature::Value::Object(feature.state.clone());
                LentText::new(&mln_style::conversion::json_write::value_to_string(&state))
            };
            out.push([
                feature_json(feature),
                LentText::new(&feature.layer),
                LentText::new(&feature.source),
                LentText::new(&feature.source_layer),
                state,
            ]);
        }
        Self(out)
    }
}

impl CompletionValue for RenderedFeatures {
    type Item = mln_rendered_feature;

    fn lend<R>(&self, f: impl FnOnce(&[mln_rendered_feature]) -> R) -> R {
        let mut items = Vec::with_capacity(self.0.len());
        for [feature, layer_id, source_id, source_layer_id, state] in &self.0 {
            items.push(mln_rendered_feature {
                feature: feature.view(),
                layer_id: layer_id.view(),
                source_id: source_id.view(),
                source_layer_id: source_layer_id.view(),
                state: state.view(),
            });
        }
        f(&items)
    }
}

/// The texts of source features, which their result lends.
struct SourceFeatures(Vec<[LentText; 2]>);

impl CompletionValue for SourceFeatures {
    type Item = mln_source_feature;

    fn lend<R>(&self, f: impl FnOnce(&[mln_source_feature]) -> R) -> R {
        let mut items = Vec::with_capacity(self.0.len());
        for [feature, source_layer_id] in &self.0 {
            items.push(mln_source_feature { feature: feature.view(), source_layer_id: source_layer_id.view() });
        }
        f(&items)
    }
}

#[inline(never)]
fn convert_rendered_features(boxed: completion::BoxedAny) -> Result<Option<Box<dyn ErasedCompletionValue>>, Error> {
    completion::downcast_as::<Vec<mln_engine::tile::feature::Feature>, _>(boxed, |features| {
        RenderedFeatures::new(&features)
    })
}

#[inline(never)]
fn convert_source_features(boxed: completion::BoxedAny) -> Result<Option<Box<dyn ErasedCompletionValue>>, Error> {
    completion::downcast_as::<Vec<mln_engine::tile::feature::Feature>, _>(boxed, |features| {
        let mut out = Vec::with_capacity(features.len());
        for feature in &features {
            out.push([feature_json(feature), LentText::new(&feature.source_layer)]);
        }
        SourceFeatures(out)
    })
}

fn feature_collection(features: &[mln_style::feature::Feature<f64>]) -> LentText {
    LentText::new(&mln_style::conversion::json_write::features_to_geojson_collection_string(features))
}

#[inline(never)]
fn convert_feature_collection(boxed: completion::BoxedAny) -> Result<Option<Box<dyn ErasedCompletionValue>>, Error> {
    completion::downcast_as::<Vec<mln_style::feature::Feature<f64>>, _>(boxed, |features| feature_collection(&features))
}

/// `mln_render_session_query_rendered_features()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_query_rendered_features(
    session: mln_render_session,
    geometry: *const mln_rendered_query_geometry,
    options: *const mln_rendered_feature_query_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let functions = Arc::clone(render_session::resolve(session)?.map.registry().functions());
        // SAFETY: the caller's contract.
        let (geometry, options) = unsafe { (self::geometry(geometry)?, rendered_options(options, &functions)?) };
        // SAFETY: the caller's contract.
        unsafe {
            render_session::operation(
                session,
                completion,
                |session| session.query_rendered_features(geometry, options),
                convert_rendered_features,
            )
        }
    })
}

/// `mln_render_session_query_source_features()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_query_source_features(
    session: mln_render_session,
    source_id: mln_buffer_view,
    options: *const mln_source_feature_query_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let functions = Arc::clone(render_session::resolve(session)?.map.registry().functions());
        // SAFETY: the caller's contract.
        let (source_id, options) = unsafe { (self::source_id(source_id)?, source_options(options, &functions)?) };
        // SAFETY: the caller's contract.
        unsafe {
            render_session::operation(
                session,
                completion,
                |session| session.query_source_features(source_id, options),
                convert_source_features,
            )
        }
    })
}

/// `mln_render_session_get_cluster_children()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_get_cluster_children(
    session: mln_render_session,
    source_id: mln_buffer_view,
    cluster_id: u32,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let source_id = unsafe { self::source_id(source_id) }?;
        // SAFETY: the caller's contract.
        unsafe {
            render_session::operation(
                session,
                completion,
                |session| session.cluster_children(source_id, cluster_id),
                convert_feature_collection,
            )
        }
    })
}

/// `mln_render_session_get_cluster_leaves()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_get_cluster_leaves(
    session: mln_render_session,
    source_id: mln_buffer_view,
    cluster_id: u32,
    limit: u32,
    offset: u32,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let source_id = unsafe { self::source_id(source_id) }?;
        // SAFETY: the caller's contract.
        unsafe {
            render_session::operation(
                session,
                completion,
                |session| session.cluster_leaves(source_id, cluster_id, limit, offset),
                convert_feature_collection,
            )
        }
    })
}

/// `mln_render_session_get_cluster_expansion_zoom()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_get_cluster_expansion_zoom(
    session: mln_render_session,
    source_id: mln_buffer_view,
    cluster_id: u32,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let source_id = unsafe { self::source_id(source_id) }?;
        // SAFETY: the caller's contract.
        unsafe {
            render_session::operation(
                session,
                completion,
                |session: &RenderSession| session.cluster_expansion_zoom(source_id, cluster_id),
                |boxed| completion::downcast_as::<u8, _>(boxed, u32::from),
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::types::{
        MLN_STATUS_INVALID_ARGUMENT, mln_rendered_query_geometry_data, mln_screen_box, mln_screen_line_string,
    };

    fn view(text: &'static str) -> mln_buffer_view {
        mln_buffer_view { data: text.as_ptr().cast(), size: text.len() }
    }

    fn query_geometry(kind: u32, data: mln_rendered_query_geometry_data) -> mln_rendered_query_geometry {
        mln_rendered_query_geometry { size: size_of::<mln_rendered_query_geometry>() as u32, type_: kind, data }
    }

    fn message(result: Result<impl Sized, Error>) -> String {
        let error = result.err().unwrap();
        assert_eq!(error.status(), MLN_STATUS_INVALID_ARGUMENT);
        error.message().to_owned()
    }

    #[test]
    fn cluster_feature_collections_have_no_bounding_box() {
        let json = |features: &[mln_style::feature::Feature<f64>]| {
            let collection = feature_collection(features);
            // SAFETY: the view of a live `LentText`.
            unsafe { buffer::text(collection.view(), "collection") }.unwrap().to_owned()
        };
        assert_eq!(json(&[]), r#"{"type":"FeatureCollection","features":[]}"#);
        let point = mln_style::feature::Feature {
            geometry: Some(geo_types::Geometry::Point(geo_types::Point::new(1.0, 2.0))),
            ..mln_style::feature::Feature::default()
        };
        assert_eq!(
            json(&[point]),
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[1.0,2.0]},"properties":{}}]}"#
        );
    }

    #[test]
    fn geometries_become_the_runtimes() {
        let min = mln_screen_point { x: 1.0, y: 2.0 };
        let max = mln_screen_point { x: 3.0, y: 4.0 };
        let points = [min, max];
        // SAFETY: local geometries, whose points outlive the calls.
        unsafe {
            let screen_box = query_geometry(
                MLN_RENDERED_QUERY_GEOMETRY_TYPE_BOX,
                mln_rendered_query_geometry_data { box_: mln_screen_box { min, max } },
            );
            assert_eq!(
                geometry(&raw const screen_box).unwrap(),
                RenderedQueryGeometry::Box { min: point(min), max: point(max) }
            );
            let line = query_geometry(
                MLN_RENDERED_QUERY_GEOMETRY_TYPE_LINE_STRING,
                mln_rendered_query_geometry_data {
                    line_string: mln_screen_line_string { points: points.as_ptr(), point_count: 2 },
                },
            );
            assert_eq!(
                geometry(&raw const line).unwrap(),
                RenderedQueryGeometry::LineString(vec![point(min), point(max)])
            );
            let empty = query_geometry(
                MLN_RENDERED_QUERY_GEOMETRY_TYPE_LINE_STRING,
                mln_rendered_query_geometry_data {
                    line_string: mln_screen_line_string { points: points.as_ptr(), point_count: 0 },
                },
            );
            assert!(message(geometry(&raw const empty)).contains("must contain points"));
            let unknown = query_geometry(9, mln_rendered_query_geometry_data { point: min });
            assert!(message(geometry(&raw const unknown)).contains("geometry type is invalid"));
        }
    }

    #[test]
    fn options_name_layers_and_parse_filters() {
        let layers = [view("circles")];
        let mut options = mln_rendered_feature_query_options {
            size: size_of::<mln_rendered_feature_query_options>() as u32,
            fields: MLN_RENDERED_FEATURE_QUERY_OPTION_LAYER_IDS,
            layer_ids: layers.as_ptr(),
            layer_id_count: 1,
            filter: view(r#"["==",["get","kind"],"a"]"#),
        };
        let functions = Functions::with_builtins();
        // SAFETY: local options, whose views outlive the calls.
        unsafe {
            let parsed = rendered_options(&raw const options, &functions).unwrap();
            assert_eq!(parsed.layer_ids, Some(vec!["circles".to_owned()]));
            assert!(parsed.filter.is_some());
            options.filter = view("");
            assert!(rendered_options(&raw const options, &functions).unwrap().filter.is_none());
            options.filter = view(r#"["=="#);
            assert!(message(rendered_options(&raw const options, &functions)).contains("query filter"));
            options.filter = view("");
            options.layer_ids = core::ptr::null();
            message(rendered_options(&raw const options, &functions));
            let no_bytes = [mln_buffer_view { data: core::ptr::null(), size: 1 }];
            options.layer_ids = no_bytes.as_ptr();
            message(rendered_options(&raw const options, &functions));
            assert!(rendered_options(core::ptr::null(), &functions).unwrap().layer_ids.is_none());
            assert_eq!(message(source_id(view(""))), "source_id must not be empty");
        }
    }
}
