// Offline regions, with downloads that a resource provider serves.

#if defined(_WIN32)
#include <io.h>
#include <sys/stat.h>
#else
#include <sys/stat.h>
#endif

#include "support/resources.h"
#include "support/test_support.h"

static const char offline_style_url[] = "custom://offline/style.json";
static const char offline_tile_url[] = "custom://offline/tiles/0/0/0.pbf";
static const char offline_style_json[] =
  "{\"version\":8,\"sources\":{\"tiles\":{\"type\":\"vector\",\"tiles\":"
  "[\"custom://offline/tiles/{z}/{x}/{y}.pbf\"],\"minzoom\":0,\"maxzoom\":0}},"
  "\"layers\":[{\"id\":\"fill\",\"type\":\"fill\",\"source\":\"tiles\","
  "\"source-layer\":\"any\"}]}";
static const char line_geometry[] =
  "{\"type\":\"LineString\",\"coordinates\":[[2,1],[4,3]]}";

static mln_msg_region_definition tile_definition(void) {
  return (mln_msg_region_definition){
    .style_url = mln_buffer_view_from_cstr(offline_style_url),
    .min_zoom = 0.0,
    .max_zoom = 0.0,
    .pixel_ratio = 2.0F,
    .include_ideographs = true,
    .shape.kind = MLN_REGION_SHAPE_TILE_PYRAMID,
    .shape.data.tile_pyramid_value = {
      .southwest = {.latitude = 1.0, .longitude = 2.0},
      .northeast = {.latitude = 3.0, .longitude = 4.0},
    },
  };
}

static mln_msg_region_definition geometry_definition(void) {
  return (mln_msg_region_definition){
    .style_url = mln_buffer_view_from_cstr(offline_style_url),
    .min_zoom = 5.0,
    .max_zoom = 6.0,
    .pixel_ratio = 1.0F,
    .include_ideographs = false,
    .shape.kind = MLN_REGION_SHAPE_GEOMETRY,
    .shape.data.geometry_value = MLN_BUFFER_LITERAL(line_geometry),
  };
}

static mln_status submit_region(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_create_region input = {
    .definition = *(const mln_msg_region_definition*)descriptor
  };
  const mln_status status = mln_rpc_create_offline_region(
    &rpc.client, *(const mln_runtime*)context, input, rpc.mailbox, 1, diagnostic
  );
  if (status == MLN_STATUS_OK) {
    mln_test_rpc_wait(&rpc);
    MLN_TEST_OK(rpc.reply.status);
  }
  mln_test_rpc_close(&rpc);
  return status;
}

static void with_unknown_type(void* descriptor) {
  ((mln_msg_region_definition*)descriptor)->shape.kind = 999;
}

static void pyramid_without_style(void* descriptor) {
  ((mln_msg_region_definition*)descriptor)->style_url =
    (mln_buffer_view){.data = NULL, .size = 1};
}

static void pyramid_with_inverted_bounds(void* descriptor) {
  mln_msg_region_definition* definition = descriptor;
  definition->shape.data.tile_pyramid_value.southwest.longitude = 5.0;
}

static void pyramid_with_inverted_zoom_range(void* descriptor) {
  mln_msg_region_definition* definition = descriptor;
  definition->min_zoom = 4.0;
  definition->max_zoom = 2.0;
}

static void as_geometry_without_style(void* descriptor) {
  mln_msg_region_definition* definition = descriptor;
  *definition = geometry_definition();
  definition->style_url = (mln_buffer_view){.data = NULL, .size = 1};
}

static void as_geometry_that_is_not_json(void* descriptor) {
  mln_msg_region_definition* definition = descriptor;
  *definition = geometry_definition();
  definition->shape.data.geometry_value = MLN_BUFFER_LITERAL("not json");
}

static const mln_test_validation_case definition_cases[] = {
  {"a tile pyramid", NULL, MLN_STATUS_OK, NULL},
  {"an unknown type", with_unknown_type, MLN_STATUS_INVALID_ARGUMENT, NULL},
  {"a pyramid without a style", pyramid_without_style,
   MLN_STATUS_INVALID_ARGUMENT, NULL},
  {"a pyramid with inverted bounds", pyramid_with_inverted_bounds,
   MLN_STATUS_INVALID_ARGUMENT, "bounds are invalid"},
  {"a pyramid with an inverted zoom range", pyramid_with_inverted_zoom_range,
   MLN_STATUS_INVALID_ARGUMENT, "zoom range is invalid"},
  {"a geometry without a style", as_geometry_without_style,
   MLN_STATUS_INVALID_ARGUMENT, NULL},
  {"a geometry that is not JSON", as_geometry_that_is_not_json,
   MLN_STATUS_INVALID_ARGUMENT, NULL},
};

static void offline_region_creation_validates_its_definition(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_msg_region_definition defaults = tile_definition();
  mln_test_run_validation_table(
    definition_cases, sizeof(definition_cases) / sizeof(definition_cases[0]),
    &defaults, sizeof(defaults), submit_region, &runtime
  );
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_create_region invalid = {
    .definition = defaults, .metadata = {NULL, 3}
  };
  MLN_TEST_INVALID(mln_rpc_create_offline_region(
    &rpc.client, runtime, invalid, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&rpc);
  mln_test_destroy_runtime(runtime);
}

// The decoded views borrow their strings and metadata from the drained reply.
typedef struct region_probe {
  mln_test_rpc rpc;
  size_t count;
  mln_msg_region regions[4];
} region_probe;

static void close_regions(region_probe* probe) {
  mln_test_rpc_close(&probe->rpc);
  free(probe);
}

static region_probe* read_regions(mln_test_rpc rpc, bool list) {
  region_probe* probe = calloc(1, sizeof(*probe));
  TEST_ASSERT_NOT_NULL(probe);
  probe->rpc = rpc;
  mln_test_rpc_wait(&probe->rpc);
  mln_test_rpc_expect(&probe->rpc, MLN_STATUS_OK, "");
  mln_buffer_view body = probe->rpc.reply.message;
  mln_wire_reader reader = {body.data, body.size};
  uint64_t count = 1;
  if (list) TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  TEST_ASSERT_LESS_OR_EQUAL_UINT64(4, count);
  probe->count = (size_t)count;
  for (size_t i = 0; i < probe->count; ++i) {
    TEST_ASSERT_TRUE(mln_wire_read_region(&reader, &probe->regions[i]));
  }
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  return probe;
}

static region_probe* create_region(
  mln_runtime runtime, const mln_msg_region_definition* definition,
  const uint8_t* metadata, size_t size
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_create_region input = {*definition, {metadata, size}};
  MLN_TEST_OK(mln_rpc_create_offline_region(
    &rpc.client, runtime, input, rpc.mailbox, 1, NULL
  ));
  return read_regions(rpc, false);
}

static region_probe* list_regions(mln_runtime runtime) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_offline_regions(&rpc.client, runtime, rpc.mailbox, 1, NULL)
  );
  return read_regions(rpc, true);
}

static region_probe* update_region(
  mln_runtime runtime, mln_msg_region_update update
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime, update, rpc.mailbox, 1, NULL
  ));
  return read_regions(rpc, false);
}

static region_probe* merge_database(mln_runtime runtime, const char* path) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_merge_offline_regions(
    &rpc.client, runtime, mln_buffer_view_from_cstr(path), rpc.mailbox, 1, NULL
  ));
  return read_regions(rpc, true);
}

static const mln_msg_region* find_region(
  const region_probe* probe, int64_t id
) {
  for (size_t i = 0; i < probe->count; ++i) {
    if (probe->regions[i].id == id) return &probe->regions[i];
  }
  return NULL;
}

static void expect_tile_region(
  const mln_msg_region* region, const uint8_t* metadata, size_t size
) {
  TEST_ASSERT_NOT_NULL(region);
  const mln_msg_region_definition def = region->definition;
  TEST_ASSERT_EQUAL_UINT32(MLN_REGION_SHAPE_TILE_PYRAMID, def.shape.kind);
  TEST_ASSERT_EQUAL_size_t(strlen(offline_style_url), def.style_url.size);
  TEST_ASSERT_EQUAL_MEMORY(
    offline_style_url, def.style_url.data, def.style_url.size
  );
  const mln_msg_geo_bounds bounds = def.shape.data.tile_pyramid_value;
  TEST_ASSERT_EQUAL_DOUBLE(1.0, bounds.southwest.latitude);
  TEST_ASSERT_EQUAL_DOUBLE(2.0, bounds.southwest.longitude);
  TEST_ASSERT_EQUAL_DOUBLE(3.0, bounds.northeast.latitude);
  TEST_ASSERT_EQUAL_DOUBLE(4.0, bounds.northeast.longitude);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, def.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, def.max_zoom);
  TEST_ASSERT_EQUAL_FLOAT(2.0F, def.pixel_ratio);
  TEST_ASSERT_TRUE(def.include_ideographs);
  TEST_ASSERT_EQUAL_size_t(size, region->metadata.size);
  if (size) TEST_ASSERT_EQUAL_MEMORY(metadata, region->metadata.data, size);
}

static mln_status get_region_status(
  mln_runtime runtime, int64_t id, mln_msg_region_status* status
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_offline_region_status(
    &rpc.client, runtime, id, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&rpc);
  const mln_status result = rpc.reply.status;
  if (result == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
    TEST_ASSERT_TRUE(mln_wire_read_region_status(&reader, status));
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
  }
  mln_test_rpc_close(&rpc);
  return result;
}

static void an_offline_region_lives_from_creation_to_deletion(void) {
  static const uint8_t metadata[] = {0, 255, 3};
  static const uint8_t updated_metadata[] = {9, 8};
  mln_runtime runtime = mln_test_create_runtime();

  const mln_msg_region_definition pyramid = tile_definition();
  region_probe* created = create_region(runtime, &pyramid, metadata, 3);
  TEST_ASSERT_GREATER_THAN_size_t(0, created->count);
  const int64_t id = created->regions[0].id;
  expect_tile_region(&created->regions[0], metadata, 3);
  close_regions(created);

  const mln_msg_region_definition geometry = geometry_definition();
  region_probe* shaped = create_region(runtime, &geometry, NULL, 0);
  const mln_msg_region shaped_region = shaped->regions[0];
  TEST_ASSERT_NOT_EQUAL_INT64(id, shaped_region.id);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_REGION_SHAPE_GEOMETRY, shaped_region.definition.shape.kind
  );
  const mln_buffer_view json =
    shaped_region.definition.shape.data.geometry_value;
  TEST_ASSERT_GREATER_THAN_size_t(0, json.size);
  char text[256] = {0};
  TEST_ASSERT_LESS_THAN_size_t(sizeof(text), json.size);
  memcpy(text, json.data, json.size);
  TEST_ASSERT_NOT_NULL(strstr(text, "LineString"));
  TEST_ASSERT_EQUAL_DOUBLE(5.0, shaped_region.definition.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(6.0, shaped_region.definition.max_zoom);
  TEST_ASSERT_EQUAL_size_t(0, shaped_region.metadata.size);
  close_regions(shaped);

  region_probe* listed = list_regions(runtime);
  TEST_ASSERT_GREATER_THAN_size_t(0, listed->count);
  expect_tile_region(find_region(listed, id), metadata, 3);
  TEST_ASSERT_NOT_NULL(find_region(listed, shaped_region.id));
  close_regions(listed);

  // An update without changes reads the region back.
  region_probe* fetched =
    update_region(runtime, (mln_msg_region_update){.id = id});
  expect_tile_region(&fetched->regions[0], metadata, 3);
  close_regions(fetched);

  region_probe* updated = update_region(
    runtime,
    (mln_msg_region_update){
      .id = id, .metadata = {true, {updated_metadata, sizeof(updated_metadata)}}
    }
  );
  expect_tile_region(&updated->regions[0], updated_metadata, 2);
  close_regions(updated);
  listed = list_regions(runtime);
  expect_tile_region(find_region(listed, id), updated_metadata, 2);
  close_regions(listed);
  region_probe* cleared = update_region(
    runtime, (mln_msg_region_update){.id = id, .metadata = {.present = true}}
  );
  expect_tile_region(&cleared->regions[0], NULL, 0);
  close_regions(cleared);

  mln_test_rpc expiry = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_offline_region_expiry(
    &expiry.client, runtime, id, expiry.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&expiry);
  MLN_TEST_OK(expiry.reply.status);
  mln_wire_reader reader = {
    expiry.reply.message.data, expiry.reply.message.size
  };
  mln_msg_region_expiry value;
  TEST_ASSERT_TRUE(mln_wire_read_region_expiry(&reader, &value));
  TEST_ASSERT_FALSE(value.stale_after_unix_ms.present);
  TEST_ASSERT_FALSE(value.usable_offline_until_unix_ms.present);
  mln_test_rpc_close(&expiry);

  mln_msg_region_status status = {0};
  MLN_TEST_OK(get_region_status(runtime, id, &status));
  TEST_ASSERT_EQUAL_UINT32(MLN_DOWNLOAD_STATE_INACTIVE, status.download_state);
  TEST_ASSERT_FALSE(status.complete);

  MLN_TEST_RPC_OK(mln_rpc_delete_offline_region(
    &rpc.client, runtime, id, rpc.mailbox, 1, NULL
  ));

  listed = list_regions(runtime);
  TEST_ASSERT_NULL(find_region(listed, id));
  TEST_ASSERT_GREATER_THAN_size_t(0, listed->count);
  TEST_ASSERT_EQUAL_INT64(shaped_region.id, listed->regions[0].id);
  close_regions(listed);
  MLN_TEST_STATUS(
    MLN_STATUS_NOT_FOUND, get_region_status(runtime, id, &status)
  );
  mln_test_destroy_runtime(runtime);
}

// Submits one operation that names `region`, and returns its terminal status.
static void offline_operations_report_a_missing_region(void) {
  const int64_t missing = 987654321;
  mln_runtime runtime = mln_test_create_runtime();
  const mln_msg_region_update updates[] = {
    {.id = missing},
    {.id = missing, .metadata = {true, MLN_BUFFER_LITERAL("bytes")}},
    {.id = missing,
     .observed_events = {true, MLN_EVENT_MASK_ALL_RUNTIME_EVENTS}},
    {.id = missing, .download_state = {true, MLN_DOWNLOAD_STATE_ACTIVE}},
  };
  for (size_t i = 0; i < sizeof(updates) / sizeof(updates[0]); ++i) {
    MLN_TEST_RPC_EXPECT(
      MLN_STATUS_NOT_FOUND, "",
      mln_rpc_update_offline_region(
        &rpc.client, runtime, updates[i], rpc.mailbox, 1, NULL
      )
    );
  }
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_offline_region_status(
      &rpc.client, runtime, missing, rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_offline_region_expiry(
      &rpc.client, runtime, missing, rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_invalidate_offline_region(
      &rpc.client, runtime, missing, rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_delete_offline_region(
      &rpc.client, runtime, missing, rpc.mailbox, 1, NULL
    )
  );

  mln_test_rpc invalid = mln_test_rpc_open();
  mln_msg_region_update bad = {.id = missing, .download_state = {true, 999}};
  MLN_TEST_INVALID(mln_rpc_update_offline_region(
    &invalid.client, runtime, bad, invalid.mailbox, 1, NULL
  ));
  bad = (mln_msg_region_update){.id = missing, .metadata = {true, {NULL, 3}}};
  MLN_TEST_INVALID(mln_rpc_update_offline_region(
    &invalid.client, runtime, bad, invalid.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&invalid);
  mln_test_destroy_runtime(runtime);
}

static void offline_database_merge_rejects_what_names_no_database_file(void) {
  static const char missing_name[] = "missing-side-database.db";
  char missing_path[1024];
  mln_test_temp_path(missing_name, missing_path, sizeof(missing_path));
  const char* const unreadable_paths[] = {
    missing_path, "", ":memory:", "file::memory:"
  };
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_INVALID(mln_rpc_merge_offline_regions(
    &rpc.client, runtime, (mln_buffer_view){.data = NULL, .size = 1},
    rpc.mailbox, 1, NULL
  ));
  for (size_t index = 0;
       index < sizeof(unreadable_paths) / sizeof(unreadable_paths[0]);
       index += 1) {
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      MLN_STATUS_INVALID_ARGUMENT,
      mln_rpc_merge_offline_regions(
        &rpc.client, runtime,
        mln_buffer_view_from_cstr(unreadable_paths[index]), rpc.mailbox, 1,
        MLN_TEST_DIAGNOSTIC
      ),
      unreadable_paths[index]
    );
    // The rejection happens on the calling thread, so its diagnostic is
    // readable here rather than through the completion.
    TEST_ASSERT_NOT_NULL(
      strstr(mln_test_last_error(), "readable database file")
    );
  }
  mln_test_rpc_close(&rpc);
  FILE* unexpected = fopen(missing_path, "rb");
  TEST_ASSERT_NULL_MESSAGE(
    unexpected, "The rejected merge created its missing side database."
  );
  if (unexpected != NULL) {
    fclose(unexpected);
    (void)remove(missing_path);
  }
  mln_test_destroy_runtime(runtime);
}

static void offline_database_merge_reports_a_corrupt_side_database(void) {
  char fixture_path[1024] = {0};
  TEST_ASSERT_TRUE(mln_test_fixture_path(
    "offline_database/corrupt-immediate.db", fixture_path, sizeof(fixture_path)
  ));

  mln_runtime runtime = mln_test_create_runtime();
  mln_test_rpc merge = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_merge_offline_regions(
    &merge.client, runtime, mln_buffer_view_from_cstr(fixture_path),
    merge.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&merge);
  TEST_ASSERT_NOT_EQUAL_INT(MLN_STATUS_OK, merge.reply.status);
  TEST_ASSERT_GREATER_THAN_size_t(0, merge.reply.diagnostic.size);
  mln_test_rpc_close(&merge);
  mln_test_destroy_runtime(runtime);
}

static uint8_t* read_file(const char* path, size_t* out_size) {
  *out_size = 0;
  FILE* file = fopen(path, "rb");
  if (file == NULL) {
    return NULL;
  }
  uint8_t* bytes = NULL;
  size_t size = 0;
  uint8_t chunk[4096];
  size_t read = 0;
  while ((read = fread(chunk, 1, sizeof(chunk), file)) > 0) {
    uint8_t* grown = realloc(bytes, size + read);
    if (grown == NULL) {
      free(bytes);
      fclose(file);
      return NULL;
    }
    bytes = grown;
    memcpy(bytes + size, chunk, read);
    size += read;
  }
  fclose(file);
  *out_size = size;
  return bytes;
}

static void make_read_only(const char* path) {
#if defined(_WIN32)
  TEST_ASSERT_EQUAL_INT(0, _chmod(path, _S_IREAD));
#else
  TEST_ASSERT_EQUAL_INT(0, chmod(path, S_IRUSR | S_IRGRP | S_IROTH));
#endif
}

static void remove_database(const char* path) {
#if defined(_WIN32)
  (void)_chmod(path, _S_IREAD | _S_IWRITE);
#else
  (void)chmod(path, S_IRUSR | S_IWUSR);
#endif
  (void)remove(path);
}

static int64_t write_side_database(
  const char* path, const uint8_t* metadata, size_t metadata_size
) {
  mln_msg_create_runtime options = {0};
  options.cache_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(path)};
  mln_runtime side = mln_test_create_runtime_with_options(options);
  const mln_msg_region_definition definition = tile_definition();
  region_probe* created =
    create_region(side, &definition, metadata, metadata_size);
  const int64_t id = created->regions[0].id;
  close_regions(created);
  // The release completes once the runtime has closed its database.
  mln_test_destroy_runtime(side);
  return id;
}

// The side database opens read-only, so a file the process cannot write merges
// too.
static void offline_database_merge_copies_regions_from_a_read_only_file(void) {
  static const uint8_t metadata[] = {7, 7, 7};
  char side_path[1024];
  mln_test_temp_path("side.db", side_path, sizeof(side_path));
  (void)write_side_database(side_path, metadata, sizeof(metadata));
  make_read_only(side_path);
  size_t before_size = 0;
  uint8_t* before = read_file(side_path, &before_size);
  TEST_ASSERT_NOT_NULL(before);

  mln_runtime runtime = mln_test_create_runtime();
  region_probe* merged = merge_database(runtime, side_path);
  TEST_ASSERT_GREATER_THAN_size_t(0, merged->count);
  const int64_t merged_id = merged->regions[0].id;
  expect_tile_region(&merged->regions[0], metadata, sizeof(metadata));
  close_regions(merged);

  region_probe* listed = list_regions(runtime);
  TEST_ASSERT_GREATER_THAN_size_t(0, listed->count);
  expect_tile_region(
    find_region(listed, merged_id), metadata, sizeof(metadata)
  );
  close_regions(listed);
  mln_test_destroy_runtime(runtime);

  size_t after_size = 0;
  uint8_t* after = read_file(side_path, &after_size);
  TEST_ASSERT_NOT_NULL(after);
  TEST_ASSERT_EQUAL_size_t(before_size, after_size);
  TEST_ASSERT_EQUAL_MEMORY(before, after, before_size);
  free(before);
  free(after);
  remove_database(side_path);
}

typedef struct download_watch {
  int64_t region;
  bool complete;
  mln_msg_region_status status;
} download_watch;

// A download reports its completion while active, then again as it becomes
// inactive, so a wait for the next download skips the second report.
static bool download_completed(
  const mln_view_runtime_event* event, void* context
) {
  download_watch* watch = context;
  if (
    event->payload.kind != MLN_EVENT_KIND_OFFLINE_REGION_STATUS_CHANGED ||
    event->payload.data.offline_region_status_changed_value.region_id !=
      watch->region
  ) {
    return false;
  }
  watch->status =
    event->payload.data.offline_region_status_changed_value.status;
  watch->complete = watch->status.complete &&
                    watch->status.download_state == MLN_DOWNLOAD_STATE_ACTIVE;
  return watch->complete;
}

static void download_until_complete(
  mln_runtime runtime, int64_t id, download_watch* watch
) {
  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = id, .download_state = {true, MLN_DOWNLOAD_STATE_ACTIVE}
    },
    rpc.mailbox, 1, NULL
  ));
  *watch = (download_watch){.region = id};
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_await_event_matching(
      runtime, download_completed, watch, mln_test_deadline_default()
    ),
    "the download never reported completion"
  );
}

static void a_download_completes_from_provider_served_resources(void) {
  static const mln_test_provided_resource resources[] = {
    {.url = offline_style_url,
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
         .body.data = (const uint8_t*)offline_style_json,
         .body.size = sizeof(offline_style_json) - 1,
       },
     // A map's later requests stay unanswered until the case answers them,
     // so no response lands in the cache after the invalidation.
     .later_held = true},
    {.url = offline_tile_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)"tile",
       .body.size = 4,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 2);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);

  const mln_msg_region_definition definition = tile_definition();
  region_probe* created = create_region(runtime, &definition, NULL, 0);
  const int64_t id = created->regions[0].id;
  close_regions(created);
  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = id,
      .observed_events = {true, MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED}
    },
    rpc.mailbox, 1, NULL
  ));
  download_watch watch = {0};
  download_until_complete(runtime, id, &watch);
  TEST_ASSERT_EQUAL_UINT64(1, watch.status.required_tile_count);
  TEST_ASSERT_EQUAL_UINT64(1, watch.status.completed_tile_count);
  TEST_ASSERT_EQUAL_UINT64(4, watch.status.completed_tile_size);
  TEST_ASSERT_EQUAL_UINT64(
    watch.status.required_resource_count, watch.status.completed_resource_count
  );
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_provider_requests(provider, offline_tile_url)
  );
  const mln_test_provider_request* style_request =
    mln_test_provider_request_at(provider, offline_style_url, 0);
  TEST_ASSERT_NOT_NULL(style_request);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_USAGE_OFFLINE, style_request->usage);

  mln_msg_region_status status = {0};
  MLN_TEST_OK(get_region_status(runtime, id, &status));
  TEST_ASSERT_TRUE(status.complete);
  TEST_ASSERT_EQUAL_UINT64(1, status.completed_tile_count);

  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = id, .download_state = {true, MLN_DOWNLOAD_STATE_INACTIVE}
    },
    rpc.mailbox, 1, NULL
  ));

  // A map reads the downloaded style as a usable cached copy, and only asks
  // the provider to revalidate it. Once the region is invalidated, the copy
  // has expired, but the map still uses it while it asks for the style again.
  mln_map before = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(before, offline_style_url));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, before));
  // The style loads from the cached copy before the revalidation reaches the
  // provider.
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, offline_style_url, 2)
  );
  const mln_test_provider_request* revalidation =
    mln_test_provider_request_at(provider, offline_style_url, 1);
  TEST_ASSERT_NOT_NULL(revalidation);
  TEST_ASSERT_FALSE(revalidation->prior_expires_unix_ms.present);
  TEST_ASSERT_EQUAL_size_t(0, revalidation->prior_data_size);
  // An answer would refresh the cached copy, and could land after the
  // invalidation, so the revalidation ends unanswered with its map.
  mln_test_destroy_map(before);
  mln_handle_dispose(revalidation->handle, NULL);

  MLN_TEST_RPC_OK(mln_rpc_invalidate_offline_region(
    &rpc.client, runtime, id, rpc.mailbox, 1, NULL
  ));
  const int64_t invalidated_unix_ms = mln_test_now_unix_ms();
  mln_map after = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(after, offline_style_url));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, offline_style_url, 3)
  );
  const mln_test_provider_request* refetch =
    mln_test_provider_request_at(provider, offline_style_url, 2);
  TEST_ASSERT_NOT_NULL(refetch);
  TEST_ASSERT_TRUE(refetch->prior_expires_unix_ms.present);
  TEST_ASSERT_LESS_OR_EQUAL_INT64(
    invalidated_unix_ms, refetch->prior_expires_unix_ms.value
  );
  TEST_ASSERT_EQUAL_size_t(0, refetch->prior_data_size);
  const mln_test_response style = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
    .body.data = (const uint8_t*)offline_style_json,
    .body.size = sizeof(offline_style_json) - 1,
  };
  MLN_TEST_OK(mln_test_request_answer(refetch->handle, &style));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, after));

  mln_test_destroy_map(after);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void a_download_refreshes_an_invalidated_region(void) {
  static const mln_test_provided_resource resources[] = {
    {.url = offline_style_url,
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
         .body.data = (const uint8_t*)offline_style_json,
         .body.size = sizeof(offline_style_json) - 1,
         .metadata.etag = MLN_BUFFER_LITERAL("\"style-1\""),
       },
     .has_later_response = true,
     .later_response =
       {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NOT_MODIFIED}},
    {.url = offline_tile_url,
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
         .body.data = (const uint8_t*)"tile",
         .body.size = 4,
         .metadata.etag = MLN_BUFFER_LITERAL("\"tile-1\""),
       },
     .has_later_response = true,
     .later_response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)"new tile",
       .body.size = 8,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 2);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);

  const mln_msg_region_definition definition = tile_definition();
  region_probe* created = create_region(runtime, &definition, NULL, 0);
  const int64_t id = created->regions[0].id;
  close_regions(created);
  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = id,
      .observed_events = {true, MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED}
    },
    rpc.mailbox, 1, NULL
  ));
  download_watch watch = {0};
  download_until_complete(runtime, id, &watch);
  MLN_TEST_RPC_OK(mln_rpc_invalidate_offline_region(
    &rpc.client, runtime, id, rpc.mailbox, 1, NULL
  ));

  // The download asks for each resource again with its stored entity tag. The
  // style is unchanged, and the tile has new bytes.
  download_until_complete(runtime, id, &watch);
  TEST_ASSERT_EQUAL_INT(
    2, mln_test_provider_requests(provider, offline_style_url)
  );
  TEST_ASSERT_EQUAL_INT(
    2, mln_test_provider_requests(provider, offline_tile_url)
  );
  const mln_test_provider_request* style_request =
    mln_test_provider_request_at(provider, offline_style_url, 1);
  TEST_ASSERT_TRUE(style_request->has_prior_etag);
  TEST_ASSERT_EQUAL_STRING("\"style-1\"", style_request->prior_etag);
  const mln_test_provider_request* tile_request =
    mln_test_provider_request_at(provider, offline_tile_url, 1);
  TEST_ASSERT_TRUE(tile_request->has_prior_etag);
  TEST_ASSERT_EQUAL_STRING("\"tile-1\"", tile_request->prior_etag);
  TEST_ASSERT_EQUAL_UINT64(
    watch.status.required_resource_count, watch.status.completed_resource_count
  );
  TEST_ASSERT_EQUAL_UINT64(1, watch.status.completed_tile_count);
  TEST_ASSERT_EQUAL_UINT64(8, watch.status.completed_tile_size);

  mln_msg_region_status status = {0};
  MLN_TEST_OK(get_region_status(runtime, id, &status));
  TEST_ASSERT_TRUE(status.complete);
  TEST_ASSERT_EQUAL_UINT64(
    watch.status.completed_resource_size, status.completed_resource_size
  );

  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

typedef struct region_events {
  int64_t region;
  size_t status_changes;
  size_t response_errors;
} region_events;

// Two regions whose downloads end on their own: the provider has no style for
// them, so each download reports a response error between two status changes,
// and becomes inactive.
typedef struct observed_downloads {
  mln_runtime runtime;
  region_events regions[2];
  size_t settled;
  mln_test_rpc query;
} observed_downloads;

static void count_region_event(
  const mln_view_runtime_event* event, void* context
) {
  observed_downloads* downloads = context;
  for (size_t index = 0; index < 2; index += 1) {
    region_events* counts = &downloads->regions[index];
    if (
      event->payload.kind == MLN_EVENT_KIND_OFFLINE_REGION_STATUS_CHANGED &&
      event->payload.data.offline_region_status_changed_value.region_id ==
        counts->region
    ) {
      counts->status_changes += 1;
    }
    if (
      event->payload.kind == MLN_EVENT_KIND_OFFLINE_REGION_RESPONSE_ERROR &&
      event->payload.data.offline_region_response_error_value.region_id ==
        counts->region
    ) {
      counts->response_errors += 1;
    }
  }
}

// Queries each region's status until its download is inactive. A download
// raises its last event before it reports itself inactive, so once both are
// inactive every event the regions selected is queued.
static bool downloads_settled(void* context) {
  observed_downloads* downloads = context;
  while (downloads->settled < 2) {
    mln_test_rpc* query = &downloads->query;
    if (query->mailbox) {
      if (!mln_test_rpc_received(query)) return false;
      MLN_TEST_OK(query->reply.status);
      mln_wire_reader reader = {
        query->reply.message.data, query->reply.message.size
      };
      mln_msg_region_status status;
      TEST_ASSERT_TRUE(mln_wire_read_region_status(&reader, &status));
      mln_test_rpc_close(query);
      *query = (mln_test_rpc){0};
      if (status.download_state == MLN_DOWNLOAD_STATE_INACTIVE) {
        downloads->settled += 1;
        continue;
      }
    }
    *query = mln_test_rpc_open();
    MLN_TEST_OK(mln_rpc_offline_region_status(
      &query->client, downloads->runtime,
      downloads->regions[downloads->settled].region, query->mailbox, 1, NULL
    ));
    return false;
  }
  return true;
}

static void observe_downloads(
  observed_downloads* downloads, uint64_t first, uint64_t second
) {
  const uint64_t events[2] = {first, second};
  for (size_t index = 0; index < 2; index += 1) {
    MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
      &rpc.client, downloads->runtime,
      (mln_msg_region_update){
        .id = downloads->regions[index].region,
        .observed_events = {true, events[index]}
      },
      rpc.mailbox, 1, NULL
    ));
  }
}

// Downloads both regions to their failure and counts the events they report.
static void run_downloads(observed_downloads* downloads) {
  mln_test_drain_all(downloads->runtime);
  for (size_t index = 0; index < 2; index += 1) {
    downloads->regions[index].status_changes = 0;
    downloads->regions[index].response_errors = 0;
    MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
      &rpc.client, downloads->runtime,
      (mln_msg_region_update){
        .id = downloads->regions[index].region,
        .download_state = {true, MLN_DOWNLOAD_STATE_ACTIVE}
      },
      rpc.mailbox, 1, NULL
    ));
  }
  downloads->settled = 0;
  TEST_ASSERT_TRUE(mln_test_await(
    downloads_settled, downloads, mln_test_deadline_default(),
    "offline downloads that end inactive"
  ));
  MLN_TEST_OK(
    mln_test_dispatch_events(downloads->runtime, count_region_event, downloads)
  );
}

static void each_region_reports_the_offline_events_it_selects(void) {
  mln_test_provider* provider = mln_test_provider_create(NULL, 0);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  observed_downloads downloads = {.runtime = runtime};
  const mln_msg_region_definition definition = tile_definition();
  for (size_t index = 0; index < 2; index += 1) {
    region_probe* created = create_region(runtime, &definition, NULL, 0);
    downloads.regions[index].region = created->regions[0].id;
    close_regions(created);
  }
  region_events* first = &downloads.regions[0];
  region_events* second = &downloads.regions[1];

  observe_downloads(
    &downloads, MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED,
    MLN_EVENT_MASK_OFFLINE_REGION_RESPONSE_ERROR
  );
  run_downloads(&downloads);
  TEST_ASSERT_GREATER_THAN_size_t(0, first->status_changes);
  TEST_ASSERT_EQUAL_size_t(0, first->response_errors);
  TEST_ASSERT_EQUAL_size_t(0, second->status_changes);
  TEST_ASSERT_GREATER_THAN_size_t(0, second->response_errors);

  // A new selection replaces the old one, and a rejected selection leaves it
  // in place.
  observe_downloads(
    &downloads, MLN_EVENT_MASK_OFFLINE_REGION_RESPONSE_ERROR,
    MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED
  );
  mln_test_rpc invalid = mln_test_rpc_open();
  mln_msg_region_update bad = {
    .id = first->region,
    .observed_events = {
      true, MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED |
              MLN_EVENT_MASK_MAP_STYLE_LOADED
    }
  };
  MLN_TEST_INVALID(mln_rpc_update_offline_region(
    &invalid.client, runtime, bad, invalid.mailbox, 1, NULL
  ));
  bad.id = second->region;
  bad.observed_events.value = UINT64_C(1) << 63U;
  MLN_TEST_INVALID(mln_rpc_update_offline_region(
    &invalid.client, runtime, bad, invalid.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&invalid);
  run_downloads(&downloads);
  TEST_ASSERT_EQUAL_size_t(0, first->status_changes);
  TEST_ASSERT_GREATER_THAN_size_t(0, first->response_errors);
  TEST_ASSERT_GREATER_THAN_size_t(0, second->status_changes);
  TEST_ASSERT_EQUAL_size_t(0, second->response_errors);

  // An empty selection stops the region's events.
  observe_downloads(
    &downloads, MLN_EVENT_MASK_NONE, MLN_EVENT_MASK_ALL_RUNTIME_EVENTS
  );
  run_downloads(&downloads);
  TEST_ASSERT_EQUAL_size_t(0, first->status_changes);
  TEST_ASSERT_EQUAL_size_t(0, first->response_errors);
  TEST_ASSERT_GREATER_THAN_size_t(0, second->status_changes);
  TEST_ASSERT_GREATER_THAN_size_t(0, second->response_errors);

  // A region whose events stopped reports them again once it selects them.
  observe_downloads(
    &downloads,
    MLN_EVENT_MASK_OFFLINE_REGION_STATUS_CHANGED |
      MLN_EVENT_MASK_OFFLINE_REGION_RESPONSE_ERROR,
    MLN_EVENT_MASK_NONE
  );
  run_downloads(&downloads);
  TEST_ASSERT_GREATER_THAN_size_t(0, first->status_changes);
  TEST_ASSERT_GREATER_THAN_size_t(0, first->response_errors);
  TEST_ASSERT_EQUAL_size_t(0, second->status_changes);
  TEST_ASSERT_EQUAL_size_t(0, second->response_errors);

  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

typedef struct offline_reentry_probe {
  mln_runtime runtime;
  mln_test_rpc* list;
  mln_test_rpc reentrant;
  atomic_bool entered;
  atomic_bool offline_accepted;
  atomic_bool finished;
  atomic_int offline_status;
  atomic_int reentrant_status;
} offline_reentry_probe;

// Submits an offline operation from a second host thread while the runtime
// worker is occupied by the probe's completion.
static void submit_offline_list(void* argument) {
  offline_reentry_probe* probe = argument;
  (void)mln_test_wait_for_flag(&probe->entered);
  atomic_store(
    &probe->offline_status,
    mln_rpc_offline_regions(
      &probe->list->client, probe->runtime, probe->list->mailbox, 1, NULL
    )
  );
  mln_test_flag_set(&probe->offline_accepted);
}

// Occupies whichever thread delivers this completion until the offline
// submission has been accepted, then submits runtime work from it.
static void occupy_until_offline_accepted(void* user_data) {
  offline_reentry_probe* probe = user_data;
  mln_test_flag_set(&probe->entered);
  (void)mln_test_wait_for_flag(&probe->offline_accepted);
  atomic_store(
    &probe->reentrant_status, mln_rpc_offline_regions(
                                &probe->reentrant.client, probe->runtime,
                                probe->reentrant.mailbox, 1, NULL
                              )
  );
  mln_test_flag_set(&probe->finished);
}

static void offline_submission_never_waits_for_the_runtime_worker(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_rpc list = mln_test_rpc_open();
  offline_reentry_probe probe = {.runtime = runtime, .list = &list};
  atomic_init(&probe.entered, false);
  atomic_init(&probe.offline_accepted, false);
  atomic_init(&probe.finished, false);
  atomic_init(&probe.offline_status, MLN_STATUS_INVALID_STATE);
  atomic_init(&probe.reentrant_status, MLN_STATUS_INVALID_STATE);
  mln_test_thread* thread = mln_test_thread_start(submit_offline_list, &probe);

  // A resource configuration completion runs on the runtime worker, so this
  // holds that worker until the other thread's offline call has been accepted.
  probe.reentrant = mln_test_rpc_open();
  const mln_wake wake = {
    .callback = occupy_until_offline_accepted, .user_data = &probe
  };
  mln_test_rpc occupied = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &occupied.mailbox, NULL));
  const mln_status accepted = mln_rpc_set_resource_transform(
    &occupied.client, runtime, false, occupied.mailbox, 1, NULL
  );
  if (accepted != MLN_STATUS_OK) {
    // The completion will never run, so release the waiting thread by hand.
    mln_test_flag_set(&probe.entered);
  }
  MLN_TEST_OK(accepted);
  mln_test_thread_join(thread);
  MLN_TEST_OK(atomic_load(&probe.offline_status));
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe.finished));
  MLN_TEST_OK(atomic_load(&probe.reentrant_status));
  MLN_TEST_OK(mln_test_rpc_finish(&occupied));
  MLN_TEST_OK(mln_test_rpc_finish(&probe.reentrant));

  mln_test_rpc_wait(&list);
  MLN_TEST_OK(list.reply.status);
  mln_test_rpc_close(&list);
  mln_test_destroy_runtime(runtime);
}

static void park_runtime(void* data) { mln_test_gate_park(data); }

// A region that an operation accepted before release creates is there for the
// next runtime that opens the same cache.
static void an_offline_operation_accepted_before_release_still_completes(void) {
  static const uint8_t metadata[] = {4, 2};
  char cache_path[1024];
  mln_test_temp_path("release-race.db", cache_path, sizeof(cache_path));
  remove_database(cache_path);
  // The case releases the runtime itself, so it creates it untracked.
  mln_runtime runtime = MLN_HANDLE_NULL;
  mln_msg_create_runtime options = {0};
  options.cache_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(cache_path)};
  MLN_TEST_OK(mln_test_open_runtime(options, &runtime, MLN_TEST_DIAGNOSTIC));
  // A resource configuration completion runs on the runtime worker, so the
  // offline operation and the release queue behind it.
  mln_test_gate gate;
  mln_test_gate_init(&gate);
  const mln_wake wake = {.callback = park_runtime, .user_data = &gate};
  mln_test_rpc parked = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &parked.mailbox, NULL));
  MLN_TEST_OK(mln_rpc_set_resource_transform(
    &parked.client, runtime, false, parked.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_gate_wait_entered(&gate));

  const mln_msg_region_definition definition = tile_definition();
  mln_test_rpc create = mln_test_rpc_open();
  const mln_msg_create_region input = {
    definition, {metadata, sizeof(metadata)}
  };
  const mln_status create_status = mln_rpc_create_offline_region(
    &create.client, runtime, input, create.mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  mln_test_rpc release = mln_test_rpc_open();
  const mln_status release_status = mln_rpc_release_runtime(
    &release.client, runtime, release.mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  mln_test_gate_release(&gate);
  MLN_TEST_OK(mln_test_rpc_finish(&parked));

  MLN_TEST_OK_MESSAGE(release_status, mln_test_last_error());
  MLN_TEST_OK(create_status);
  region_probe* probe = read_regions(create, false);
  const int64_t created_id = probe->regions[0].id;
  close_regions(probe);
  // The release completes once the runtime has closed its database.
  mln_test_rpc_wait(&release);
  MLN_TEST_OK(release.reply.status);
  mln_test_rpc_close(&release);

  mln_msg_create_runtime reopen = {0};
  reopen.cache_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(cache_path)};
  mln_runtime reopened = mln_test_create_runtime_with_options(reopen);
  region_probe* listed = list_regions(reopened);
  TEST_ASSERT_GREATER_THAN_size_t(0, listed->count);
  expect_tile_region(
    find_region(listed, created_id), metadata, sizeof(metadata)
  );
  close_regions(listed);
  mln_test_destroy_runtime(reopened);
  remove_database(cache_path);
}

MLN_TEST_GROUP {
  RUN_TEST(offline_region_creation_validates_its_definition);
  RUN_TEST(an_offline_region_lives_from_creation_to_deletion);
  RUN_TEST(offline_operations_report_a_missing_region);
  RUN_TEST(offline_database_merge_rejects_what_names_no_database_file);
  RUN_TEST(offline_database_merge_reports_a_corrupt_side_database);
  RUN_TEST(offline_database_merge_copies_regions_from_a_read_only_file);
  RUN_TEST(a_download_completes_from_provider_served_resources);
  RUN_TEST(a_download_refreshes_an_invalidated_region);
  RUN_TEST(each_region_reports_the_offline_events_it_selects);
  RUN_TEST(offline_submission_never_waits_for_the_runtime_worker);
  RUN_TEST(an_offline_operation_accepted_before_release_still_completes);
}
