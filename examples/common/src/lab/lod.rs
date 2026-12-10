//! The Level of detail popover's controls: how readily the map loads a tile
//! at another zoom than its own, and the overlays that show the tiles it
//! loads, available whatever showcase is active.

use mln_engine::Map;
use mln_engine::camera::TileOptions;
use mln_engine::tile_store::DEFAULT_ZOOM_TOLERANCE;

use super::schema::{Control, ToolState};

/// The map's level-of-detail settings, as the popover's sliders show them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LodState {
    zoom_tolerance: f64,
    zoom_shift: f64,
}

impl Default for LodState {
    /// The settings a map starts with.
    fn default() -> Self {
        LodState { zoom_tolerance: DEFAULT_ZOOM_TOLERANCE, zoom_shift: 0.0 }
    }
}

impl LodState {
    /// The controls: the sliders at these settings, and the switches of the
    /// tile overlays in `tools`.
    pub(super) fn controls(self, tools: ToolState) -> Vec<Control> {
        vec![
            Control::slider("zoom-tolerance", "Zoom tolerance", self.zoom_tolerance, 0.0, 6.0, 0.5, ""),
            Control::slider("zoom-shift", "Zoom shift", self.zoom_shift, -3.0, 3.0, 0.5, ""),
            Control::switch("tile-borders", "Tile borders", tools.tile_borders),
            Control::switch("tile-colors", "Tile colors", tools.tile_colors),
        ]
    }

    /// Sets the slider `id` to `value` on `map`. Returns whether `id` names
    /// one of the sliders and the value differs from the one it had.
    pub(super) fn set(&mut self, id: &str, value: f64, map: &mut Map) -> bool {
        let (setting, options) = match id {
            "zoom-tolerance" => {
                (&mut self.zoom_tolerance, TileOptions { lod_zoom_tolerance: Some(value), ..Default::default() })
            }
            "zoom-shift" => (&mut self.zoom_shift, TileOptions { lod_zoom_shift: Some(value), ..Default::default() }),
            _ => return false,
        };
        if *setting == value {
            return false;
        }
        *setting = value;
        map.set_tile_options(&options);
        true
    }
}

/// The tool that the switch `id` toggles, if it names one of the switches.
pub(super) fn tool(id: &str) -> Option<&'static str> {
    match id {
        "tile-borders" => Some("tile-borders"),
        "tile-colors" => Some("tile-colors"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, MapOptions};
    use mln_style::size::Size;

    use crate::lab::{ControlKind, ControlValue, Lab};

    #[test]
    fn the_controls_set_the_maps_tile_settings_and_the_tile_overlays() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let options = MapOptions { size: Size::new(256, 256), pixel_ratio: 1.0, ..Default::default() };
        let mut map = context.create_map(options).unwrap();
        let mut lab = Lab::new();
        let slider = |lab: &Lab, id: &str| match lab.snapshot().lod.into_iter().find(|control| control.id == id) {
            Some(control) => match control.kind {
                ControlKind::Slider { value, .. } => value,
                kind => panic!("{id} is {kind:?}"),
            },
            None => panic!("no control {id}"),
        };

        // The sliders start at the settings a map starts with.
        let tile = map.snapshot().tile;
        assert_eq!(slider(&lab, "zoom-tolerance"), tile.lod_zoom_tolerance);
        assert_eq!(slider(&lab, "zoom-shift"), tile.lod_zoom_shift);

        let revision = lab.revision();
        lab.set_lod_control("zoom-tolerance", &ControlValue::Number(0.5), &mut map);
        lab.set_lod_control("zoom-shift", &ControlValue::Number(-1.0), &mut map);
        let tile = map.snapshot().tile;
        assert_eq!((tile.lod_zoom_tolerance, tile.lod_zoom_shift), (0.5, -1.0));
        assert_eq!((slider(&lab, "zoom-tolerance"), slider(&lab, "zoom-shift")), (0.5, -1.0));
        assert!(lab.revision() > revision);

        // Each overlay has its own switch.
        lab.set_lod_control("tile-borders", &ControlValue::Bool(true), &mut map);
        let tools = lab.snapshot().tools;
        assert!(tools.tile_borders && !tools.tile_colors);
        lab.set_lod_control("tile-colors", &ControlValue::Bool(true), &mut map);
        lab.set_lod_control("tile-borders", &ControlValue::Bool(false), &mut map);
        let tools = lab.snapshot().tools;
        assert!(!tools.tile_borders && tools.tile_colors);
    }
}
