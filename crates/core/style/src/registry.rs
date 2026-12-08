//! The registrations that a style parses against: its expression functions,
//! its layer types, its source types and its extension members, and the
//! projections that its `projection.type` can name.

use std::sync::Arc;

use crate::conversion::{Convertible, Error};
use crate::crs::{Crs, WorldMapping};
use crate::expression::{Dependency, Functions};
use crate::feature::Value;
use crate::layer::{ErasedStyleLayerType, Layer, SourceKind};
use crate::log_target;
use crate::member::{self, ErasedMember, Place};
use crate::projection::Projection;
use crate::source::ErasedStyleSourceType;

/// Inserts `(key, value)` into a small name-sorted list if `key` is absent.
fn insert_sorted<K: AsRef<str>, V>(entries: &mut Vec<(K, V)>, key: K, make: impl FnOnce() -> V) {
    let k = key.as_ref();
    let mut i = 0;
    while i < entries.len() {
        match entries[i].0.as_ref().cmp(k) {
            std::cmp::Ordering::Equal => return,
            std::cmp::Ordering::Greater => break,
            std::cmp::Ordering::Less => i += 1,
        }
    }
    entries.insert(i, (key, make()));
}

fn find_sorted<'a, K: AsRef<str>, V>(entries: &'a [(K, V)], key: &str) -> Option<&'a V> {
    entries.iter().find(|(k, _)| k.as_ref() == key).map(|(_, v)| v)
}

/// The expression functions, layer types, source types and extension
/// members that a style's JSON, its layers' property values and its filters
/// parse against, and the registered projections that its `projection.type`
/// can name.
pub struct StyleRegistry {
    functions: Arc<Functions>,
    layer_types: Vec<(&'static str, &'static dyn ErasedStyleLayerType)>,
    source_types: Vec<(&'static str, &'static dyn ErasedStyleSourceType)>,
    root_members: Vec<(Arc<str>, Arc<dyn ErasedMember>)>,
    layer_members: Vec<(Arc<str>, Arc<dyn ErasedMember>)>,
    projections: Vec<(String, WorldMapping)>,
}

/// A member's JSON value, and its parsed value + expression dependencies where
/// the registry has the member.
pub(crate) type MemberValue = (Value, Option<(Arc<dyn std::any::Any + Send + Sync>, Dependency)>);

impl StyleRegistry {
    /// The registry of `functions`, `layer_types`, `source_types`, `members`
    /// and `projections`, each projection with the one mapping that every
    /// map drawn in it shares. A type or a projection is known by its name,
    /// and a member by its place and name: of two of one name, the first
    /// counts.
    #[must_use]
    pub fn new(
        functions: Arc<Functions>,
        layer_types: impl IntoIterator<Item = &'static dyn ErasedStyleLayerType>,
        source_types: impl IntoIterator<Item = &'static dyn ErasedStyleSourceType>,
        members: impl IntoIterator<Item = Arc<dyn ErasedMember>>,
        projections: impl IntoIterator<Item = Arc<Crs>>,
    ) -> Self {
        let mut layers_by_name = Vec::new();
        for layer_type in layer_types {
            insert_sorted(&mut layers_by_name, layer_type.info().name, || layer_type);
        }
        let mut sources_by_name = Vec::new();
        for source_type in source_types {
            insert_sorted(&mut sources_by_name, source_type.info().name, || source_type);
        }
        let (mut root_members, mut layer_members) = (Vec::new(), Vec::new());
        for member in members {
            let by_name = match member.place() {
                Place::Root => &mut root_members,
                Place::Layer => &mut layer_members,
            };
            insert_sorted(by_name, Arc::from(member.name()), || member);
        }
        let mut projections_by_name = Vec::new();
        for crs in projections {
            insert_sorted(&mut projections_by_name, crs.name.clone(), || WorldMapping::new(crs));
        }
        StyleRegistry {
            functions,
            layer_types: layers_by_name,
            source_types: sources_by_name,
            root_members,
            layer_members,
            projections: projections_by_name,
        }
    }

    /// The built-in expression functions, the style halves of the built-in
    /// layer and source types, and the `identity` projection, for this
    /// crate's tests, which can't reach `mln_builtins::registry`.
    #[cfg(test)]
    pub(crate) fn with_builtins() -> Arc<Self> {
        use crate::layer::style_entry;
        use crate::layers::{
            Background, Circle, ColorRelief, Fill, FillExtrusion, Heatmap, Hillshade, Line, Raster, Symbol,
        };
        use crate::source::style_source_entry;
        use crate::sources::{
            GeoJsonSourceType, ImageSourceType, RasterDemSourceType, RasterSourceType, VectorSourceType,
        };
        let layer_types = [
            style_entry::<Fill>(),
            style_entry::<Line>(),
            style_entry::<Circle>(),
            style_entry::<Symbol>(),
            style_entry::<Raster>(),
            style_entry::<Background>(),
            style_entry::<Hillshade>(),
            style_entry::<ColorRelief>(),
            style_entry::<FillExtrusion>(),
            style_entry::<Heatmap>(),
        ];
        let source_types = [
            style_source_entry::<VectorSourceType>(),
            style_source_entry::<RasterSourceType>(),
            style_source_entry::<RasterDemSourceType>(),
            style_source_entry::<GeoJsonSourceType>(),
            style_source_entry::<ImageSourceType>(),
        ];
        let projections = [Arc::new(Crs::identity())];
        Arc::new(StyleRegistry::new(Functions::with_builtins(), layer_types, source_types, [], projections))
    }

    #[must_use]
    pub fn functions(&self) -> &Arc<Functions> {
        &self.functions
    }

    #[must_use]
    pub fn layer_type(&self, name: &str) -> Option<&'static dyn ErasedStyleLayerType> {
        find_sorted(&self.layer_types, name).copied()
    }

    /// The layer types, in name order.
    pub fn layer_types(&self) -> impl Iterator<Item = &'static dyn ErasedStyleLayerType> + '_ {
        self.layer_types.iter().map(|(_, v)| *v)
    }

    #[must_use]
    pub fn source_type(&self, name: &str) -> Option<&'static dyn ErasedStyleSourceType> {
        find_sorted(&self.source_types, name).copied()
    }

    /// The source types, in name order.
    pub fn source_types(&self) -> impl Iterator<Item = &'static dyn ErasedStyleSourceType> + '_ {
        self.source_types.iter().map(|(_, v)| *v)
    }

    /// The mapping of the registered projection `name`, which a style's
    /// `projection.type` can name.
    #[must_use]
    pub fn projection(&self, name: &str) -> Option<&WorldMapping> {
        find_sorted(&self.projections, name)
    }

    /// How lng/lat maps to the world square of a style drawn in
    /// `projection`: the mapping of the registered projection it names, if
    /// the registry has it, else Mercator's.
    #[must_use]
    pub fn world(&self, projection: &Projection) -> WorldMapping {
        projection.registered_name().and_then(|name| self.projection(name)).cloned().unwrap_or_default()
    }

    /// The extension member `name` at `place`, if the registry has it.
    #[must_use]
    pub fn member(&self, place: Place, name: &str) -> Option<&dyn ErasedMember> {
        let by_name = match place {
            Place::Root => &self.root_members,
            Place::Layer => &self.layer_members,
        };
        find_sorted(by_name, name).map(Arc::as_ref)
    }

    /// The value of the extension member `name` at `place` from `value`, or
    /// `None` for null or undefined, which unsets it. A member the registry
    /// lacks keeps `value` as it is, with a warning.
    ///
    /// # Errors
    ///
    /// When the registry has the member and `value` isn't one of it.
    pub(crate) fn member_value(
        &self,
        place: Place,
        name: &str,
        value: &Convertible<'_>,
    ) -> Result<Option<MemberValue>, Error> {
        if value.is_undefined() {
            return Ok(None);
        }
        let json = member::to_value(value);
        let Some(member) = self.member(place, name) else {
            let at = match place {
                Place::Root => "the style's root",
                Place::Layer => "a layer",
            };
            crate::log_warn!(target: log_target::PARSE_STYLE, member = name, place = at, "no extension registered the style member");
            return Ok(Some((json, None)));
        };
        match member.parse_with_dependencies(&Convertible::from(&json), &self.functions) {
            Ok(parsed) => Ok(Some((json, Some(parsed)))),
            Err(error) => {
                let _ = &error;
                Err(Error::new(crate::error::diag!("invalid member", "member \"{name}\": {}", error.message)))
            }
        }
    }

    /// A layer of the type `kind` from its style JSON `value`, without its
    /// properties.
    pub(crate) fn create_layer(
        &self,
        kind: &str,
        id: &str,
        value: &Convertible<'_>,
        error: &mut Error,
    ) -> Option<Layer> {
        let Some(layer_type) = self.layer_type(kind) else {
            error.set(crate::error::diag!("invalid layer", "Unsupported layer type! Null factory for type: {kind}"));
            return None;
        };
        let info = layer_type.info();
        if !info.from_json {
            error.set(crate::error::diag!("invalid layer", "layer type '{kind}' can't be created from style JSON"));
            return None;
        }
        let source = if info.source == SourceKind::None {
            String::new()
        } else {
            let Some(source) = value.object_member("source").and_then(|source| source.to_string()) else {
                error.set(crate::error::diag!("invalid layer", "Error parsing layer {id} of type: {kind}"));
                return None;
            };
            source
        };
        Some(Layer::from_style(layer_type.create(id, &source), Arc::clone(&self.functions)))
    }
}

impl std::fmt::Debug for StyleRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StyleRegistry")
            .field("layer_types", &self.layer_types.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("source_types", &self.source_types.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("root_members", &self.root_members.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("layer_members", &self.layer_members.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("projections", &self.projections.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// A context in which layers read with [`mln_wire`] resolve their type's
/// name against this registry, and compound expressions their function's
/// against its functions.
impl mln_wire::Context for &StyleRegistry {
    fn provide<'a>(&'a mut self, request: &mut mln_wire::Request<'a>) {
        let registry: &'a StyleRegistry = self;
        request.give(registry).give::<Functions>(registry.functions());
    }
}
