"""The styles that the app offers, from the catalog that mln-rs's examples share
(examples/styles.json), and the 3D terrain that some of them add."""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from gi.repository import GLib, MapLibre

# The catalog beside this example in the repository.
CATALOG = Path(__file__).resolve().parents[3] / "styles.json"

# The projections that a style may name without a plugin that registers them.
BUILT_IN_PROJECTIONS = {"mercator", "globe", "vertical-perspective"}

TERRAIN_SOURCE = "terrain"
TERRAIN_HILLSHADE = "terrain-hillshade"


@dataclass(frozen=True)
class Style:
    """A style of the catalog: its URL or its inline JSON, and what the app adds
    or changes once it loads."""

    key: str
    name: str
    provider: str
    url: str | None
    json: dict[str, Any] | None
    dark: bool
    terrain: dict[str, Any] | None
    # The center, as [longitude, latitude], and zoom of a style that shows one
    # region.
    camera: dict[str, Any] | None

    async def load(self, the_map: MapLibre.Map) -> None:
        """Sets the map's style, and jumps to the style's region if it has one."""
        if self.url is not None:
            await the_map.set_style_url_async(self.url, None)
        else:
            await the_map.set_style_json_async(variant(self.json), None)
        if self.camera is not None:
            longitude, latitude = self.camera["center"]
            camera = MapLibre.CameraOptions.new()
            camera.props.center = lat_lng(latitude, longitude)
            camera.props.zoom = self.camera["zoom"]
            await the_map.update_camera_async(
                MapLibre.CameraUpdateMode.JUMP, camera, None, None
            )

    async def add_terrain(self, the_map: MapLibre.Map) -> None:
        """Adds the style's terrain once it loads: a `raster-dem` source, the
        style's `terrain` on it, a hillshade under its first layer that stands
        on the ground, and a sky where the style has none."""
        if self.terrain is None:
            return
        await the_map.add_style_source_json_async(
            TERRAIN_SOURCE, variant(self.terrain["source"]), None
        )
        await the_map.set_style_root_property_async(
            "terrain",
            variant(
                {
                    "source": TERRAIN_SOURCE,
                    "exaggeration": self.terrain["exaggeration"],
                }
            ),
            None,
        )
        layers = {
            layer.get_id() for layer in await the_map.list_style_layers_async(None)
        }
        if hillshade := self.terrain.get("hillshade"):
            before = hillshade.get("before")
            layer = {
                "id": TERRAIN_HILLSHADE,
                "type": "hillshade",
                "source": TERRAIN_SOURCE,
                "paint": hillshade.get("paint", {}),
            }
            await the_map.add_style_layer_json_async(
                variant(layer), before if before in layers else None, None
            )
        sky = self.terrain.get("sky")
        if sky and not await has_root_property(the_map, "sky"):
            await the_map.set_style_root_property_async("sky", variant(sky), None)


def load_catalog(path: Path = CATALOG) -> tuple[list[Style], Style]:
    """The catalog's styles that the library draws without plugins, in order,
    and its default. A style in another projection, such as EPSG:4326, needs a
    plugin that registers it."""
    catalog = json.loads(path.read_text())
    styles = [
        Style(
            key=entry["key"],
            name=entry["name"],
            provider=entry["provider"],
            url=entry.get("url"),
            json=entry.get("json"),
            dark=entry.get("dark", False),
            terrain=entry.get("terrain"),
            camera=entry.get("camera"),
        )
        for entry in catalog["styles"]
        if projection(entry.get("json", {})) in BUILT_IN_PROJECTIONS
    ]
    default = next(style for style in styles if style.key == catalog["default"])
    return styles, default


def projection(style: dict[str, Any]) -> str:
    """The style's projection, or `mercator` for an expression, which moves
    between built-in projections."""
    kind = style.get("projection", {}).get("type", "mercator")
    return kind if isinstance(kind, str) else "mercator"


async def has_root_property(the_map: MapLibre.Map, name: str) -> bool:
    value = await the_map.get_style_root_property_async(name, None)
    return value is not None and not (
        value.get_type_string() == "mv" and value.get_maybe() is None
    )


def lat_lng(latitude: float, longitude: float) -> MapLibre.LatLng:
    value = MapLibre.LatLng()
    (value.latitude, value.longitude) = (latitude, longitude)
    return value


def variant(value: Any) -> GLib.Variant:
    """`value`, a JSON value, as the `GVariant` that the binding takes for JSON:
    an object is `a{sv}`, an array `av`, and `null` an empty maybe."""
    if isinstance(value, dict):
        return GLib.Variant(
            "a{sv}", {key: variant(item) for key, item in value.items()}
        )
    if isinstance(value, list):
        return GLib.Variant("av", [variant(item) for item in value])
    if isinstance(value, bool):
        return GLib.Variant("b", value)
    if isinstance(value, int):
        return GLib.Variant("x", value)
    if isinstance(value, float):
        return GLib.Variant("d", value)
    if isinstance(value, str):
        return GLib.Variant("s", value)
    return GLib.Variant.new_maybe(GLib.VariantType("v"), None)
