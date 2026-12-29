// Loading a style: when a style load completes, and how style edits wait for
// the style to load.
//
// The style URLs are served by a scripted provider, which holds a response
// until the case answers it, so a case controls when a load ends.

#include "support/resources.h"
#include "support/style.h"
#include "support/test_support.h"

#define SOURCE_STYLE(id)                                                  \
  "{\"version\":8,\"sources\":{\"" id "\":" MLN_TEST_EMPTY_GEOJSON_SOURCE \
  "},\"layers\":[]}"

static mln_status set_style_url(
  mln_map map, const char* url, mln_test_rpc* rpc
) {
  return mln_rpc_set_style_url(
    &rpc->client, map, mln_buffer_view_from_cstr(url), rpc->mailbox, 1, NULL
  );
}

static void add_source(mln_map map, const char* id) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
}

// Expects a completion that the case already submitted to end as cancelled.
static void expect_cancelled(mln_test_rpc* rpc) {
  mln_test_rpc_wait(rpc);
  mln_test_rpc_expect(rpc, MLN_STATUS_CANCELLED, "");
  mln_test_rpc_close(rpc);
}

// Expects each kind of style edit to fail while the style is not loaded.
static void expect_style_edits_rejected(mln_map map) {
  const char* const not_loaded = "style is not loaded";
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, not_loaded,
    mln_rpc_add_style_source(
      &rpc.client, map,
      (mln_msg_add_source){
        MLN_BUFFER_LITERAL("rejected"),
        MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, not_loaded,
    mln_rpc_add_style_layer(
      &rpc.client, map,
      (mln_msg_add_layer){
        .json = MLN_JSON_LITERAL("{\"id\":\"paper\",\"type\":\"background\"}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  const uint8_t pixel[4] = {0, 0, 0, 0};
  const mln_msg_set_style_image image = {
    .frame = {MLN_BUFFER_LITERAL("rejected"), 1, 1, 4}
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, not_loaded,
    mln_rpc_set_style_image(
      &rpc.client, map, image, (mln_buffer_view){pixel, sizeof(pixel)},
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, not_loaded,
    mln_rpc_set_style_root_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("light"), MLN_JSON_LITERAL("{}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, not_loaded,
    mln_rpc_set_global_state_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("theme"), MLN_JSON_LITERAL("true")
      },
      rpc.mailbox, 1, NULL
    )
  );
  TEST_ASSERT_FALSE(mln_test_style_source_exists(map, "rejected"));
}

static void a_new_map_takes_style_edits_once_a_style_loads(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  expect_style_edits_rejected(map);

  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  add_source(map, "accepted");
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "accepted"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_style_url_load_completes_after_its_style_parses(void) {
  static const char url[] = "custom://styles/parsed.json";
  static const mln_test_provided_resource resources[] = {
    {.url = url, .held = true},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "before");

  mln_test_rpc load = mln_test_rpc_open();
  MLN_TEST_OK(set_style_url(map, url, &load));
  TEST_ASSERT_TRUE(mln_test_provider_wait_for_requests(provider, url, 1));
  // These edits run after the load started, while the old style still shows,
  // and the parse would replace what they change.
  expect_style_edits_rejected(map);
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "before"));
  TEST_ASSERT_FALSE(mln_test_rpc_received(&load));

  const mln_test_response parsed =
    mln_test_text_response(SOURCE_STYLE("from-style"));
  mln_test_request_answer(
    mln_test_provider_request_at(provider, url, 0)->handle, &parsed
  );
  mln_test_rpc_wait(&load);
  MLN_TEST_OK(load.reply.status);
  mln_test_rpc_close(&load);
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "from-style"));
  TEST_ASSERT_FALSE(mln_test_style_source_exists(map, "before"));
  add_source(map, "after");
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "after"));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void a_style_url_that_fails_to_load_fails_its_completion(void) {
  static const char missing_url[] = "custom://styles/missing.json";
  static const char invalid_url[] = "custom://styles/invalid.json";
  static const mln_test_provided_resource resources[] = {
    {.url = missing_url,
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
         .metadata.outcome.data.fail_value.reason =
           MLN_RESOURCE_FAILURE_NOT_FOUND,
         .metadata.outcome.data.fail_value.message =
           MLN_BUFFER_LITERAL("no such style"),
       }},
    {.url = invalid_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)"{\"version\":",
       .body.size = sizeof("{\"version\":") - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 2);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_styled_map(runtime);

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NATIVE_ERROR, "no such style",
    set_style_url(map, missing_url, &rpc)
  );
  // A failed load leaves the map without a loaded style.
  expect_style_edits_rejected(map);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NATIVE_ERROR, "parse", set_style_url(map, invalid_url, &rpc)
  );
  expect_style_edits_rejected(map);

  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  add_source(map, "recovered");
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// MapLibre ignores a style response with no content or not modified, as one
// that confirms a style an earlier response delivered. A load whose first
// response is one of those has no style to parse, so it fails, once.
static void a_style_url_answered_without_a_style_fails_once(void) {
  static const char no_content_url[] = "custom://styles/no-content.json";
  static const char not_modified_url[] = "custom://styles/not-modified.json";
  static const char replacement_url[] = "custom://styles/replacement.json";
  static const mln_test_provided_resource resources[] = {
    {.url = no_content_url, .held = true},
    {.url = not_modified_url, .held = true},
    {.url = replacement_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)SOURCE_STYLE("replacement"),
       .body.size = sizeof(SOURCE_STYLE("replacement")) - 1,
     }},
  };
  static const struct {
    const char* url;
    uint32_t status;
    const char* fragment;
  } cases[] = {
    {no_content_url, MLN_RESOURCE_OUTCOME_NO_CONTENT, "no content"},
    {not_modified_url, MLN_RESOURCE_OUTCOME_NOT_MODIFIED, "not modified"},
  };
  for (size_t index = 0; index < sizeof(cases) / sizeof(cases[0]); index += 1) {
    const char* url = cases[index].url;
    mln_test_provider* provider = mln_test_provider_create(resources, 3);
    mln_runtime runtime = mln_test_create_runtime();
    mln_test_provider_install(runtime, provider);
    mln_map map = mln_test_create_map(runtime);

    mln_test_rpc load = mln_test_rpc_open();
    MLN_TEST_OK(set_style_url(map, url, &load));
    TEST_ASSERT_TRUE(mln_test_provider_wait_for_requests(provider, url, 1));
    const mln_test_response answer = {
      .metadata.outcome.kind = cases[index].status,
    };
    mln_test_request_answer(
      mln_test_provider_request_at(provider, url, 0)->handle, &answer
    );
    mln_test_rpc_wait(&load);
    mln_test_rpc_expect(&load, MLN_STATUS_NATIVE_ERROR, cases[index].fragment);

    // Neither a newer load nor the map's release completes it again.
    MLN_TEST_RPC_OK(set_style_url(map, replacement_url, &rpc));
    TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "replacement"));
    mln_test_destroy_map(map);
    TEST_ASSERT_FALSE(mln_test_rpc_received(&load));
    mln_test_rpc_close(&load);
    mln_test_destroy_runtime(runtime);
    mln_test_provider_destroy(provider);
  }
}

static void a_newer_style_load_cancels_the_pending_one(void) {
  static const char first_url[] = "custom://styles/first.json";
  static const char second_url[] = "custom://styles/second.json";
  static const char third_url[] = "custom://styles/third.json";
  static const mln_test_provided_resource resources[] = {
    {.url = first_url, .held = true},
    {.url = second_url, .held = true},
    {.url = third_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)SOURCE_STYLE("third"),
       .body.size = sizeof(SOURCE_STYLE("third")) - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 3);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);

  mln_test_rpc first = mln_test_rpc_open();
  MLN_TEST_OK(set_style_url(map, first_url, &first));
  TEST_ASSERT_TRUE(mln_test_provider_wait_for_requests(provider, first_url, 1));
  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(SOURCE_STYLE("inline")), rpc.mailbox,
    1, NULL
  ));
  expect_cancelled(&first);
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "inline"));

  mln_test_rpc second = mln_test_rpc_open();
  MLN_TEST_OK(set_style_url(map, second_url, &second));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, second_url, 1)
  );
  MLN_TEST_RPC_OK(set_style_url(map, third_url, &rpc));
  expect_cancelled(&second);
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "third"));

  // The replaced loads no longer wait for their responses.
  const mln_test_response late = mln_test_text_response(SOURCE_STYLE("late"));
  mln_test_request_answer(
    mln_test_provider_request_at(provider, first_url, 0)->handle, &late
  );
  mln_test_request_answer(
    mln_test_provider_request_at(provider, second_url, 0)->handle, &late
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void releasing_the_map_cancels_its_pending_style_load(void) {
  static const char url[] = "custom://styles/abandoned.json";
  static const mln_test_provided_resource resources[] = {
    {.url = url, .held = true},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);

  mln_test_rpc load = mln_test_rpc_open();
  MLN_TEST_OK(set_style_url(map, url, &load));
  TEST_ASSERT_TRUE(mln_test_provider_wait_for_requests(provider, url, 1));
  MLN_TEST_OK(mln_test_map_release(map));
  expect_cancelled(&load);

  const mln_test_response late = mln_test_text_response(SOURCE_STYLE("late"));
  mln_test_request_answer(
    mln_test_provider_request_at(provider, url, 0)->handle, &late
  );
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

MLN_TEST_GROUP {
  RUN_TEST(a_new_map_takes_style_edits_once_a_style_loads);
  RUN_TEST(a_style_url_load_completes_after_its_style_parses);
  RUN_TEST(a_style_url_that_fails_to_load_fails_its_completion);
  RUN_TEST(a_style_url_answered_without_a_style_fails_once);
  RUN_TEST(a_newer_style_load_cancels_the_pending_one);
  RUN_TEST(releasing_the_map_cancels_its_pending_style_load);
}
