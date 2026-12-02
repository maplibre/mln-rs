/**
 * @file maplibre_native_c/plugin_source.h
 * Register asynchronous tile source types, answer tile fetch requests from any
 * thread, and invalidate plugin source tiles on a map.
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
#include "registry.h"    // IWYU pragma: export
#include "style.h"       // IWYU pragma: export

#ifdef __cplusplus
extern "C" {
#endif

// NOLINTBEGIN(modernize-use-using,modernize-use-trailing-return-type)

/** What kind of tiles a plugin source supplies. */
typedef enum mln_plugin_source_kind : uint32_t {
  MLN_PLUGIN_SOURCE_KIND_GEOMETRY = 1,
  MLN_PLUGIN_SOURCE_KIND_RASTER = 2,
  MLN_PLUGIN_SOURCE_KIND_RASTER_DEM = 3,
} mln_plugin_source_kind;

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
  MLN_PLUGIN_TILE_NECESSITY_OPTIONAL = 1,
} mln_plugin_tile_necessity;

/** The fields that mln_plugin_tile_times sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_tile_times_field : uint32_t {
  MLN_PLUGIN_TILE_TIMES_MODIFIED = 1U << 0U,
  MLN_PLUGIN_TILE_TIMES_EXPIRES = 1U << 1U,
} mln_plugin_tile_times_field;

/** A set of mln_plugin_tile_times_field bits. */
typedef uint32_t mln_plugin_tile_times_fields;

/** Cache timestamps for a delivered plugin source tile. */
typedef struct mln_plugin_tile_times {
  uint32_t size;
  mln_plugin_tile_times_fields fields;
  int64_t modified_unix_ms
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_TILE_TIMES_MODIFIED");
  int64_t expires_unix_ms
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_TILE_TIMES_EXPIRES");
} mln_plugin_tile_times;

/** The fields that mln_plugin_source_type_options sets. */
typedef enum MLN_BINDING(
  "kind=bitmask"
) mln_plugin_source_type_option_field : uint32_t {
  MLN_PLUGIN_SOURCE_TYPE_OPTION_MIN_ZOOM = 1U << 0U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_MAX_ZOOM = 1U << 1U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE = 1U << 2U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_SCHEME = 1U << 3U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_BOUNDS = 1U << 4U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_ATTRIBUTION = 1U << 5U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_DEM_ENCODING = 1U << 6U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_FETCHES_OPTIONAL = 1U << 7U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_BUFFER = 1U << 8U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_TOLERANCE = 1U << 9U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_CLIP = 1U << 10U,
  MLN_PLUGIN_SOURCE_TYPE_OPTION_WRAP = 1U << 11U,
} mln_plugin_source_type_option_field;

/** A set of mln_plugin_source_type_option_field bits. */
typedef uint32_t mln_plugin_source_type_option_fields;

/**
 * Configuration and defaults for a plugin source type registered with
 * mln_registry_builder_register_source_type().
 *
 * When style JSON creates a source of this type, standard members (`minzoom`,
 * `maxzoom`, `tileSize`, `scheme`, `bounds`, `attribution`, `encoding`,
 * `buffer`, `tolerance`, `clip`, and `wrap`) override these defaults for that
 * source instance, and the raw JSON object is preserved and passed to
 * `fetch_tile` and `cancel_tile`.
 */
typedef struct mln_plugin_source_type_options {
  uint32_t size;
  mln_plugin_source_type_option_fields fields;
  /** Style JSON `"type"` name for this source type. Must not be empty. */
  mln_buffer_view name MLN_BINDING("required=true");
  /** Kind of tiles this source supplies (GEOMETRY, RASTER, or RASTER_DEM). */
  mln_plugin_source_kind layer_kind MLN_BINDING("required=true");
  /** Default minimum zoom level (whole number in [0, 32]; default 0). */
  double min_zoom
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_MIN_ZOOM");
  /** Default maximum zoom level (whole number in [0, 32]; default 22). */
  double max_zoom
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_MAX_ZOOM");
  /**
   * Default width of a tile in pixels, a power of two in [1, 8192]
   * (default 512).
   */
  uint32_t tile_size
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE");
  /** Default tile row scheme (default MLN_PLUGIN_TILE_SCHEME_XYZ). */
  mln_plugin_tile_scheme scheme
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_SCHEME");
  /** Default geographic bounds covering this source's tiles. */
  mln_lat_lng_bounds bounds
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_BOUNDS");
  /** Default attribution text. */
  mln_buffer_view attribution
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_ATTRIBUTION");
  /**
   * Default elevation pixel encoding for RASTER_DEM sources
   * (default MLN_STYLE_RASTER_DEM_ENCODING_MAPBOX).
   */
  mln_style_raster_dem_encoding dem_encoding
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_DEM_ENCODING");
  /**
   * Whether the source also fetches optional (prefetch/fallback) tiles.
   * Defaults to false (only required tiles are fetched).
   */
  bool fetches_optional MLN_BINDING(
    "mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_FETCHES_OPTIONAL"
  );
  /**
   * Default GeoJSON tile buffer width in pixels (default 128).
   * `buffer` * 8192 / `tile_size` must be at most 65535.
   */
  uint32_t buffer
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_BUFFER");
  /**
   * Default GeoJSON simplification tolerance in pixels (default 0.375).
   */
  double tolerance
    MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_TOLERANCE");
  /**
   * Default whether to cut GeoJSON geometry at the outer edge of a tile's
   * margin (default false).
   */
  bool clip MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_CLIP");
  /**
   * Default whether to wrap GeoJSON geometry across the antimeridian
   * (default false).
   */
  bool wrap MLN_BINDING("mask=fields;bit=MLN_PLUGIN_SOURCE_TYPE_OPTION_WRAP");
} mln_plugin_source_type_options;

/** Details of a tile fetch requested from a plugin source. */
typedef struct mln_plugin_tile_fetch_info {
  uint32_t size;
  /** The source's ID in the map's style. */
  mln_buffer_view source_id;
  /** Raw JSON of the source object from the style. */
  mln_buffer_view options_json MLN_BINDING("encoding=json");
  /** Tile coordinates (z, x, y), using the source's `scheme`. */
  mln_canonical_tile_id tile_id;
  /** How urgently the map needs the tile. */
  mln_plugin_tile_necessity necessity;
} mln_plugin_tile_fetch_info;

/** Details of a tile fetch cancelled by the map. */
typedef struct mln_plugin_tile_cancel_info {
  uint32_t size;
  /** The source's ID in the map's style. */
  mln_buffer_view source_id;
  /** Raw JSON of the source object from the style. */
  mln_buffer_view options_json MLN_BINDING("encoding=json");
  /** Tile coordinates (z, x, y), using the source's `scheme`. */
  mln_canonical_tile_id tile_id;
} mln_plugin_tile_cancel_info;

/**
 * Asks a plugin source to load a tile.
 *
 * Answer `request` now or later from any thread with one of the
 * `mln_tile_request_*` functions. Releasing `request` without an answer fails
 * the tile load.
 *
 * Lifetimes:
 * `info` and the views it holds stay valid until the callback returns. The
 * callback owns `request`.
 */
typedef void (*mln_plugin_source_fetch_tile_callback)(
  void* user_data, const mln_plugin_tile_fetch_info* info,
  mln_tile_request request MLN_BINDING("ownership=owned")
);

/**
 * Reports that the map no longer needs a previously requested tile.
 *
 * Lifetimes:
 * `info` and the views it holds stay valid until the callback returns.
 */
typedef void (*mln_plugin_source_cancel_tile_callback)(
  void* user_data, const mln_plugin_tile_cancel_info* info
);

/**
 * Callback registration for a plugin source type, passed to
 * mln_registry_builder_register_source_type().
 *
 * Pass MLN_HANDLE_NULL for `queue` to invoke callbacks directly on a library
 * thread, or pass an `mln_delivery_queue` to enqueue callbacks and
 * `release_user_data` onto that queue.
 */
typedef struct mln_plugin_source_handler {
  uint32_t size;
  mln_plugin_source_fetch_tile_callback fetch_tile;
  mln_plugin_source_cancel_tile_callback cancel_tile
    MLN_BINDING("nullable=true");
  void* user_data MLN_BINDING("kind=context");
  mln_user_data_release release_user_data;
  mln_delivery_queue queue MLN_BINDING("kind=delivery_queue");
} mln_plugin_source_handler MLN_BINDING(
  "kind=callback_registration;release=release_user_data"
);

/**
 * Registers an asynchronous plugin source type on `builder`.
 *
 * Validation and duplicate-name checks run before any process-lifetime state
 * is allocated.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT if `options` or `handler` is invalid.
 * - MLN_STATUS_INVALID_STATE if `builder` has already been built.
 * - MLN_STATUS_ALREADY_EXISTS if a source type with the same name is already
 *   registered on `builder`.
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
 * Answers a geometry tile request with UTF-8 GeoJSON.
 *
 * `json` may be a GeoJSON FeatureCollection, Feature, or Geometry, and is cut
 * into tile coordinates in the map's active world projection using the
 * source's GeoJSON tiling options.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `request` belongs to a non-geometry
 *   source, `json` is not valid GeoJSON, or `times` is malformed.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_geojson(
  mln_tile_request request, mln_buffer_view json MLN_BINDING("encoding=json"),
  const mln_plugin_tile_times* times MLN_BINDING("nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Answers a geometry tile request with Mapbox Vector Tile bytes.
 *
 * Empty `bytes` delivers an empty tile.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `request` belongs to a non-geometry
 *   source or `times` is malformed.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_mvt(
  mln_tile_request request, mln_buffer_view bytes MLN_BINDING("encoding=bytes"),
  const mln_plugin_tile_times* times MLN_BINDING("nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Answers a geometry tile request with MapLibre Tile bytes.
 *
 * Empty `bytes` delivers an empty tile. FastPFOR decoding follows the map's
 * `fast_pfor_enabled` option.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `request` belongs to a non-geometry
 *   source or `times` is malformed.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_mlt(
  mln_tile_request request, mln_buffer_view bytes MLN_BINDING("encoding=bytes"),
  const mln_plugin_tile_times* times MLN_BINDING("nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Answers a raster or raster-dem tile request with encoded image bytes
 * (PNG, JPEG, or WebP).
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `request` belongs to a geometry source,
 *   `bytes` is empty, or `times` is malformed.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_encoded_image(
  mln_tile_request request, mln_buffer_view bytes MLN_BINDING("encoding=bytes"),
  const mln_plugin_tile_times* times MLN_BINDING("nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Answers a tile request of any source kind with an empty tile.
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_empty(
  mln_tile_request request,
  const mln_plugin_tile_times* times MLN_BINDING("nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Answers a tile request of any source kind as missing (the source has no data
 * at this tile ID, allowing the map to fall back to ancestor tiles).
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_deliver_missing(
  mln_tile_request request, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Fails a tile request with `message`.
 *
 * When `retrying` is true, the map marks the tile eligible for retry (for
 * example before a still frame).
 *
 * Lifetimes:
 * The call ends `request` whatever it returns.
 */
MLN_BINDING("consumes=always")
MLN_API mln_status mln_tile_request_fail(
  mln_tile_request request, mln_buffer_view message, bool retrying,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Releases a tile request without answering it, failing the tile load.
 */
MLN_API void mln_tile_request_release(mln_tile_request request) MLN_NOEXCEPT;

/**
 * Makes a plugin source ask for a tile again when the map needs it.
 *
 * `tile_id` uses the source's configured `scheme`.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when `tile_id` is out of range or the source
 *   named `source_id` is not a plugin source.
 */
MLN_BINDING("execution=command")
MLN_API mln_status mln_map_invalidate_source_tile(
  mln_map map, mln_buffer_view source_id, mln_canonical_tile_id tile_id,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Makes a plugin source ask again for the tiles intersecting `bounds` that the
 * map still needs.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when `bounds` is invalid or the source named
 *   `source_id` is not a plugin source.
 */
MLN_BINDING("execution=command")
MLN_API mln_status mln_map_invalidate_source_region(
  mln_map map, mln_buffer_view source_id, mln_lat_lng_bounds bounds,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Clears all live and cached tiles of a plugin source so they load anew.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_ARGUMENT when the source named `source_id` is not a
 *   plugin source.
 */
MLN_BINDING("execution=command")
MLN_API mln_status mln_map_clear_source_tiles(
  mln_map map, mln_buffer_view source_id, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

// NOLINTEND(modernize-use-using,modernize-use-trailing-return-type)

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_PLUGIN_SOURCE_H
