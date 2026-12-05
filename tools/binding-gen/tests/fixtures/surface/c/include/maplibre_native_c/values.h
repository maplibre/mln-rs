/**
 * @file maplibre_native_c/values.h
 * Values of every shape.
 */

#ifndef MAPLIBRE_NATIVE_C_VALUES_H
#define MAPLIBRE_NATIVE_C_VALUES_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "completion.h"
#include "web.h"

#ifdef __cplusplus
extern "C" {
#endif

/** A point on the map. */
typedef struct mln_lat_lng {
  double latitude;
  double longitude;
} mln_lat_lng;

/** A bit of mln_debug_overlay_flags. */
typedef enum mln_debug_overlay_flag : uint64_t {
  /** The borders of each tile. */
  MLN_DEBUG_OVERLAY_FLAG_TILE_BORDERS = 1ULL << 0,
  MLN_DEBUG_OVERLAY_FLAG_COLLISION = 1ULL << 40,
  /** Every overlay. */
  MLN_DEBUG_OVERLAY_FLAG_ALL = MLN_DEBUG_OVERLAY_FLAG_TILE_BORDERS |
    MLN_DEBUG_OVERLAY_FLAG_COLLISION,
} mln_debug_overlay_flag;

/** The overlays that show how the map draws, each a bit of its own. */
typedef uint64_t mln_debug_overlay_flags;

/** The fields that mln_edges sets. */
typedef enum mln_edge_field : uint32_t {
  MLN_EDGE_TOP = 1U << 0,
  MLN_EDGE_BOTTOM = 1U << 1,
} mln_edge_field;

/** A set of mln_edge_field bits. */
typedef uint32_t mln_edge_fields;

/** Space around the map's center, in pixels. */
typedef struct mln_edges {
  mln_edge_fields fields;
  double top;
  double bottom;
} mln_edges;

/** The kind of a mln_surface. */
typedef enum mln_surface_kind : uint32_t {
  /** Nowhere, until it gets a surface. */
  MLN_SURFACE_KIND_DETACHED = 0,
  /** Around a point. */
  MLN_SURFACE_KIND_ANCHORED = 1,
} mln_surface_kind;

/** The data of a mln_surface, which its kind selects. */
typedef union mln_surface_data {
  mln_lat_lng anchored;
} mln_surface_data;

/** Where a map draws. */
typedef struct mln_surface {
  uint32_t size;
  mln_surface_kind kind;
  mln_surface_data data;
} mln_surface;

/** The fields that mln_camera_options sets. */
typedef enum mln_camera_option_field : uint32_t {
  /** Where the camera looks, or none to keep its center. */
  MLN_CAMERA_OPTION_CENTER = 1U << 0,
  /** Where the map draws from now on, or none to keep its surface. */
  MLN_CAMERA_OPTION_SURFACE = 1U << 1,
} mln_camera_option_field;

/** A set of mln_camera_option_field bits. */
typedef uint32_t mln_camera_option_fields;

/** How the camera moves. */
typedef struct mln_camera_options {
  uint32_t size;
  mln_camera_option_fields fields;
  /** Where the camera looks, or none to keep its center. */
  mln_lat_lng center;
  mln_edges padding;
  /** Where the map draws from now on, or none to keep its surface. */
  mln_surface surface;
} mln_camera_options;

/** The fields that mln_padding_options sets. */
typedef enum mln_padding_option_field : uint32_t {
  /** The camera's padding. */
  MLN_PADDING_OPTION_EDGES = 1U << 0,
  /**
   * The zooms at which the padding applies, of which the map keeps the first as
   * its zoom.
   */
  MLN_PADDING_OPTION_ZOOMS = 1U << 1,
} mln_padding_option_field;

/** A set of mln_padding_option_field bits. */
typedef uint32_t mln_padding_option_fields;

/** How the camera is padded, each setting given or kept. */
typedef struct mln_padding_options {
  uint32_t size;
  mln_padding_option_fields fields;
  /** The camera's padding. */
  mln_edges edges;
  /**
   * The zooms at which the padding applies, of which the map keeps the first as
   * its zoom.
   */
  const double* zooms;
  size_t zoom_count;
} mln_padding_options;

/** The fields that mln_source_state sets. */
typedef enum mln_source_state_field : uint32_t {
  /** The zoom that the source has loaded, if any. */
  MLN_SOURCE_STATE_ZOOM = 1U << 0,
} mln_source_state_field;

/** A set of mln_source_state_field bits. */
typedef uint32_t mln_source_state_fields;

/** What a source reports about itself. */
typedef struct mln_source_state {
  mln_source_state_fields fields;
  /** The zoom that the source has loaded, if any. */
  double zoom;
  /** Why the source failed, or none. */
  mln_status error;
} mln_source_state;

/** What a map shows and follows. */
typedef struct mln_map_status {
  uint32_t size;
  /** Where the map draws. */
  mln_surface surface;
  /** The map that this one follows, if any. */
  mln_map leader;
} mln_map_status;

/** A window of the host's that a map draws into, by its platform's objects. */
typedef struct mln_native_window {
  uint32_t size;
  /** The window. */
  void* window;
  /** The window's display, or none for the platform's default one. */
  void* display;
  /** The texture that the window shows, or none. */
  uint32_t texture;
  /** The canvas of the window's page, or none. */
  mln_web_object canvas;
} mln_native_window;

/** Creates a map. */
MLN_API mln_status mln_map_new(
  const mln_surface* surface, mln_map* out_map, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases a mln_map. */
MLN_API void mln_map_release(mln_map map) MLN_NOEXCEPT;

/** Moves the camera. */
MLN_API mln_status mln_map_jump_to(
  mln_map map, const mln_camera_options* options, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Pads the camera as mln_padding_options say. */
MLN_API mln_status mln_map_pad(
  mln_map map, const mln_padding_options* options,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Centers the map, or keeps its center for none, at a zoom, or its zoom for
 * none, and shows overlays, or keeps its overlays for none.
 */
MLN_API mln_status mln_map_set_center(
  mln_map map, const mln_lat_lng* center, const double* zoom,
  const mln_debug_overlay_flags* overlays, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Reads the map's center. */
MLN_API mln_status mln_map_get_center(
  mln_map map, mln_lat_lng* out_coordinate, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Reads the map's zoom, if it has one. */
MLN_API mln_status mln_map_get_zoom(
  mln_map map, double* out_zoom, bool* out_has_zoom,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Reads the overlays that the map shows. */
MLN_API mln_status mln_map_get_debug(
  mln_map map, mln_debug_overlay_flags* out_overlays,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads a source's state, or none when the map has no such source.
 *
 * Lifetimes:
 * The library uses `id` only until the function returns.
 */
MLN_API mln_status mln_map_get_source_state(
  mln_map map, mln_buffer_view id, mln_source_state* out_state,
  bool* out_has_state, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Reads where the map draws. */
MLN_API mln_status mln_map_get_surface(
  mln_map map, mln_surface* out_surface, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Reads how the camera was last moved, as mln_map_jump_to() takes it. */
MLN_API mln_status mln_map_get_camera(
  mln_map map, mln_camera_options* out_options, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads how the camera was last moved, as mln_map_get_camera() does, once the
 * map has applied its earlier commands.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to one
 * `mln_camera_options`, which stays valid until the callback returns.
 */
MLN_API mln_status mln_map_read_camera(
  mln_map map, const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads what the map shows and follows.
 *
 * Lifetimes:
 * What `out_status` points to stays valid until this thread's next call of this
 * function with the same `map`, or until `map` is released; calls on other
 * threads leave it alone. So do the handles that it holds, which the caller
 * doesn't release.
 */
MLN_API mln_status mln_map_get_status(
  mln_map map, mln_map_status* out_status, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the map that this one follows, if any.
 *
 * Lifetimes:
 * On success, `out_map`, unless 0 for none, is a new handle, which the caller
 * releases with mln_map_release().
 */
MLN_API mln_status mln_map_get_leader(
  mln_map map, mln_map* out_map, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Follows another map, or stops following for none.
 *
 * Lifetimes:
 * The library uses `leader` only until the function returns.
 */
MLN_API mln_status mln_map_follow(
  mln_map map, mln_map leader, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Draws into a window from now on. */
MLN_API mln_status mln_map_set_window(
  mln_map map, const mln_native_window* window, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the window that the map draws into.
 *
 * Returns:
 * - MLN_STATUS_NOT_FOUND when the map has no window.
 */
MLN_API mln_status mln_map_get_window(
  mln_map map, mln_native_window* out_window, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** The most maps at once. */
MLN_API uint32_t mln_values_max_maps(void) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_VALUES_H
