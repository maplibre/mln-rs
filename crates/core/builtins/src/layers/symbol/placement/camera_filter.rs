//! The part of a symbol layer's filter that reads the camera
//! ([`Filter::camera_expression`]), which placement evaluates on the
//! features of a bucket's symbols in the view it places in. Layout evaluated
//! the rest when it built the bucket.
//!
//! [`Filter::camera_expression`]: mln_style::filter::Filter::camera_expression

use std::cell::Cell;

use mln_engine::camera::View;
use mln_engine::tile::TileLayer;
use mln_style::expression::{Dependency, EvaluationContext, Expr};

use super::BucketPlacementData;
use crate::layers::symbol::bucket::SymbolBucket;

/// Which of a bucket's symbols pass the part of their layers' filter that
/// reads the camera.
pub(crate) enum CameraFilterPass<'a> {
    /// Every symbol passes, or none does: the filter doesn't read the
    /// camera, or doesn't read the feature where it does.
    All(bool),
    /// Each symbol passes where its feature does.
    Features(Box<FeatureFilter<'a>>),
}

/// The part of a filter that reads both the camera and the feature.
pub(crate) struct FeatureFilter<'a> {
    expression: &'a Expr,
    /// The source layer the symbols' features are in.
    layer: TileLayer<'a>,
    /// What the expression evaluates with apart from the feature.
    context: EvaluationContext<'a>,
    /// The feature last evaluated and whether it passed: the symbols of a
    /// feature, such as along a line, come one after another.
    last: Cell<Option<(usize, bool)>>,
}

impl<'a> CameraFilterPass<'a> {
    /// The pass of `bucket`'s symbols, of `data`'s tile, seen from `view`.
    /// As in layout, the filter evaluates at the tile's zoom.
    pub(crate) fn new(bucket: &'a SymbolBucket, data: &'a BucketPlacementData, view: &'a View) -> Self {
        let Some(filter) = &bucket.camera_filter else {
            return CameraFilterPass::All(true);
        };
        let Some(expression) = filter.filter.camera_expression() else {
            return CameraFilterPass::All(true);
        };
        let tile_id = &data.tile.overscaled_id;
        let context = EvaluationContext::new(f64::from(tile_id.overscaled_z))
            .with_canonical_tile_id(Some(&tile_id.canonical))
            .with_world(Some(view.world()))
            .with_global_state(filter.global_state.as_deref())
            .with_camera(Some(view.camera_context()));
        if !expression.has(Dependency::FEATURE) {
            return CameraFilterPass::All(expression.eval_bool(&context).unwrap_or(false));
        }
        // The layout that built the bucket read the layer from this data.
        let layer =
            data.feature_index.as_ref().and_then(|index| index.data()).map(|data| data.layer(&filter.source_layer));
        match layer {
            Some(Ok(Some(layer))) => CameraFilterPass::Features(Box::new(FeatureFilter {
                expression,
                layer,
                context,
                last: Cell::new(None),
            })),
            _ => CameraFilterPass::All(false),
        }
    }

    /// Whether the symbols of the feature at `index` of the source layer
    /// pass. A feature that can't be read doesn't.
    #[inline]
    pub(crate) fn passes(&self, index: usize) -> bool {
        let filter = match self {
            CameraFilterPass::All(passes) => return *passes,
            CameraFilterPass::Features(filter) => filter,
        };
        if let Some((last, passes)) = filter.last.get()
            && last == index
        {
            return passes;
        }
        let passes = filter.layer.feature(index).is_ok_and(|feature| {
            let context = EvaluationContext { feature: Some(&feature), ..filter.context };
            filter.expression.eval_bool(&context).unwrap_or(false)
        });
        filter.last.set(Some((index, passes)));
        passes
    }
}
