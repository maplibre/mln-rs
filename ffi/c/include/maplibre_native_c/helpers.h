/**
 * @file maplibre_native_c/helpers.h
 * Inline helpers for C callers over the generated headers' types.
 *
 * Each language binding has its own, so the binding generators skip them.
 */

#ifndef MAPLIBRE_NATIVE_C_HELPERS_H
#define MAPLIBRE_NATIVE_C_HELPERS_H

#include "map.h"

#ifdef __cplusplus
extern "C" {
#endif

#ifndef MLN_BINDGEN

/**
 * Makes camera options that set every member of `camera`.
 *
 * The options don't set `anchor`.
 */
static inline mln_camera_options mln_camera_to_options(mln_camera camera) {
  mln_camera_options options;
  options.size = sizeof(options);
  options.fields = MLN_CAMERA_OPTION_CENTER |
                   MLN_CAMERA_OPTION_CENTER_ALTITUDE |
                   MLN_CAMERA_OPTION_PADDING | MLN_CAMERA_OPTION_ZOOM |
                   MLN_CAMERA_OPTION_BEARING | MLN_CAMERA_OPTION_PITCH |
                   MLN_CAMERA_OPTION_ROLL | MLN_CAMERA_OPTION_FIELD_OF_VIEW;
  options.center = camera.center;
  options.center_altitude = camera.center_altitude;
  options.padding = camera.padding;
  options.anchor.x = 0.0;
  options.anchor.y = 0.0;
  options.zoom = camera.zoom;
  options.bearing = camera.bearing;
  options.pitch = camera.pitch;
  options.roll = camera.roll;
  options.field_of_view = camera.field_of_view;
  return options;
}

#endif  // MLN_BINDGEN

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_HELPERS_H
