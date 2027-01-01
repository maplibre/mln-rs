// Host-driven delivery of request notices and answers on a later turn.
#include "support/resources.h"
#include "support/test_support.h"

#if MLN_TEST_PLATFORM_HTTP
#include "support/http_server.h"

static const char empty_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

typedef struct kept_transform {
  mln_runtime runtime;
  uint64_t request;
  char url[256];
} kept_transform;

static void keep_transform(
  void* data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  kept_transform* kept = data;
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  TEST_ASSERT_EQUAL_UINT32(MLN_NOTICE_TRANSFORM_REQUEST, notice->kind);
  const mln_msg_transform_task task = notice->data.transform_request_value;
  const mln_msg_transform_request input = task.input;
  TEST_ASSERT_EQUAL_UINT64(kept->runtime, input.runtime);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_TYPE_STYLE, input.resource_type);
  TEST_ASSERT_LESS_THAN_size_t(sizeof(kept->url), input.url.size);
  memcpy(kept->url, input.url.data, input.url.size);
  kept->url[input.url.size] = 0;
  TEST_ASSERT_EQUAL_UINT64(0, kept->request);
  kept->request = task.request;
}

typedef struct wait_for_transform {
  mln_test_host* host;
  kept_transform kept;
} wait_for_transform;

static bool received_transform(void* data) {
  wait_for_transform* wait = data;
  mln_test_host_drain(wait->host, keep_transform, &wait->kept);
  return wait->kept.request != 0;
}

static uint64_t await_transform(
  mln_test_host* host, mln_runtime runtime, const char* url
) {
  wait_for_transform wait = {.host = host, .kept = {.runtime = runtime}};
  TEST_ASSERT_TRUE(mln_test_await(
    received_transform, &wait, mln_test_deadline_default(),
    "a transform request"
  ));
  TEST_ASSERT_EQUAL_STRING(url, wait.kept.url);
  return wait.kept.request;
}

static mln_buffer_view copy_view(const char* text) {
  const size_t size = strlen(text);
  char* copy = malloc(size);
  TEST_ASSERT_NOT_NULL(copy);
  memcpy(copy, text, size);
  return (mln_buffer_view){.data = copy, .size = size};
}

static void the_host_answers_a_dispatched_transform_later(void) {
  static const mln_test_http_route routes[] = {
    {.path = "/rewritten.json",
     .body = empty_style_json,
     .body_size = sizeof(empty_style_json) - 1},
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 1);
  char original[256];
  char rewritten[256];
  mln_test_http_server_url(
    server, "/original.json", original, sizeof(original)
  );
  mln_test_http_server_url(
    server, "/rewritten.json", rewritten, sizeof(rewritten)
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, original));

  const uint64_t request = await_transform(&host, runtime, original);
  // The host frees what its answer points to once the call returns.
  mln_msg_http_header* header = malloc(sizeof(*header));
  TEST_ASSERT_NOT_NULL(header);
  *header = (mln_msg_http_header){
    .name = copy_view("X-Token"),
    .value = copy_view("token"),
  };
  const mln_buffer_view url = copy_view(rewritten);
  const mln_msg_transform_answer answer = {
    .kind = MLN_TRANSFORM_ANSWER_SEND,
    .data.send_value = {.url = {true, url}, .headers = {header, 1}},
  };
  MLN_TEST_OK(mln_test_answer_transform(request, answer));
  free((char*)header->name.data);
  free((char*)header->value.data);
  free(header);
  free((char*)url.data);
  // The answer consumed the handle, so a second answer finds it gone and a
  // release does nothing.
  MLN_TEST_INVALID_STATE(
    mln_test_transform_request_rewrite(request, rewritten)
  );
  mln_handle_dispose(request, NULL);
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/rewritten.json")
  );
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/original.json")
  );
  char value[64];
  TEST_ASSERT_TRUE(mln_test_http_server_request_header(
    server, "/rewritten.json", 0, "X-Token", value, sizeof(value)
  ));
  TEST_ASSERT_EQUAL_STRING("token", value);

  mln_test_clear_transform(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
  mln_test_http_server_stop(server);
}

static void the_host_fails_a_dispatched_transform(void) {
  static const mln_test_http_route routes[] = {
    {.path = "/rewritten.json",
     .body = empty_style_json,
     .body_size = sizeof(empty_style_json) - 1},
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 1);
  char original[256];
  char rewritten[256];
  mln_test_http_server_url(
    server, "/original.json", original, sizeof(original)
  );
  mln_test_http_server_url(
    server, "/rewritten.json", rewritten, sizeof(rewritten)
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, original));
  const uint64_t request = await_transform(&host, runtime, original);

  // A retry time in the past retries now instead of after the default delay.
  const mln_msg_transform_answer answer = {
    .kind = MLN_TRANSFORM_ANSWER_FAIL,
    .data.fail_value = {
      .reason = MLN_RESOURCE_FAILURE_RATE_LIMIT,
      .message = MLN_BUFFER_LITERAL("no credential yet"),
      .retry_after_unix_ms = {true, 0}
    },
  };
  MLN_TEST_OK(mln_test_answer_transform(request, answer));
  MLN_TEST_INVALID_STATE(mln_test_answer_transform(request, answer));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "no credential yet"));

  // The retry asks the transform again for the original URL.
  const uint64_t retry = await_transform(&host, runtime, original);
  MLN_TEST_OK(mln_test_transform_request_rewrite(retry, rewritten));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/rewritten.json")
  );
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/original.json")
  );

  mln_test_clear_transform(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
  mln_test_http_server_stop(server);
}

static void an_empty_failure_uses_a_default_message(void) {
  mln_test_http_server* server = mln_test_http_server_start(NULL, 0);
  char original[256];
  mln_test_http_server_url(
    server, "/original.json", original, sizeof(original)
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, original));
  const uint64_t request = await_transform(&host, runtime, original);

  const mln_msg_transform_answer answer = {
    .kind = MLN_TRANSFORM_ANSWER_FAIL,
    .data.fail_value = {.reason = MLN_RESOURCE_FAILURE_OTHER},
  };
  MLN_TEST_OK(mln_test_answer_transform(request, answer));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "resource transform failed"));
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/original.json")
  );

  mln_test_clear_transform(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
  mln_test_http_server_stop(server);
}

static void a_refused_transform_answer_fails_its_request(void) {
  mln_test_http_server* server = mln_test_http_server_start(NULL, 0);
  char original[256];
  mln_test_http_server_url(
    server, "/original.json", original, sizeof(original)
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  const mln_msg_http_header bad[] = {
    {MLN_BUFFER_LITERAL("Bad Name"), MLN_BUFFER_LITERAL("secret")},
    {MLN_BUFFER_LITERAL("Authorization"), MLN_BUFFER_LITERAL("secret\r\n")},
    {MLN_BUFFER_LITERAL("Range"), MLN_BUFFER_LITERAL("bytes=0-1")},
  };
  for (size_t i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
    mln_map map = mln_test_create_map(runtime);
    MLN_TEST_OK(mln_test_map_set_style_url(map, original));
    const uint64_t request = await_transform(&host, runtime, original);
    const mln_msg_transform_answer answer = {
      .kind = MLN_TRANSFORM_ANSWER_SEND, .data.send_value.headers = {&bad[i], 1}
    };
    MLN_TEST_INVALID(mln_test_answer_transform(request, answer));
    MLN_TEST_INVALID_STATE(mln_test_transform_request_rewrite(request, NULL));
    char message[512];
    TEST_ASSERT_TRUE(
      mln_test_await_loading_failure(runtime, map, message, sizeof(message))
    );
    TEST_ASSERT_NULL(strstr(message, "secret"));
    mln_test_destroy_map(map);
  }
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/original.json")
  );
  mln_test_host_close(&host);
  mln_test_destroy_runtime(runtime);
  mln_test_http_server_stop(server);
}

static void an_unanswered_transform_fails_its_request(void) {
  mln_test_http_server* server = mln_test_http_server_start(NULL, 0);
  char released[256];
  char abandoned[256];
  mln_test_http_server_url(
    server, "/released.json", released, sizeof(released)
  );
  mln_test_http_server_url(
    server, "/abandoned.json", abandoned, sizeof(abandoned)
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  char message[512];

  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, released));
  MLN_TEST_OK(
    mln_handle_dispose(await_transform(&host, runtime, released), NULL)
  );
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  mln_test_destroy_map(map);

  // Closing the mailbox fails a request the host never drained.
  map = mln_test_create_map(runtime);
  const int wakes = atomic_load(&host.wakes);
  MLN_TEST_OK(mln_test_map_set_style_url(map, abandoned));
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&host.wakes, wakes + 1));
  mln_test_host_close(&host);
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/released.json")
  );
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/abandoned.json")
  );

  mln_test_clear_transform(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_http_server_stop(server);
}

static void clearing_a_transform_keeps_delivered_requests_answerable(void) {
  static const mln_test_http_route routes[] = {
    {.path = "/style.json",
     .body = empty_style_json,
     .body_size = sizeof(empty_style_json) - 1},
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 1);
  char url[256];
  mln_test_http_server_url(server, "/style.json", url, sizeof(url));
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  mln_test_enable_transform(runtime, &host);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, url));
  const uint64_t request = await_transform(&host, runtime, url);
  mln_test_clear_transform(runtime);
  mln_test_host_close(&host);
  MLN_TEST_OK(mln_test_transform_request_rewrite(request, NULL));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_http_server_stop(server);
}

#endif

MLN_TEST_GROUP {
#if MLN_TEST_PLATFORM_HTTP
  RUN_TEST(the_host_answers_a_dispatched_transform_later);
  RUN_TEST(the_host_fails_a_dispatched_transform);
  RUN_TEST(an_empty_failure_uses_a_default_message);
  RUN_TEST(a_refused_transform_answer_fails_its_request);
  RUN_TEST(an_unanswered_transform_fails_its_request);
  RUN_TEST(clearing_a_transform_keeps_delivered_requests_answerable);
#endif
}
