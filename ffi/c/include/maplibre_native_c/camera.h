/**
 * @file maplibre_native_c/camera.h
 * Move the camera, and set how the map shows and limits its view.
 */

#ifndef MAPLIBRE_NATIVE_C_CAMERA_H
#define MAPLIBRE_NATIVE_C_CAMERA_H

#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "completion.h"
#include "map.h"
#include "style.h"

#ifdef __cplusplus
extern "C" {
#endif

/** Logs debugging information about the map's style and sources. */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_dump_debug_logs(
  mln_map map, const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;
/**
 * Sets how the map orients and constrains its view.
 *
 * Settings that `options` doesn't set keep their current values.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_set_viewport_options(
  mln_map map, const mln_map_viewport_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;
/**
 * Sets how the map chooses which tiles to load, and at what detail.
 *
 * Settings that `options` doesn't set keep their current values.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_set_tile_options(
  mln_map map, const mln_map_tile_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Moves the camera, at once or with an animation, and completes once the
 * change ends.
 *
 * Camera fields that `options` doesn't set keep their values, and the change
 * stops any running animation of the fields that it sets. A jump ends as soon
 * as the camera moves. `animation` may be null for no animation options.
 *
 * Completes with an mln_camera_transition_end once the change ends, or with
 * the error of a change that the map can't apply.
 */
MLN_BINDING("execution=command;result=mln_camera_transition_end")
MLN_API mln_status mln_map_update_camera(
  mln_map map, mln_camera_update_mode mode,
  const mln_camera_options* options MLN_BINDING("nullable=true"),
  const mln_animation_options* animation MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Moves the camera relative to where it is.
 *
 * `delta` can pan the map's content by an offset on the screen, scale the zoom,
 * and add to the bearing and pitch. An anchor keeps one screen point in place
 * while the scale, bearing, or pitch changes. An anchor needs one of those
 * changes, and combines with an offset only when the delta has no animation.
 * The function completes as mln_map_update_camera() does.
 *
 * A delta that replaces an animated one starts from where that animation left
 * the camera, so the rest of the replaced change never happens. To reach an
 * exact camera, use mln_map_update_camera().
 */
MLN_BINDING("execution=command;result=mln_camera_transition_end")
MLN_API mln_status mln_map_apply_camera_delta(
  mln_map map, const mln_camera_delta* delta MLN_BINDING("nullable=true"),
  const mln_animation_options* animation MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Stops every running camera animation where it is.
 *
 * The camera command of each stopped animation completes with
 * MLN_CAMERA_TRANSITION_OUTCOME_CANCELLED.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_cancel_camera_transitions(
  mln_map map, const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Stops the running camera animations whose animation options set
 * `transition_id`.
 *
 * Other animations keep running. The camera command of each stopped animation
 * completes with MLN_CAMERA_TRANSITION_OUTCOME_CANCELLED.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_cancel_camera_transitions_with_id(
  mln_map map, uint64_t transition_id, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the map's camera.
 *
 * The query reads the camera after the map applies the commands sent before
 * it.
 */
MLN_BINDING("execution=query;result=mln_camera_query_result")
MLN_API mln_status mln_map_get_camera(
  mln_map map, const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Computes a camera that fits `bounds` in the map's view.
 *
 * The camera sets the center, zoom, padding, bearing, and pitch, so moving to
 * it shows the view that it fits. Its zoom stays within the map's zoom limits.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area.
 */
MLN_BINDING("execution=query;result=mln_camera_options")
MLN_API mln_status mln_map_camera_for_lat_lng_bounds(
  mln_map map, mln_lat_lng_bounds bounds,
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Computes a camera that fits `coordinates` in the map's view.
 *
 * `coordinates` must not be empty. The camera is as
 * mln_map_camera_for_lat_lng_bounds() describes.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area.
 */
MLN_BINDING("execution=query;result=mln_camera_options")
MLN_API mln_status mln_map_camera_for_lat_lngs(
  mln_map map,
  const mln_lat_lng* coordinates MLN_BINDING("length=coordinate_count"),
  size_t coordinate_count,
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Computes a camera that fits a GeoJSON geometry in the map's view.
 *
 * `geometry` is a GeoJSON geometry object with at least one coordinate, not a
 * feature. The camera is as mln_map_camera_for_lat_lng_bounds() describes.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area.
 */
MLN_BINDING("execution=query;result=mln_camera_options")
MLN_API mln_status mln_map_camera_for_geometry(
  mln_map map, mln_buffer_view geometry MLN_BINDING("encoding=json"),
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Computes the camera that shows exactly one tile on a square map.
 *
 * Jump a map in MLN_MAP_MODE_TILE to the camera to render `tile`, where
 * `logical_size` is the map's size. The camera centers the tile, zooms until
 * the tile fills the map, and looks straight down with north up and no
 * padding. The map keeps its camera within its zoom limits, so for a deep
 * tile, raise the maximum zoom past the camera's with mln_map_set_bounds().
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `logical_size` isn't square, or is wider
 *   than 512 pixels. For denser tiles, raise the map's scale factor instead.
 * - MLN_STATUS_INVALID_ARGUMENT when `tile.x` or `tile.y` isn't less than 2 to
 *   the power `tile.z`, or when the tile can't fill the map at a zoom from 0
 *   to 25.5, as for tile 0/0/0 on a 256-pixel map.
 */
MLN_API mln_status mln_camera_for_tile(
  mln_canonical_tile_id tile, mln_logical_size logical_size,
  mln_camera_options* out_camera MLN_BINDING("direction=out"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Moves the camera to fit `bounds` in the map's view, at once or with an
 * animation.
 *
 * The camera is the one that mln_map_camera_for_lat_lng_bounds() computes
 * after the commands sent before this one apply. Animations of the padding,
 * bearing, and pitch that `fit_options` doesn't set keep running, unless the
 * change's center stops them, as MLN_CAMERA_TRANSITION_OUTCOME_REPLACED
 * describes. The function completes as mln_map_update_camera() does.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area. The camera doesn't move.
 */
MLN_BINDING("execution=command;result=mln_camera_transition_end")
MLN_API mln_status mln_map_fit_camera_to_lat_lng_bounds(
  mln_map map, mln_lat_lng_bounds bounds, mln_camera_update_mode mode,
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_animation_options* animation MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Moves the camera to fit `coordinates` in the map's view, at once or with an
 * animation.
 *
 * `coordinates` must not be empty. The camera is the one that
 * mln_map_camera_for_lat_lngs() computes after the commands sent before this
 * one apply. The function completes as mln_map_update_camera() does.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area. The camera doesn't move.
 */
MLN_BINDING("execution=command;result=mln_camera_transition_end")
MLN_API mln_status mln_map_fit_camera_to_lat_lngs(
  mln_map map,
  const mln_lat_lng* coordinates MLN_BINDING("length=coordinate_count"),
  size_t coordinate_count, mln_camera_update_mode mode,
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_animation_options* animation MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Moves the camera to fit a GeoJSON geometry in the map's view, at once or with
 * an animation.
 *
 * `geometry` is a GeoJSON geometry object with at least one coordinate, not a
 * feature. The camera is the one that mln_map_camera_for_geometry() computes
 * after the commands sent before this one apply. The function completes as
 * mln_map_update_camera() does.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT when the padding and margin leave no room for
 *   the area. The camera doesn't move.
 */
MLN_BINDING("execution=command;result=mln_camera_transition_end")
MLN_API mln_status mln_map_fit_camera_to_geometry(
  mln_map map, mln_buffer_view geometry MLN_BINDING("encoding=json"),
  mln_camera_update_mode mode,
  const mln_camera_fit_options* fit_options MLN_BINDING("nullable=true"),
  const mln_animation_options* animation MLN_BINDING("nullable=true"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Computes the area that the map would show with a camera.
 *
 * Camera fields that `options` doesn't set come from the map's camera. The
 * longitudes can fall outside -180 to 180, so a view across the antimeridian
 * gives one continuous range.
 */
MLN_BINDING("execution=query;result=mln_lat_lng_bounds")
MLN_API mln_status mln_map_lat_lng_bounds_for_camera(
  mln_map map, const mln_camera_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Limits the camera's center to an area, and its zoom and pitch to ranges.
 *
 * Limits that `options` doesn't set keep their current values. When the camera
 * is outside the new limits, it moves inside them.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_ARGUMENT, changing nothing, when the minimum zoom would
 *   be above the maximum zoom, the minimum pitch above the maximum pitch, or
 *   the maximum zoom below the lowest zoom the map can show at its size.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_set_bounds(
  mln_map map, const mln_bound_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Places the camera at a position and orientation in space.
 *
 * The map adjusts them to a camera that it can show. It stops running camera
 * animations first, and their camera commands complete with
 * MLN_CAMERA_TRANSITION_OUTCOME_CANCELLED.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_set_free_camera_options(
  mln_map map, const mln_free_camera_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Sets whether the map draws in perspective or axonometric projection, and how
 * much it skews the view.
 *
 * Settings that `options` doesn't set keep their current values.
 */
MLN_BINDING("execution=command;result=mln_map_update")
MLN_API mln_status mln_map_set_projection_mode(
  mln_map map, const mln_projection_mode_options* options,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_CAMERA_H
