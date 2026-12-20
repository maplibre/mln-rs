//! [`mln_plugin::FeatureTransform`] implementation for `org.maplibre.mlnrs.plugin.clip`.

use std::cell::Cell;
use std::sync::Arc;

use mln_plugin::{
    EmptyAux, Error, FeatureTransform, FeatureTransformBuilder, FeatureTransformCx, FeatureType, PointI16, Result,
    StyleView, TransformAux, TransformPlan,
};

use crate::geometry::{ClipMask, ClipOutcome, bbox_from_i16, bboxes_overlap};
use crate::members::{CLIP_LAYERS_MEMBER, CLIP_MODE_MEMBER, ClipLayers, ClipMode, LAYER_TYPE};

/// Bounded number of tile-scoped [`ClipMask`]s retained per worker thread so
/// distinct target `source-layer`s laid out for the same tile reuse the unioned
/// mask without re-decoding auxiliary features or re-running `i_overlay`.
const MASK_CACHE_CAPACITY: usize = 8;

thread_local! {
    static MASK_CACHE: Cell<Vec<(u64, Arc<ClipMask>)>> = const { Cell::new(Vec::new()) };
}

fn lookup_cached_mask(key: u64) -> Option<Arc<ClipMask>> {
    if key == 0 {
        return None;
    }
    MASK_CACHE
        .try_with(|cell| {
            let mut cache = cell.take();
            let result = cache.iter().position(|(k, _)| *k == key).and_then(|pos| {
                let last = cache.len() - 1;
                if pos != last {
                    let entry = cache.remove(pos);
                    cache.push(entry);
                }
                cache.last().map(|(_, mask)| Arc::clone(mask))
            });
            cell.set(cache);
            result
        })
        .ok()
        .flatten()
}

fn store_cached_mask(key: u64, mask: Arc<ClipMask>) {
    if key == 0 {
        return;
    }
    let _ = MASK_CACHE.try_with(|cell| {
        let mut cache = cell.take();
        if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
            cache.remove(pos);
        } else if cache.len() >= MASK_CACHE_CAPACITY {
            cache.remove(0);
        }
        cache.push((key, mask));
        cell.set(cache);
    });
}

fn build_mask_from_aux(cx: &mut FeatureTransformCx<'_>) -> Result<Arc<ClipMask>> {
    let aux_count = cx.aux_feature_count();
    let mut aux_rings: Vec<Vec<PointI16>> = Vec::new();
    for i in 0..aux_count {
        let info = cx.load_aux_feature(i)?;
        if info.feature_type != FeatureType::Polygon {
            continue;
        }
        for ring_idx in 0..info.ring_count {
            if let Some(ring) = cx.aux_feature_ring(ring_idx)
                && ring.len() >= 3
            {
                aux_rings.push(ring.into_owned());
            }
        }
    }
    Ok(Arc::new(ClipMask::from_rings(&aux_rings)))
}

/// Feature transform that clips target layers' features against visible
/// `org.maplibre.mlnrs.plugin.clip` layers in the style.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClipTransform;

impl FeatureTransform for ClipTransform {
    fn name(&self) -> &'static str {
        LAYER_TYPE
    }

    fn plan(&self, style: &StyleView<'_>, plan: &mut TransformPlan<'_>) {
        for i in 0..style.layer_count() {
            if style.layer_type(i) != Some(LAYER_TYPE) || !style.layer_visible(i) {
                continue;
            }
            let Some(clip_layer_id) = style.layer_id(i) else { continue };
            let Some(targets) = style.layer_member::<ClipLayers>(i, CLIP_LAYERS_MEMBER) else { continue };
            let mode = style.layer_member::<ClipMode>(i, CLIP_MODE_MEMBER).copied().unwrap_or(ClipMode::Exclude);
            let empty_aux = match mode {
                ClipMode::Exclude => EmptyAux::PassThrough,
                ClipMode::Include => EmptyAux::Run,
            };
            let config = [mode as u8];
            for target_id in &targets.0 {
                let _ = plan.attach(target_id, TransformAux::Layer(clip_layer_id), &config, empty_aux);
            }
        }
    }

    fn transform(&self, cx: &mut FeatureTransformCx<'_>, out: &mut FeatureTransformBuilder<'_>) -> Result<()> {
        let mode = match cx.config().first().copied() {
            Some(byte) => {
                ClipMode::from_byte(byte).ok_or_else(|| Error::invalid_argument("invalid clip mode config byte"))?
            }
            None => ClipMode::Exclude,
        };

        let feature_count = cx.feature_count();
        if cx.aux_feature_count() == 0 {
            if mode == ClipMode::Include {
                for idx in 0..feature_count {
                    out.drop_feature(idx)?;
                }
            }
            return Ok(());
        }

        let cache_key = cx.aux_cache_key();
        let mask = if let Some(cached) = lookup_cached_mask(cache_key) {
            cached
        } else {
            let built = build_mask_from_aux(cx)?;
            store_cached_mask(cache_key, Arc::clone(&built));
            built
        };

        let Some(mask_bbox) = mask.union_bbox() else {
            if mode == ClipMode::Include {
                for idx in 0..feature_count {
                    out.drop_feature(idx)?;
                }
            }
            return Ok(());
        };

        let mut rings: Vec<Vec<PointI16>> = Vec::new();
        for idx in 0..feature_count {
            let info = cx.load_feature(idx)?;
            if info.feature_type == FeatureType::Unknown || info.ring_count == 0 {
                continue;
            }
            let Some(bounds) = info.bounds else {
                continue;
            };
            if !bboxes_overlap(bbox_from_i16(bounds), mask_bbox) {
                if mode == ClipMode::Include {
                    out.drop_feature(idx)?;
                }
                continue;
            }

            rings.clear();
            rings.reserve(info.ring_count);
            for ring_idx in 0..info.ring_count {
                if let Some(ring) = cx.feature_ring(ring_idx) {
                    rings.push(ring.into_owned());
                }
            }

            let outcome = match info.feature_type {
                FeatureType::Polygon => mask.clip_polygons(&rings, mode),
                FeatureType::LineString => mask.clip_lines(&rings, mode),
                FeatureType::Point => mask.clip_points(&rings, mode),
                FeatureType::Unknown => ClipOutcome::Unchanged,
            };

            match outcome {
                ClipOutcome::Unchanged => {}
                ClipOutcome::Dropped => out.drop_feature(idx)?,
                ClipOutcome::Replaced(new_rings) => {
                    let slices: Vec<&[PointI16]> = new_rings.iter().map(Vec::as_slice).collect();
                    out.replace_geometry(idx, info.feature_type, &slices)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use mln_plugin::backend::{FeatureTransformBuilderBackend, FeatureTransformCxBackend};
    use mln_plugin::{TileId, TransformFeatureInfo};

    use super::*;

    struct FakeCx {
        config: Vec<u8>,
        aux_cache_key: u64,
        aux_rings: Vec<Vec<PointI16>>,
        target_rings: Vec<Vec<PointI16>>,
        aux_loads: usize,
        loaded_target: bool,
        loaded_aux: bool,
    }

    impl FeatureTransformCxBackend for FakeCx {
        fn tile_id(&self) -> TileId {
            TileId::from_canonical(14, 0, 0)
        }

        fn zoom(&self) -> f64 {
            14.0
        }

        fn config(&self) -> &[u8] {
            &self.config
        }

        fn feature_count(&self) -> usize {
            usize::from(!self.target_rings.is_empty())
        }

        fn load_feature(&mut self, index: usize) -> Result<TransformFeatureInfo> {
            self.loaded_target = true;
            Ok(TransformFeatureInfo {
                feature_index: index,
                feature_type: FeatureType::Polygon,
                ring_count: self.target_rings.len(),
                id: None,
                bounds: Some([0, 0, 200, 200]),
            })
        }

        fn feature_ring(&self, ring_index: usize) -> Option<Cow<'_, [PointI16]>> {
            self.loaded_target.then(|| self.target_rings.get(ring_index).map(|r| Cow::Borrowed(r.as_slice()))).flatten()
        }

        fn aux_feature_count(&self) -> usize {
            usize::from(!self.aux_rings.is_empty())
        }

        fn aux_cache_key(&self) -> u64 {
            self.aux_cache_key
        }

        fn load_aux_feature(&mut self, index: usize) -> Result<TransformFeatureInfo> {
            self.aux_loads += 1;
            self.loaded_aux = true;
            Ok(TransformFeatureInfo {
                feature_index: index,
                feature_type: FeatureType::Polygon,
                ring_count: self.aux_rings.len(),
                id: None,
                bounds: Some([0, 0, 200, 200]),
            })
        }

        fn aux_feature_ring(&self, ring_index: usize) -> Option<Cow<'_, [PointI16]>> {
            self.loaded_aux.then(|| self.aux_rings.get(ring_index).map(|r| Cow::Borrowed(r.as_slice()))).flatten()
        }
    }

    #[derive(Default)]
    struct FakeOut {
        dropped: Vec<usize>,
        replaced: Vec<usize>,
    }

    impl FeatureTransformBuilderBackend for FakeOut {
        fn drop_feature(&mut self, index: usize) -> Result<()> {
            self.dropped.push(index);
            Ok(())
        }

        fn replace_geometry(&mut self, index: usize, _feature_type: FeatureType, _rings: &[&[PointI16]]) -> Result<()> {
            self.replaced.push(index);
            Ok(())
        }
    }

    fn rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<PointI16> {
        vec![
            PointI16::new(x0, y0),
            PointI16::new(x1, y0),
            PointI16::new(x1, y1),
            PointI16::new(x0, y1),
            PointI16::new(x0, y0),
        ]
    }

    #[test]
    fn reuses_cached_clip_mask_across_source_layers_sharing_aux_cache_key() {
        let key = 0x51a0_0001_u64;
        let clip_ring = rect(0, 0, 150, 150);
        let target_ring = rect(20, 20, 100, 100);

        let mut cx1 = FakeCx {
            config: vec![ClipMode::Exclude as u8],
            aux_cache_key: key,
            aux_rings: vec![clip_ring.clone()],
            target_rings: vec![target_ring.clone()],
            aux_loads: 0,
            loaded_target: false,
            loaded_aux: false,
        };
        let mut out1 = FakeOut::default();
        ClipTransform
            .transform(
                &mut FeatureTransformCx::from_backend(&mut cx1),
                &mut FeatureTransformBuilder::from_backend(&mut out1),
            )
            .expect("first transform");
        assert_eq!(cx1.aux_loads, 1);
        assert_eq!(out1.dropped, vec![0]);

        // Second source layer in the same tile reuses the cached ClipMask
        // without loading any auxiliary features again.
        let mut cx2 = FakeCx {
            config: vec![ClipMode::Exclude as u8],
            aux_cache_key: key,
            aux_rings: vec![clip_ring],
            target_rings: vec![target_ring.clone()],
            aux_loads: 0,
            loaded_target: false,
            loaded_aux: false,
        };
        let mut out2 = FakeOut::default();
        ClipTransform
            .transform(
                &mut FeatureTransformCx::from_backend(&mut cx2),
                &mut FeatureTransformBuilder::from_backend(&mut out2),
            )
            .expect("second transform");
        assert_eq!(cx2.aux_loads, 0, "second source layer must reuse cached ClipMask");
        assert_eq!(out2.dropped, vec![0]);

        // A new aux_cache_key (e.g. updated GeoJSON clip source) rebuilds the mask.
        let mut cx3 = FakeCx {
            config: vec![ClipMode::Exclude as u8],
            aux_cache_key: key + 1,
            aux_rings: vec![rect(500, 500, 600, 600)],
            target_rings: vec![target_ring],
            aux_loads: 0,
            loaded_target: false,
            loaded_aux: false,
        };
        let mut out3 = FakeOut::default();
        ClipTransform
            .transform(
                &mut FeatureTransformCx::from_backend(&mut cx3),
                &mut FeatureTransformBuilder::from_backend(&mut out3),
            )
            .expect("third transform");
        assert_eq!(cx3.aux_loads, 1);
        assert_eq!(out3.dropped, Vec::<usize>::new());
        assert_eq!(out3.replaced, Vec::<usize>::new());
    }
}
