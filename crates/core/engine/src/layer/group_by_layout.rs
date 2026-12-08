// Groups keep the order their first layer appears in. Groups are
// independent (one bucket each); only the feature index's sort indices, used
// by queries, follow the group order. Filters key the groups by their
// expressions, so layers with equal filters share a bucket whether or not
// they share the filter.

use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::Arc;

#[cfg(not(target_family = "wasm"))]
use mln_style::hash::HashMap;
use mln_style::hash::RandomState;
use mln_style::layer::ErasedLayerStyle;

use crate::layer::layer_type::ErasedEvaluatedLayer;

pub(crate) struct LayoutGroupKey {
    style: Arc<dyn ErasedLayerStyle>,
    /// A hash of the comparable base fields: keys that are equal hash alike.
    hash: u64,
}

impl PartialEq for LayoutGroupKey {
    fn eq(&self, other: &Self) -> bool {
        if self.style.info().name != other.style.info().name {
            return false;
        }
        let (a, b) = (self.style.base(), other.style.base());
        if a.min_zoom != b.min_zoom
            || a.max_zoom != b.max_zoom
            || a.visibility != b.visibility
            || a.source != b.source
            || a.source_layer != b.source_layer
        {
            return false;
        }
        let same_filter = match (&a.filter.expression, &b.filter.expression) {
            (None, None) => true,
            (Some(ea), Some(eb)) => Arc::ptr_eq(ea, eb) || **ea == **eb,
            _ => false,
        };
        if !same_filter {
            return false;
        }
        // A layout difference can hold one way only, as a change that lays
        // a layer out again; layers share a layout only where it holds
        // neither way.
        !self.style.layout_difference(&*other.style) && !other.style.layout_difference(&*self.style)
    }
}

#[cfg_attr(
    target_family = "wasm",
    expect(clippy::trivially_copy_pass_by_ref, reason = "RandomState is !Copy on native")
)]
fn create_group_key(hasher_builder: &RandomState, style: &Arc<dyn ErasedLayerStyle>) -> LayoutGroupKey {
    // 0.0 == -0.0.
    let zoom_bits = |zoom: f64| if zoom == 0.0 { 0 } else { zoom.to_bits() };
    let base = style.base();
    let mut state = hasher_builder.build_hasher();
    style.info().name.hash(&mut state);
    base.source.hash(&mut state);
    base.source_layer.hash(&mut state);
    zoom_bits(base.min_zoom).hash(&mut state);
    zoom_bits(base.max_zoom).hash(&mut state);
    base.visibility.hash(&mut state);
    base.filter.expression_hash().hash(&mut state);
    LayoutGroupKey { style: Arc::clone(style), hash: state.finish() }
}

/// A group's layers, which share a bucket.
pub(crate) type LayerGroup = Arc<[Arc<dyn ErasedEvaluatedLayer>]>;

/// The groups with their keys, in first-appearance order.
pub(crate) type GroupMap = Vec<(LayoutGroupKey, Vec<Arc<dyn ErasedEvaluatedLayer>>)>;

/// Groups `layers` by their layout keys. A layer joins the first group, in
/// group order, whose key equals its own; only groups whose keys hash alike
/// are compared.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn group_layers(layers: &[Arc<dyn ErasedEvaluatedLayer>]) -> GroupMap {
    let hasher_builder = RandomState::default();
    let mut group_map: GroupMap = Vec::with_capacity(layers.len());
    #[cfg(target_family = "wasm")]
    {
        for layer in layers {
            let key = create_group_key(&hasher_builder, &layer.shared_style());
            if let Some((_, group)) = group_map.iter_mut().find(|(k, _)| k.hash == key.hash && *k == key) {
                group.push(Arc::clone(layer));
            } else {
                group_map.push((key, vec![Arc::clone(layer)]));
            }
        }
        group_map
    }
    #[cfg(not(target_family = "wasm"))]
    {
        // The first group with each key hash, and for each group the next
        // group with its key's hash.
        let mut first: HashMap<u64, usize> = HashMap::with_capacity_and_hasher(layers.len(), RandomState::default());
        let mut next: Vec<Option<usize>> = Vec::with_capacity(layers.len());

        for layer in layers {
            let key = create_group_key(&hasher_builder, &layer.shared_style());
            let mut candidate = first.get(&key.hash).copied();
            let mut last = None;
            while let Some(index) = candidate
                && key != group_map[index].0
            {
                last = Some(index);
                candidate = next[index];
            }
            if let Some(index) = candidate {
                group_map[index].1.push(Arc::clone(layer));
            } else {
                let index = group_map.len();
                match last {
                    Some(last) => next[last] = Some(index),
                    None => {
                        first.insert(key.hash, index);
                    }
                }
                next.push(None);
                group_map.push((key, vec![Arc::clone(layer)]));
            }
        }
        group_map
    }
}

#[cfg(test)]
mod tests {
    use mln_style::conversion::{Convertible, Error};
    use mln_style::expression::Functions;
    use mln_style::filter::{Filter, convert_filter};
    use mln_style::layer::{Layer, LayerStyle};

    use super::*;
    use crate::layer::layer_type::{EvaluatedLayer, entry};
    use crate::layer::render_layer::Layer as LayerType;
    use crate::tests::types::layers::{TestFeatures, TestRaster};

    /// A filter of its own, which shares no expression with another.
    fn filter(json: &str) -> Filter {
        let json: serde_json::Value = serde_json::from_str(json).unwrap();
        convert_filter(&Convertible::from(&json), &Functions::with_builtins(), &mut Error::default()).expect("filter")
    }

    /// A `T` layer `id` of `source_layer` in "source".
    fn layer<T: LayerType>(id: &str, source_layer: &str, filter: Option<&Filter>) -> Arc<dyn ErasedEvaluatedLayer> {
        use mln_style::layer::StyleLayerType as _;
        let mut layer = Layer::new(crate::tests::registry().style(), T::Style::INFO.name, id, "source").unwrap();
        layer.set_source_layer(source_layer);
        if let Some(filter) = filter {
            layer.set_filter(filter);
        }
        Arc::new(EvaluatedLayer::<T::Style>::new(LayerStyle::recover(layer.style()).unwrap(), entry::<T>()))
    }

    fn circle(id: &str, source_layer: &str, filter: Option<&Filter>) -> Arc<dyn ErasedEvaluatedLayer> {
        layer::<TestFeatures<mln_style::layers::Circle>>(id, source_layer, filter)
    }

    fn ids(groups: &GroupMap) -> Vec<Vec<String>> {
        groups.iter().map(|(_, group)| group.iter().map(|l| l.style().base().id.clone()).collect()).collect()
    }

    /// The grouping by comparing each key with every group's, in order.
    fn grouped_by_comparison(layers: &[Arc<dyn ErasedEvaluatedLayer>]) -> Vec<Vec<String>> {
        let hasher_builder = RandomState::default();
        let mut groups: GroupMap = Vec::new();
        for layer in layers {
            let key = create_group_key(&hasher_builder, &layer.shared_style());
            match groups.iter_mut().find(|(k, _)| key == *k) {
                Some((_, group)) => group.push(Arc::clone(layer)),
                None => groups.push((key, vec![Arc::clone(layer)])),
            }
        }
        ids(&groups)
    }

    /// Layers group by their keys in the order of their groups' first
    /// layers, as comparing each key with every group's does.
    #[test]
    fn groups_as_comparison_does_in_first_appearance_order() {
        let motorway = filter(r#"["==", ["get", "class"], "motorway"]"#);
        let primary = filter(r#"["==", ["get", "class"], "primary"]"#);
        let layers = [
            circle("a", "roads", Some(&motorway)),
            circle("b", "roads", Some(&primary)),
            circle("c", "roads", Some(&motorway)),
            circle("d", "roads", None),
            circle("e", "water", Some(&motorway)),
            layer::<TestFeatures<mln_style::layers::Fill>>("f", "roads", Some(&motorway)),
            circle("g", "roads", Some(&primary)),
            circle("h", "roads", None),
            // An equal filter that isn't shared.
            circle("i", "roads", Some(&filter(r#"["==", ["get", "class"], "motorway"]"#))),
        ];
        let groups = ids(&group_layers(&layers));
        assert_eq!(groups, [vec!["a", "c", "i"], vec!["b", "g"], vec!["d", "h"], vec!["e"], vec!["f"]]);
        assert_eq!(groups, grouped_by_comparison(&layers));
    }

    /// Equal filters group whether or not they share their expressions, both
    /// where the layout ignores the filter and where it doesn't.
    #[test]
    fn groups_equal_filters_that_are_not_shared() {
        fn check(new_layer: impl Fn(&str, &str) -> Arc<dyn ErasedEvaluatedLayer>) {
            let layers = [
                new_layer("a", r#"["==", ["get", "rank"], 0]"#),
                new_layer("b", r#"["==", ["get", "rank"], 1]"#),
                new_layer("c", r#"["==", ["get", "rank"], -0.0]"#),
                // A `let` compares its bindings too.
                new_layer("d", r#"["let", "x", 1, ["==", ["get", "rank"], 2]]"#),
                new_layer("e", r#"["let", "x", 2, ["==", ["get", "rank"], 2]]"#),
                new_layer("f", r#"["==", ["get", "rank"], 2]"#),
                new_layer("g", r#"["==", ["get", "rank"], 1]"#),
            ];
            let groups = ids(&group_layers(&layers));
            assert_eq!(groups, [vec!["a", "c"], vec!["b", "g"], vec!["d"], vec!["e"], vec!["f"]]);
            assert_eq!(groups, grouped_by_comparison(&layers));
        }
        check(|id, json| layer::<TestRaster>(id, "", Some(&filter(json))));
        check(|id, json| circle(id, "roads", Some(&filter(json))));
    }

    /// Filters that differ only in a final literal, as a style that splits
    /// a source's features among many layers has.
    #[test]
    fn groups_many_filters_as_comparison_does() {
        let filters: Vec<_> =
            (0..50).map(|i| filter(&format!(r#"["==", ["%", ["number", ["id"]], 50], {i}]"#))).collect();
        let layers: Vec<_> =
            (0..200).map(|i| circle(&format!("layer-{i}"), "points", Some(&filters[i % 50]))).collect();
        let groups = ids(&group_layers(&layers));
        assert_eq!(groups.len(), 50);
        assert_eq!(groups, grouped_by_comparison(&layers));
        // Each group's key hashes apart from the others.
        let hasher_builder = RandomState::default();
        let hashes: mln_style::hash::HashSet<u64> =
            layers.iter().map(|l| create_group_key(&hasher_builder, &l.shared_style()).hash).collect();
        assert_eq!(hashes.len(), 50);
    }
}
