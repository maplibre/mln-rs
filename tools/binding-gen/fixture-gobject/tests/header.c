/* Compiles the generated header with every warning as an error, and calls a
 * constructor, a method and a getter through it, as a C host would. */

#include <stdio.h>
#include <string.h>

#include "maplibre-gobject-fixture.h"

int main(void) {
  g_autoptr(GError) error = NULL;
  g_autoptr(MapLibreRuntimeOptions) options = maplibre_runtime_options_new();
  g_object_set(options, "cache-path", "cache.db", NULL);
  g_autoptr(MapLibreRuntime) runtime = maplibre_runtime_new(options, &error);
  if (runtime == NULL) {
    fprintf(stderr, "maplibre_runtime_new: %s\n", error->message);
    return 1;
  }
  g_autoptr(MapLibreRuntimeInfo) info =
    maplibre_runtime_get_info(runtime, &error);
  if (
    info == NULL ||
    g_strcmp0(maplibre_runtime_info_get_cache_path(info), "cache.db") != 0
  ) {
    fprintf(stderr, "maplibre_runtime_get_info: the cache path differs\n");
    return 1;
  }
  MapLibreLatLng center = {.latitude = 1.5, .longitude = -2};
  g_autoptr(MapLibreSurface) surface =
    maplibre_surface_new_anchored(&center, &error);
  g_autoptr(MapLibreMap) map =
    maplibre_runtime_create_map(runtime, surface, &error);
  if (map == NULL) {
    fprintf(stderr, "maplibre_runtime_create_map: %s\n", error->message);
    return 1;
  }
  if (
    maplibre_map_follow(map, map, &error) ||
    !g_error_matches(error, MAPLIBRE_ERROR, MAPLIBRE_ERROR_INVALID_ARGUMENT)
  ) {
    fprintf(
      stderr, "maplibre_map_follow: no MAPLIBRE_ERROR_INVALID_ARGUMENT\n"
    );
    return 1;
  }
  return 0;
}
