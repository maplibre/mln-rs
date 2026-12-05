/**
 * @file maplibre_native_c/plugin_source.h
 * Register asynchronous tile source types, answer their tile requests from any
 * thread, and reload the tiles of sources whose tiles a host's plugin supplies.
 */

#ifndef MAPLIBRE_NATIVE_C_PLUGIN_SOURCE_H
#define MAPLIBRE_NATIVE_C_PLUGIN_SOURCE_H

#ifndef __cplusplus
#include <stdbool.h>
#endif

#include <stddef.h>
#include <stdint.h>

#include "base.h"        // IWYU pragma: export
#include "completion.h"  // IWYU pragma: export
#include "delivery.h"    // IWYU pragma: export
#include "map.h"         // IWYU pragma: export
#include "projection.h"  // IWYU pragma: export
#include "registry.h"    // IWYU pragma: export
#include "style.h"       // IWYU pragma: export

#ifdef __cplusplus
extern "C" {
#endif

// NOLINTBEGIN(modernize-use-using,modernize-use-trailing-return-type)

/**
 * Whether a plugin source counts tile rows from the north (XYZ) or the south
 * (TMS).
 */
typedef enum mln_plugin_tile_scheme : uint32_t {
  MLN_PLUGIN_TILE_SCHEME_XYZ = 0,
  MLN_PLUGIN_TILE_SCHEME_TMS = 1,
} mln_plugin_tile_scheme;

/** How urgently the map needs a tile. */
typedef enum mln_plugin_tile_necessity : uint32_t {
  MLN_PLUGIN_TILE_NECESSITY_REQUIRED = 0,
  /**
   * A tile that the map prefetches, or shows in place of a tile that hasn't
   * loaded.
   */
  MLN_PLUGIN_TILE_NECESSITY_OPTIONAL = 1,
} mln_plugin_tile_necessity;

/** The fields that mln_plugin_geometry_source_options sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_geometry_source_option_field : uint32_t {
  MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_BUFFER = 1U << 0U,
  MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_TOLERANCE = 1U << 1U,
  MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_CLIP = 1U << 2U,
  MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_WRAP = 1U << 3U,
} mln_plugin_geometry_source_option_field;

/** A set of mln_plugin_geometry_source_option_field bits. */
typedef uint32_t mln_plugin_geometry_source_option_fields;

/** The default GeoJSON tiling options of a geometry plugin source type. */
typedef struct mln_plugin_geometry_source_options {
  mln_plugin_geometry_source_option_fields fields;
  /**
   * The tile buffer's width in pixels, 128 by default. `buffer` * 8192 / the
   * tile size must be at most 65535.
   */
  uint32_t buffer
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_BUFFER");
  /** The simplification tolerance in pixels, 0.375 by default. */
  double tolerance
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_TOLERANCE");
  /**
   * Whether to cut geometry at the outer edge of a tile's buffer, false by
   * default.
   */
  bool clip
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_CLIP");
  /** Whether to wrap geometry across the antimeridian, false by default. */
  bool wrap
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_GEOMETRY_SOURCE_OPTION_WRAP");
} mln_plugin_geometry_source_options;

/** The fields that mln_plugin_raster_dem_source_options sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_raster_dem_source_option_field : uint32_t {
  MLN_PLUGIN_RASTER_DEM_SOURCE_OPTION_ENCODING = 1U << 0U,
} mln_plugin_raster_dem_source_option_field;

/** A set of mln_plugin_raster_dem_source_option_field bits. */
typedef uint32_t mln_plugin_raster_dem_source_option_fields;

/** The default elevation options of a raster DEM plugin source type. */
typedef struct mln_plugin_raster_dem_source_options {
  mln_plugin_raster_dem_source_option_fields fields;
  /**
   * How the tiles encode elevation, MLN_STYLE_RASTER_DEM_ENCODING_MAPBOX by
   * default.
   */
  mln_style_raster_dem_encoding encoding
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_RASTER_DEM_SOURCE_OPTION_ENCODING");
} mln_plugin_raster_dem_source_options;

/** The kind of a mln_plugin_source_kind_options. */
typedef enum mln_plugin_source_kind : uint32_t {
  /** GeoJSON, Mapbox Vector Tiles or MapLibre Tiles. */
  MLN_PLUGIN_SOURCE_KIND_GEOMETRY = 1,
  /** Encoded images. */
  MLN_PLUGIN_SOURCE_KIND_RASTER = 2,
  /** Encoded images of elevation. */
  MLN_PLUGIN_SOURCE_KIND_RASTER_DEM = 3,
} mln_plugin_source_kind;

/** The data of a mln_plugin_source_kind_options, which its kind selects. */
typedef union mln_plugin_source_kind_options_data {
  mln_plugin_geometry_source_options geometry
    MLN_BINDING("variant=MLN_PLUGIN_SOURCE_KIND_GEOMETRY");
  mln_plugin_raster_dem_source_options raster_dem
    MLN_BINDING("variant=MLN_PLUGIN_SOURCE_KIND_RASTER_DEM");
} mln_plugin_source_kind_options_data;

/**
 * The kind of tiles that a plugin source type supplies, with the kind's
 * defaults.
 */
typedef struct mln_plugin_source_kind_options {
  mln_plugin_source_kind kind;
  mln_plugin_source_kind_options_data data
    MLN_BINDING("tag=kind;empty_variant=MLN_PLUGIN_SOURCE_KIND_RASTER");
} mln_plugin_source_kind_options;

/** The fields that mln_plugin_source_type_options sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_source_type_option_field : uint32_t {
  MLN_PLUGIN_SOURCE_TYPE_OPTION_MIN_ZOOM = 1U << 0U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_MAX_ZOOM = 1U << 1U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE = 1U << 2U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_SCHEME = 1U << 3U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_BOUNDS = 1U << 4U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_FETCHES_OPTIONAL = 1U << 5U,
} mln_plugin_source_type_option_field;

/** A set of mln_plugin_source_type_option_field bits. */
typedef uint32_t mln_plugin_source_type_option_fields;

/**
 * A plugin source type and its sources' defaults, for
 * mln_registry_builder_register_source_type().
 *
 * A source of the type in style JSON overrides these defaults with its standard
 * members, `minzoom`, `maxzoom`, `tileSize`, `scheme`, `bounds` and
 * `attribution`, and the kind's, `encoding`, `buffer`, `tolerance`, `clip` and
 * `wrap`. Each fetch passes the source's JSON object as it is.
 */
typedef struct mln_plugin_source_type_options {
  uint32_t size;
  mln_plugin_source_type_option_fields fields;
  /** The type's name, the sources' `"type"` in style JSON. */
  mln_buffer_view name MLN_BINDING("required=true");
  /** The kind of tiles that the type's sources supply. */
  mln_plugin_source_kind_options kind MLN_BINDING("required=true");
  /** The lowest zoom level, a whole number from 0 to 32, 0 by default. */
  double min_zoom
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_MIN_ZOOM");
  /** The highest zoom level, a whole number from 0 to 32, 22 by default. */
  double max_zoom
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_MAX_ZOOM");
  /**
   * The width of a tile in pixels, a power of two from 1 to 8192, 512 by
   * default.
   */
  uint32_t tile_size
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE");
  /** How the type counts tile rows, MLN_PLUGIN_TILE_SCHEME_XYZ by default. */
  mln_plugin_tile_scheme scheme
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_SCHEME");
  /** The area that the type's tiles cover, or none for the whole world. */
  mln_lat_lng_bounds bounds
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_BOUNDS");
  /** The attribution of the type's sources, or empty for none. */
  mln_buffer_view attribution;
  /**
   * Whether the sources also fetch the tiles that the map needs only
   * optionally, false by default.
   */
  bool fetches_optional MLN_BINDING(
    "mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_FETCHES_OPTIONAL"
  );
} mln_plugin_source_type_options;

/** A tile fetch that the map asks a plugin source for. */
typedef struct mln_plugin_tile_fetch_info {
  uint32_t size;
  /** The source's ID in the map's style. */
  mln_buffer_view source_id;
  /** The source's object in the style, as it is. */
  mln_buffer_view options_json MLN_BINDING("encoding=json");
  /**
   * The tile, whose rows count as the source type's
   * mln_plugin_source_type_options.scheme says.
   */
  mln_canonical_tile_id tile_id;
  mln_plugin_tile_necessity necessity;
  /**
   * The name of the map's projection, `"mercator"` or a registered
   * projection's.
   */
  mln_buffer_view projection_name;
  /** The tile's bounds in the projection's coordinates. */
  mln_crs_bounds tile_bounds;
} mln_plugin_tile_fetch_info;

/** The fields that mln_plugin_tile_times sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_tile_times_field : uint32_t {
  MLN_PLUGIN_TILE_TIMES_MODIFIED_UNIX_MS = 1U << 0U,
  MLN_PLUGIN_TILE_TIMES_EXPIRES_UNIX_MS = 1U << 1U,
} mln_plugin_tile_times_field;

/** A set of mln_plugin_tile_times_field bits. */
typedef uint32_t mln_plugin_tile_times_fields;

/**
 * When a delivered tile was modified and when it expires, which the map's cache
 * keeps to the second.
 */
typedef struct mln_plugin_tile_times {
  mln_plugin_tile_times_fields fields;
  int64_t modified_unix_ms
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_TILE_TIMES_MODIFIED_UNIX_MS");
  int64_t expires_unix_ms
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_TILE_TIMES_EXPIRES_UNIX_MS");
} mln_plugin_tile_times;

/**
 * A geometry tile as GeoJSON: a `FeatureCollection`, a `Feature` or a geometry.
 */
typedef struct mln_plugin_tile_json {
  mln_buffer_view json MLN_BINDING("encoding=json");
  mln_plugin_tile_times times;
} mln_plugin_tile_json;

/** A tile's encoded bytes. */
typedef struct mln_plugin_tile_bytes {
  const uint8_t* bytes MLN_BINDING("length=bytes_size;encoding=bytes");
  size_t bytes_size;
  mln_plugin_tile_times times;
} mln_plugin_tile_bytes;

/** Why a tile failed to load. */
typedef struct mln_plugin_tile_error {
  mln_buffer_view message;
  /**
   * Whether the map may ask for the tile again, such as before it renders a
   * still image.
   */
  bool retrying;
} mln_plugin_tile_error;

/** The kind of a mln_plugin_tile_response. */
typedef enum mln_plugin_tile_response_kind : uint32_t {
  /** GeoJSON, for a geometry source. */
  MLN_PLUGIN_TILE_RESPONSE_KIND_GEO_JSON = 1,
  /**
   * Mapbox Vector Tile bytes, for a geometry source. Empty bytes are an empty
   * tile.
   */
  MLN_PLUGIN_TILE_RESPONSE_KIND_MVT = 2,
  /**
   * MapLibre Tile bytes, for a geometry source. Empty bytes are an empty tile.
   */
  MLN_PLUGIN_TILE_RESPONSE_KIND_MLT = 3,
  /** A PNG, JPEG or WebP image, for a raster or raster DEM source. */
  MLN_PLUGIN_TILE_RESPONSE_KIND_ENCODED_IMAGE = 4,
  /** An empty tile, for a source of any kind. */
  MLN_PLUGIN_TILE_RESPONSE_KIND_EMPTY = 5,
  /** No tile, so the map shows the tiles of lower zoom levels in its place. */
  MLN_PLUGIN_TILE_RESPONSE_KIND_MISSING = 6,
  /** A failure to load the tile. */
  MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR = 7,
} mln_plugin_tile_response_kind;

/** The data of a mln_plugin_tile_response, which its kind selects. */
typedef union mln_plugin_tile_response_data {
  mln_plugin_tile_json geo_json
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_GEO_JSON");
  mln_plugin_tile_bytes mvt
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_MVT");
  mln_plugin_tile_bytes mlt
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_MLT");
  mln_plugin_tile_bytes encoded_image
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_ENCODED_IMAGE");
  mln_plugin_tile_times empty
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_EMPTY");
  mln_plugin_tile_error error
    MLN_BINDING("variant=MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR");
} mln_plugin_tile_response_data;

/**
 * The answer to a plugin source's tile request, for mln_tile_request_deliver().
 */
typedef struct mln_plugin_tile_response {
  uint32_t size;
  mln_plugin_tile_response_kind kind;
  mln_plugin_tile_response_data data
    MLN_BINDING("tag=kind;empty_variant=MLN_PLUGIN_TILE_RESPONSE_KIND_MISSING");
} mln_plugin_tile_response;

/**
 * Fetches the tiles of a plugin source type's sources.
 *
 * Answer `request` with mln_tile_request_deliver(), now or later, from any
 * thread. A request released without an answer fails its tile load.
 *
 * Lifetimes:
 * What `info` points to stays valid until the callback returns.
 *
 * `request` is a new handle, which the callback owns and releases with
 * mln_tile_request_release().
 */
typedef void (*mln_plugin_source_fetch_tile_callback)(
  void* user_data, mln_plugin_tile_fetch_info info,
  mln_tile_request request MLN_BINDING("ownership=owned")
);

/**
 * The handler of a plugin source type, for
 * mln_registry_builder_register_source_type().
 */
typedef struct mln_plugin_source_handler {
  uint32_t size;
  mln_plugin_source_fetch_tile_callback callback;
  void* user_data MLN_BINDING("kind=context");
  mln_user_data_release release_user_data;
  mln_delivery_queue queue MLN_BINDING("kind=delivery_queue");
} mln_plugin_source_handler MLN_BINDING(
  "kind=callback_registration;release=release_user_data"
);

/**
 * Answers a tile request.
 *
 * The map ignores the answer to a request that it cancelled. A failed answer
 * fails the tile load, as releasing the request does.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when the response doesn't suit the source's
 *   kind, such as GeoJSON, MVT or MLT for a raster source or an encoded image
 *   for a geometry source, when the GeoJSON fails to parse, or when an encoded
 *   image's bytes are empty.
 * - MLN_STATUS_INVALID_STATE when the request was answered.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver(
  mln_tile_request request, const mln_plugin_tile_response* response,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Waits for the map to cancel a tile request, as it does once it no longer
 * needs the tile or reloads it, so that the source can stop working on it.
 *
 * Completes with true once the map cancels the request, at once if it has, and
 * with false once the request is answered or released first.
 *
 * Returns:
 * - MLN_STATUS_INVALID_STATE when the request was answered, or an earlier
 *   cancellation of it is pending.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to one `bool`, which stays
 * valid until the callback returns.
 */
MLN_BINDING("execution=operation")
MLN_API mln_status mln_tile_request_cancellation(
  mln_tile_request request, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Registers a plugin source type, whose sources' tiles a callback fetches.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when the name is empty, a zoom level isn't a
 *   whole number from 0 to 32 or the lowest is greater than the highest, the
 *   tile size isn't a power of two from 1 to 8192, the bounds are invalid, the
 *   tolerance is negative or not finite, or the buffer is too wide for the tile
 *   size.
 * - MLN_STATUS_INVALID_STATE when the builder was built.
 * - MLN_STATUS_ALREADY_EXISTS when the builder has a source type of the name.
 *
 * Lifetimes:
 * When this function returns an error, the caller keeps `handler->user_data`
 * and the library never calls `handler->release_user_data`. Otherwise the
 * library calls `release_user_data` once after the builder (if unbuilt) or
 * every registry, runtime, source, and pending request using this source type
 * has been released.
 */
MLN_API mln_status mln_registry_builder_register_source_type(
  mln_registry_builder builder, const mln_plugin_source_type_options* options,
  const mln_plugin_source_handler* handler, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Makes a plugin source ask for a tile again when the map needs it.
 *
 * `tile_id` uses the source's configured `scheme`.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `source_id` is empty.
 * - MLN_STATUS_INVALID_STATE when the map was released.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when `tile_id` is out of range or the source
 *   named `source_id` isn't a plugin source.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_invalidate_source_tile(
  mln_map map, mln_buffer_view source_id, mln_canonical_tile_id tile_id,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Makes a plugin source ask again for the tiles intersecting `bounds` that the
 * map still needs.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `source_id` is empty.
 * - MLN_STATUS_INVALID_STATE when the map was released.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when `bounds` is invalid or the source named
 *   `source_id` isn't a plugin source.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_invalidate_source_region(
  mln_map map, mln_buffer_view source_id, mln_lat_lng_bounds bounds,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Clears all live and cached tiles of a plugin source so they load anew.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `source_id` is empty.
 * - MLN_STATUS_INVALID_STATE when the map was released.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when the source named `source_id` isn't a
 *   plugin source.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_clear_source_tiles(
  mln_map map, mln_buffer_view source_id, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Releases a tile request without answering it, failing the tile load.
 */
MLN_API void mln_tile_request_release(mln_tile_request request) MLN_NOEXCEPT;

// NOLINTEND(modernize-use-using,modernize-use-trailing-return-type)

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_PLUGIN_SOURCE_H
