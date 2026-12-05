// Helpers for C callers. Each binding generates its own, so the generator
// skips these.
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
