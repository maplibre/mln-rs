#ifndef MLN_NATIVE_TESTS_STYLE_H
#define MLN_NATIVE_TESTS_STYLE_H

// Helpers for the style suites: stepped frames, feature queries whose borrowed
// results are copied out, local resources served through a resource provider,
// and copied layer listings.

#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "env.h"
#include "maplibre_native_c.h"
#include "render.h"
#include "resources.h"
#include "status.h"
#include "unity.h"
#include "wait.h"

#ifdef __cplusplus
extern "C" {
#endif

// The image and its pixels borrow the reply until rpc is reused or closed.
mln_view_option_style_image_info mln_test_style_image(
  mln_test_rpc* rpc, mln_map map, const char* id
);
bool mln_test_has_image(mln_map map, const char* id);

// A GeoJSON source with no features, for cases that need a source to exist.
#define MLN_TEST_EMPTY_GEOJSON_SOURCE                               \
  "{\"type\":\"geojson\",\"data\":{\"type\":\"FeatureCollection\"," \
  "\"features\":[]}}"

// Requests one frame that renders whether or not the map changed, services the
// fixture until that frame's result arrives, and returns its
// mln_msg_frame_disposition.
uint32_t mln_test_style_render_frame(const mln_test_render_fixture* fixture);

// Renders frames until `ready(context)` holds after one of them, and reports
// whether it held before the default deadline. Each step waits on a frame
// result, never on elapsed time.
bool mln_test_style_render_until(
  const mln_test_render_fixture* fixture, bool (*ready)(void* context),
  void* context, const char* what
);

// Copies of the features a query returned, each string null-terminated. A
// query that returns more than MLN_TEST_FEATURE_CAPACITY features, a string
// longer than its buffer, or lent text without its NUL terminator fails the
// test. A source query fills only feature and source_layer_id.
#define MLN_TEST_FEATURE_CAPACITY 8

typedef struct mln_test_feature {
  char feature[512];
  char layer_id[64];
  char source_id[64];
  char source_layer_id[64];
  char state[256];
  bool has_state;
} mln_test_feature;

typedef struct mln_test_feature_list {
  mln_status status;
  size_t count;
  mln_test_feature features[MLN_TEST_FEATURE_CAPACITY];
} mln_test_feature_list;

// Queries every feature rendered inside the fixture's whole viewport.
mln_test_feature_list mln_test_style_query_rendered(
  const mln_test_render_fixture* fixture
);

// Queries the features rendered along `geometry` with `options`, which may be
// null.
mln_test_feature_list mln_test_style_query_rendered_with(
  const mln_test_render_fixture* fixture,
  const mln_msg_query_geometry* geometry, const mln_msg_query_options* options
);

// Queries the features `source_id` holds. `source_layer` names the one source
// layer to read from a vector source, or is null for any other source.
mln_test_feature_list mln_test_style_query_source(
  const mln_test_render_fixture* fixture, const char* source_id,
  const char* source_layer
);

// The same with the caller's options, which may be null.
mln_test_feature_list mln_test_style_query_source_with(
  const mln_test_render_fixture* fixture, const char* source_id,
  const mln_msg_query_options* options
);

// One resource that mln_test_style_serve() answers. `requests` counts the
// requests for `url`. The provider counts and pulses before it completes a
// request, so a case that observes the response also observes the count.
typedef struct mln_test_style_route {
  const char* url;
  const char* body;
  atomic_int requests;
} mln_test_style_route;

typedef struct mln_test_style_server {
  mln_test_host host;
  mln_test_style_route* routes;
  size_t count;
} mln_test_style_server;

// Close the server's host before freeing the routes.
void mln_test_style_serve(
  mln_test_style_server* server, mln_runtime runtime,
  mln_test_style_route* routes, size_t route_count
);

// Copies of the layers a list query returned, each string null-terminated. A
// list longer than MLN_TEST_STYLE_LIST_CAPACITY, or a string longer than its
// buffer, fails the test.
#define MLN_TEST_STYLE_LIST_CAPACITY 8

typedef struct mln_test_style_entry {
  char id[64];
  char type[32];
  char source_id[64];
  char source_layer[64];
  double min_zoom;
  double max_zoom;
  bool visible;
} mln_test_style_entry;

typedef struct mln_test_style_list {
  mln_status status;
  size_t count;
  mln_test_style_entry entries[MLN_TEST_STYLE_LIST_CAPACITY];
} mln_test_style_list;

// Lists the style layers in drawing order.
mln_test_style_list mln_test_style_list_layers(mln_map map);

// Reads the source `id` of the map's style as JSON into `out`, null-terminated,
// and reports whether the style has the source. A source whose JSON is longer
// than `capacity - 1` bytes fails the test.
bool mln_test_style_read_source(
  mln_map map, const char* id, char* out, size_t capacity
);

// Whether the map's style has the source `id`.
bool mln_test_style_source_exists(mln_map map, const char* id);

#ifdef __cplusplus
}
#endif

#endif
