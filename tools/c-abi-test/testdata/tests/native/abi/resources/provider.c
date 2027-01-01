// The resource provider.

#include "support/map.h"
#include "support/resources.h"
#include "support/test_support.h"
#if MLN_TEST_PLATFORM_HTTP
#include "support/http_server.h"
#endif

static const char unsupported_scheme_style_url[] =
  "jar:file:/packaged/style.json";
static const char credentialed_unsupported_scheme_style_url[] =
  "jar://user:password@archive/packaged/style.json?access_token=secret#token";
static const char inline_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

static void pass_through_provider(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  (void)user_data;
  mln_test_request_pass_through(handle);
}

static void custom_provider_request_handles_reject_raw_null_handles(void) {
  bool cancelled;
  const mln_test_response response = mln_test_text_response(inline_style_json);
  MLN_TEST_INVALID(mln_test_request_pass_through(0));
  MLN_TEST_INVALID(mln_test_request_cancelled(0, &cancelled));
  MLN_TEST_INVALID(mln_test_request_answer(0, &response));
}

typedef struct dropped_request_probe {
  mln_test_host host;
  _Atomic uint64_t handle;
} dropped_request_probe;

static void claim_resource_request(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  dropped_request_probe* probe = user_data;
  atomic_store(&probe->handle, handle);
  mln_test_pulse();
}

static bool dropped_request_claimed(void* context) {
  dropped_request_probe* probe = context;
  return atomic_load(&probe->handle) != MLN_HANDLE_NULL;
}

static mln_map start_claimed_request(
  mln_runtime runtime, dropped_request_probe* probe
) {
  mln_test_serve(runtime, &probe->host, claim_resource_request, probe);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, "custom://dropped-request-style.json")
  );
  TEST_ASSERT_TRUE(mln_test_await(
    dropped_request_claimed, probe, mln_test_deadline_default(),
    "the provider to claim the request"
  ));
  return map;
}

static void releasing_a_claimed_request_without_a_response_fails_it(void) {
  dropped_request_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_claimed_request(runtime, &probe);
  mln_handle_dispose(atomic_load(&probe.handle), NULL);
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&probe.host);
}

static const mln_test_response invalid_etag_response = {
  .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
  .metadata.etag = MLN_BUFFER_LITERAL("before\0after"),
};

// Answers its request inline with a response that native refuses.
static void refuse_inline(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  atomic_int* status = user_data;
  atomic_store(status, mln_test_request_answer(handle, &invalid_etag_response));
}

// An answer that native refuses ends the request as a release does, inside
// the provider callback or after it returns.
static void a_refused_answer_fails_its_request(void) {
  static atomic_int inline_status;
  for (int inline_answer = 0; inline_answer < 2; ++inline_answer) {
    mln_runtime runtime = mln_test_create_runtime();
    mln_map map = MLN_HANDLE_NULL;
    dropped_request_probe probe = {0};
    if (inline_answer) {
      atomic_store(&inline_status, MLN_STATUS_OK);
      mln_test_serve(runtime, &probe.host, refuse_inline, &inline_status);
      map = mln_test_create_map(runtime);
      MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://refused.json"));
    } else {
      map = start_claimed_request(runtime, &probe);
      const uint64_t handle = atomic_load(&probe.handle);
      MLN_TEST_INVALID(mln_test_request_answer(handle, &invalid_etag_response));
      bool cancelled = false;
      MLN_TEST_INVALID_STATE(mln_test_request_cancelled(handle, &cancelled));
    }
    char message[512];
    TEST_ASSERT_TRUE(
      mln_test_await_loading_failure(runtime, map, message, sizeof(message))
    );
    TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
    if (inline_answer) MLN_TEST_INVALID(atomic_load(&inline_status));
    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
    mln_test_host_close(&probe.host);
  }
}

static atomic_int completed_handle_reuse = MLN_STATUS_OK;

// Completes its request inline, then tries to answer it again through the
// consumed handle.
static void complete_inline(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  (void)user_data;
  const mln_test_response response = mln_test_text_response(inline_style_json);
  if (mln_test_request_answer(handle, &response) != MLN_STATUS_OK) {
    return;
  }
  atomic_store(&completed_handle_reuse, mln_test_request_pass_through(handle));
}

static void a_request_completed_inside_its_callback_consumes_its_handle(void) {
  atomic_store(&completed_handle_reuse, MLN_STATUS_OK);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_serve(runtime, &host, complete_inline, NULL);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://completed.json"));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  MLN_TEST_INVALID_STATE(atomic_load(&completed_handle_reuse));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
}

// A resource request is not a child of its runtime.
static void a_released_request_does_not_hold_its_runtime_open(void) {
  dropped_request_probe probe = {0};
  // The case releases both handles itself, so it creates them untracked.
  mln_runtime runtime = MLN_HANDLE_NULL;
  mln_msg_create_runtime options = {0};
  MLN_TEST_OK(mln_test_open_runtime(options, &runtime, MLN_TEST_DIAGNOSTIC));
  mln_test_serve(runtime, &probe.host, claim_resource_request, &probe);
  mln_map map = MLN_HANDLE_NULL;
  const mln_msg_create_map map_options = mln_test_map_options();
  MLN_TEST_OK(mln_test_map_create_status(runtime, &map_options, &map));
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, "custom://dropped-request-style.json")
  );
  TEST_ASSERT_TRUE(mln_test_await(
    dropped_request_claimed, &probe, mln_test_deadline_default(),
    "the provider to claim the request"
  ));

  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );

  // The failure goes to the parked worker's queue.
  mln_handle_dispose(atomic_load(&probe.handle), NULL);
  mln_test_rpc map_release;
  const mln_status map_status = mln_test_map_start_release(map, &map_release);
  mln_test_rpc runtime_release = mln_test_rpc_open();
  const mln_status runtime_status = mln_rpc_release_runtime(
    &runtime_release.client, runtime, runtime_release.mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  );
  mln_test_gate_release(&gate);

  MLN_TEST_OK_MESSAGE(map_status, mln_test_last_error());
  MLN_TEST_OK_MESSAGE(runtime_status, mln_test_last_error());
  MLN_TEST_OK(mln_test_rpc_finish(&map_release));
  mln_test_rpc_wait(&runtime_release);
  MLN_TEST_OK(runtime_release.reply.status);
  mln_test_rpc_close(&runtime_release);
  mln_test_host_close(&probe.host);
}

static void a_held_request_does_not_hold_its_runtime_open(void) {
  dropped_request_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_claimed_request(runtime, &probe);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&probe.host);

  const uint64_t handle = atomic_load(&probe.handle);
  mln_handle_dispose(handle, NULL);
}

static void unsupported_style_url_scheme_names_scheme_and_url(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, unsupported_scheme_style_url));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, unsupported_scheme_style_url));
  TEST_ASSERT_NOT_NULL(strstr(message, "\"jar\""));
  TEST_ASSERT_NOT_NULL(strstr(message, "set_resource_provider"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void unsupported_style_url_diagnostic_redacts_credentials(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, credentialed_unsupported_scheme_style_url)
  );
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "jar://archive/packaged/style.json"));
  TEST_ASSERT_NULL(strstr(message, "user"));
  TEST_ASSERT_NULL(strstr(message, "password"));
  TEST_ASSERT_NULL(strstr(message, "access_token"));
  TEST_ASSERT_NULL(strstr(message, "secret"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void unsupported_style_url_names_declining_provider(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_serve(runtime, &host, pass_through_provider, NULL);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, unsupported_scheme_style_url));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "registered resource provider"));
  TEST_ASSERT_NOT_NULL(strstr(message, "declined"));
  TEST_ASSERT_NULL(strstr(message, "register a resource provider"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
}

static void a_pmtiles_request_carries_its_byte_range(void) {
  static const char style_url[] = "custom://pmtiles/style.json";
  static const char archive_url[] = "custom://pmtiles/archive.pmtiles";
  static const char style_json[] =
    "{\"version\":8,\"sources\":{\"archive\":{\"type\":\"vector\","
    "\"url\":\"pmtiles://custom://pmtiles/archive.pmtiles\"}},"
    "\"layers\":[]}";
  static const mln_test_provided_resource resources[] = {
    {.url = style_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)style_json,
       .body.size = sizeof(style_json) - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, style_url));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, archive_url, 1)
  );

  const mln_test_provider_request* style =
    mln_test_provider_request_at(provider, style_url, 0);
  TEST_ASSERT_NOT_NULL(style);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_TYPE_STYLE, style->kind);
  TEST_ASSERT_FALSE(style->range.present);

  const mln_test_provider_request* archive =
    mln_test_provider_request_at(provider, archive_url, 0);
  TEST_ASSERT_NOT_NULL(archive);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_TYPE_SOURCE, archive->kind);
  TEST_ASSERT_TRUE(archive->range.present);
  TEST_ASSERT_EQUAL_UINT64(0, archive->range.value.start);
  TEST_ASSERT_GREATER_THAN_UINT64(
    archive->range.value.start, archive->range.value.end
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// One vector source with one tile at zoom 0, which a 64 by 64 static map
// requests once.
static const char tiled_style_json[] =
  "{\"version\":8,\"sources\":{\"tiles\":{\"type\":\"vector\",\"tiles\":"
  "[\"custom://tiles/{z}/{x}/{y}.pbf\"],\"minzoom\":0,\"maxzoom\":0}},"
  "\"layers\":[{\"id\":\"fill\",\"type\":\"fill\",\"source\":\"tiles\","
  "\"source-layer\":\"any\"}]}";
static const char tile_url[] = "custom://tiles/0/0/0.pbf";

typedef struct tile_answer_case {
  const char* label;
  mln_test_response response;
  // Whether the still image completes. A tile error fails it; a tile that
  // does not exist, or has no content, renders as an empty tile.
  bool renders;
} tile_answer_case;

static const tile_answer_case tile_answer_cases[] = {
  {"an empty tile", {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA}, true},
  {"no content",
   {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NO_CONTENT},
   true},
  {"not found",
   {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
    .metadata.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_NOT_FOUND,
    .metadata.outcome.data.fail_value.message =
      MLN_BUFFER_LITERAL("tile not found")},
   true},
  {"a server error",
   {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
    .metadata.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_SERVER,
    .metadata.outcome.data.fail_value.message =
      MLN_BUFFER_LITERAL("tile server error")},
   false},
};

static void a_tile_answer_decides_whether_the_map_renders(void) {
  for (size_t index = 0;
       index < sizeof(tile_answer_cases) / sizeof(tile_answer_cases[0]);
       index += 1) {
    const tile_answer_case* row = &tile_answer_cases[index];
    const mln_test_provided_resource resources[] = {
      {.url = tile_url, .response = row->response},
    };
    mln_test_provider* provider = mln_test_provider_create(resources, 1);
    mln_runtime runtime = mln_test_create_runtime();
    mln_test_provider_install(runtime, provider);
    mln_msg_create_map options = mln_test_map_options();
    options.initial_extent =
      (mln_msg_logical_extent){.width = 64, .height = 64, .scale_factor = 1.0};
    options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
    mln_map map = mln_test_create_map_with_options(runtime, &options);
    mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(tiled_style_json));
    mln_test_render_fixture fixture = {0};
    TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

    const mln_status still = mln_test_render_still_image(&fixture, map);
    TEST_ASSERT_TRUE_MESSAGE(
      mln_test_provider_requests(provider, tile_url) >= 1, row->label
    );
    if (row->renders) {
      MLN_TEST_OK_MESSAGE(still, row->label);
    } else {
      TEST_ASSERT_NOT_EQUAL_INT_MESSAGE(MLN_STATUS_OK, still, row->label);
      TEST_ASSERT_NOT_EQUAL_INT_MESSAGE(
        MLN_TEST_RENDER_TIMED_OUT, still, row->label
      );
    }
    mln_test_render_fixture_destroy(&fixture);
    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
    mln_test_provider_destroy(provider);
  }
}

static void a_style_error_reaches_the_loading_failure(void) {
  static const mln_test_provided_resource resources[] = {
    {.url = "custom://described.json",
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
         .metadata.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_SERVER,
         .metadata.outcome.data.fail_value.message =
           MLN_BUFFER_LITERAL("the style server is down"),
       }},
    {.url = "custom://undescribed.json",
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
       .metadata.outcome.data.fail_value.reason =
         MLN_RESOURCE_FAILURE_NOT_FOUND,
     }},
  };
  static const char* const expected[] = {
    "loading style failed: the style server is down",
    "loading style failed: resource provider failed",
  };
  const size_t count = sizeof(resources) / sizeof(resources[0]);
  mln_test_provider* provider = mln_test_provider_create(resources, count);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  for (size_t index = 0; index < count; index += 1) {
    mln_map map = mln_test_create_map(runtime);
    MLN_TEST_OK(mln_test_map_set_style_url(map, resources[index].url));
    char message[512];
    TEST_ASSERT_TRUE(
      mln_test_await_loading_failure(runtime, map, message, sizeof(message))
    );
    TEST_ASSERT_EQUAL_STRING(expected[index], message);
    mln_test_destroy_map(map);
  }
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// The default cache is in memory and lives only while something holds it, so a
// case keeps this map until its next load has read the cache.
static mln_map load_style(mln_runtime runtime, const char* url) {
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, url));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  return map;
}

static const char cached_style_url[] = "custom://cached-style.json";
// Whole seconds, since the cache stores timestamps at that precision.
static const int64_t style_modified_unix_ms = 1700000000000;
static const int64_t style_expired_unix_ms = 1700000060000;

static mln_test_response cacheable_style(bool must_revalidate) {
  return (mln_test_response){
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
    .body.data = (const uint8_t*)inline_style_json,
    .body.size = sizeof(inline_style_json) - 1,
    .metadata.must_revalidate = must_revalidate,
    .metadata.modified_unix_ms = {true, style_modified_unix_ms},
    .metadata.expires_unix_ms = {true, style_expired_unix_ms},
    .metadata.etag = MLN_BUFFER_LITERAL("\"v1\""),
  };
}

static void expect_revalidation_of_cached_style(
  const mln_test_provider_request* request, bool carries_prior_data
) {
  TEST_ASSERT_NOT_NULL(request);
  TEST_ASSERT_TRUE(request->has_prior_etag);
  TEST_ASSERT_EQUAL_STRING("\"v1\"", request->prior_etag);
  TEST_ASSERT_TRUE(request->prior_modified_unix_ms.present);
  TEST_ASSERT_TRUE(request->prior_expires_unix_ms.present);
  TEST_ASSERT_EQUAL_INT64(
    style_modified_unix_ms, request->prior_modified_unix_ms.value
  );
  TEST_ASSERT_EQUAL_INT64(
    style_expired_unix_ms, request->prior_expires_unix_ms.value
  );
  TEST_ASSERT_EQUAL_size_t(
    carries_prior_data ? sizeof(inline_style_json) - 1 : 0,
    request->prior_data_size
  );
}

// An expired entry that must be revalidated is withheld from the map until the
// provider answers, so the request also carries its bytes.
static void a_not_modified_answer_delivers_the_cached_style(void) {
  const mln_test_provided_resource resources[] = {
    {.url = cached_style_url,
     .response = cacheable_style(true),
     .has_later_response = true,
     .later_response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NOT_MODIFIED,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_caching_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map first = load_style(runtime, cached_style_url);
  const mln_test_provider_request* initial =
    mln_test_provider_request_at(provider, cached_style_url, 0);
  TEST_ASSERT_NOT_NULL(initial);
  // An absent entity tag is empty lent text.
  TEST_ASSERT_FALSE(initial->has_prior_etag);
  TEST_ASSERT_FALSE(initial->prior_modified_unix_ms.present);
  TEST_ASSERT_EQUAL_size_t(0, initial->prior_data_size);

  mln_map second = load_style(runtime, cached_style_url);
  expect_revalidation_of_cached_style(
    mln_test_provider_request_at(provider, cached_style_url, 1), true
  );
  mln_test_destroy_map(second);
  mln_test_destroy_map(first);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void a_usable_cached_style_loads_before_the_provider_answers(void) {
  const mln_test_provided_resource resources[] = {
    {.url = cached_style_url,
     .response = cacheable_style(false),
     .later_held = true},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_caching_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map first = load_style(runtime, cached_style_url);

  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, cached_style_url));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, cached_style_url, 2)
  );
  const mln_test_provider_request* revalidation =
    mln_test_provider_request_at(provider, cached_style_url, 1);
  expect_revalidation_of_cached_style(revalidation, false);
  const mln_test_response not_modified = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NOT_MODIFIED,
  };
  MLN_TEST_OK(mln_test_request_answer(revalidation->handle, &not_modified));
  mln_test_destroy_map(map);
  mln_test_destroy_map(first);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

#if MLN_TEST_PLATFORM_HTTP
static void hand_back_inline(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  atomic_int* status = user_data;
  atomic_store(status, mln_test_request_pass_through(handle));
}

static void a_callback_request_can_pass_through_inline_or_later(void) {
  const mln_test_http_route routes[] = {
    {
      .path = "/inline.json",
      .body = (const uint8_t*)inline_style_json,
      .body_size = sizeof(inline_style_json) - 1,
    },
    {
      .path = "/deferred.json",
      .body = (const uint8_t*)inline_style_json,
      .body_size = sizeof(inline_style_json) - 1,
    },
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 2);
  mln_runtime runtime = mln_test_create_runtime();
  for (int mode = 0; mode < 2; ++mode) {
    char url[256];
    mln_test_http_server_url(server, routes[mode].path, url, sizeof(url));
    static dropped_request_probe probe;
    atomic_store(&probe.handle, MLN_HANDLE_NULL);
    static atomic_int status;
    atomic_store(&status, MLN_STATUS_NATIVE_ERROR);
    mln_test_serve(
      runtime, &probe.host,
      mode == 0 ? hand_back_inline : claim_resource_request,
      mode == 0 ? (void*)&status : (void*)&probe
    );
    mln_map map = mln_test_create_map(runtime);
    MLN_TEST_OK(mln_test_map_set_style_url(map, url));
    if (mode == 1) {
      TEST_ASSERT_TRUE(mln_test_await(
        dropped_request_claimed, &probe, mln_test_deadline_default(),
        "the provider to claim the request"
      ));
      const uint64_t handle = atomic_load(&probe.handle);
      MLN_TEST_OK(mln_test_request_pass_through(handle));
    }
    TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
    mln_test_clear_provider(runtime);
    mln_test_host_close(&probe.host);
    if (mode == 0) MLN_TEST_STATUS(MLN_STATUS_OK, atomic_load(&status));
    mln_test_destroy_map(map);
  }
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/inline.json")
  );
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/deferred.json")
  );
  mln_test_http_server_stop(server);
}
#endif

MLN_TEST_GROUP {
#if MLN_TEST_PLATFORM_HTTP
  RUN_TEST(a_callback_request_can_pass_through_inline_or_later);
#endif
  RUN_TEST(custom_provider_request_handles_reject_raw_null_handles);
  RUN_TEST(releasing_a_claimed_request_without_a_response_fails_it);
  RUN_TEST(a_refused_answer_fails_its_request);
  RUN_TEST(a_request_completed_inside_its_callback_consumes_its_handle);
  RUN_TEST(a_released_request_does_not_hold_its_runtime_open);
  RUN_TEST(a_held_request_does_not_hold_its_runtime_open);
  RUN_TEST(unsupported_style_url_scheme_names_scheme_and_url);
  RUN_TEST(unsupported_style_url_diagnostic_redacts_credentials);
  RUN_TEST(unsupported_style_url_names_declining_provider);
  RUN_TEST(a_pmtiles_request_carries_its_byte_range);
  RUN_TEST(a_tile_answer_decides_whether_the_map_renders);
  RUN_TEST(a_style_error_reaches_the_loading_failure);
  RUN_TEST(a_not_modified_answer_delivers_the_cached_style);
  RUN_TEST(a_usable_cached_style_loads_before_the_provider_answers);
}
