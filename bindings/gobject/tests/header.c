/* Compiles maplibre-gobject.h with every warning as an error, and calls a
 * constructor, a synchronous method and an error through it, as a C host
 * would. */

#include <stdio.h>

#include "maplibre-gobject.h"

int main(void) {
  g_autoptr(GError) error = NULL;
  g_autoptr(MapLibreRuntime) runtime = maplibre_runtime_create(NULL, &error);
  if (runtime == NULL) {
    fprintf(stderr, "maplibre_runtime_create: %s\n", error->message);
    return 1;
  }
  g_autoptr(GVariant) expression =
    g_variant_ref_sink(g_variant_new_parsed("[<'+'>, <int64 1>, <int64 2>]"));
  g_autoptr(MapLibreStyleExpression) sum =
    maplibre_style_expression_create(expression, NULL, &error);
  if (sum == NULL) {
    fprintf(stderr, "maplibre_style_expression_create: %s\n", error->message);
    return 1;
  }
  g_autoptr(GVariant) value =
    maplibre_style_expression_evaluate(sum, NULL, &error);
  if (value == NULL || g_variant_get_double(value) != 3) {
    fprintf(stderr, "maplibre_style_expression_evaluate: not 3\n");
    return 1;
  }
  g_autoptr(GVariant) unknown =
    g_variant_ref_sink(g_variant_new_parsed("[<'nope'>]"));
  g_autoptr(MapLibreStyleExpression) failed =
    maplibre_style_expression_create(unknown, NULL, &error);
  if (
    failed != NULL ||
    !g_error_matches(error, MAPLIBRE_ERROR, MAPLIBRE_ERROR_INVALID_ARGUMENT)
  ) {
    fprintf(stderr, "maplibre_style_expression_create: no error\n");
    return 1;
  }
  if (!maplibre_runtime_dispose(runtime, NULL)) {
    fprintf(stderr, "maplibre_runtime_dispose: failed\n");
    return 1;
  }
  return 0;
}
