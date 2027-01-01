// A provider mailbox owns requests until the host drains them.
#include "support/resources.h"
#include "support/test_support.h"

static const char inline_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

typedef struct request_log {
  mln_test_host host;
  mln_runtime runtime;
  uint64_t request;
  bool cancelled;
} request_log;

static void record_request(
  void* data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  request_log* log = data;
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  if (notice->kind == MLN_NOTICE_REQUEST_CANCELLED) {
    TEST_ASSERT_NOT_EQUAL_UINT64(0, log->request);
    TEST_ASSERT_EQUAL_UINT64(
      log->request, notice->data.request_cancelled_value
    );
    TEST_ASSERT_FALSE(log->cancelled);
    log->cancelled = true;
    return;
  }
  TEST_ASSERT_EQUAL_UINT64(0, log->request);
  const mln_msg_resource_request* request =
    mln_test_resource(notice, &log->request);
  TEST_ASSERT_NOT_NULL(request);
  TEST_ASSERT_EQUAL_UINT64(log->runtime, request->runtime);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_TYPE_STYLE, request->resource_type);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_USAGE_ONLINE, request->usage);
  TEST_ASSERT_FALSE(request->range.present);
  const char url[] = "host://style.json";
  TEST_ASSERT_EQUAL_size_t(sizeof(url) - 1, request->url.size);
  TEST_ASSERT_EQUAL_MEMORY(url, request->url.data, sizeof(url) - 1);
}

static bool got_request(void* data) {
  request_log* log = data;
  mln_test_host_drain(&log->host, record_request, log);
  return log->request != 0;
}

static bool got_cancel(void* data) {
  request_log* log = data;
  return got_request(log) && log->cancelled;
}

static mln_map start_request(request_log* log) {
  log->runtime = mln_test_create_runtime();
  mln_test_host_open(&log->host, NULL, NULL);
  mln_test_enable_provider(
    log->runtime, &log->host, (mln_msg_resource_provider){0}
  );
  const int wakes = atomic_load(&log->host.wakes);
  mln_map map = mln_test_create_map(log->runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "host://style.json"));
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&log->host.wakes, wakes + 1));
  return map;
}

static void a_drained_request_outlives_its_provider_and_mailbox(void) {
  request_log log = {0};
  mln_map map = start_request(&log);
  TEST_ASSERT_TRUE(got_request(&log));
  mln_test_clear_provider(log.runtime);
  mln_test_host_close(&log.host);
  bool cancelled = true;
  MLN_TEST_OK(mln_test_request_cancelled(log.request, &cancelled));
  TEST_ASSERT_FALSE(cancelled);
  // A malformed frame fails before ownership transfers.
  uint8_t invalid = 0xff;
  mln_reply reply = {0};
  MLN_TEST_INVALID(mln_call_sync(
    MLN_OP_ANSWER_RESOURCE, log.request, (mln_buffer_view){&invalid, 1},
    (mln_buffer_view){0}, &reply, NULL
  ));
  mln_reply_free(&reply);
  const mln_test_response response = mln_test_text_response(inline_style_json);
  MLN_TEST_OK(mln_test_request_answer(log.request, &response));
  MLN_TEST_INVALID_STATE(mln_test_request_pass_through(log.request));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(log.runtime, map));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(log.runtime);
}

static void cancellation_follows_the_request_even_before_its_first_drain(void) {
  for (int drain = 0; drain < 2; ++drain) {
    request_log log = {0};
    mln_map map = start_request(&log);
    if (drain) TEST_ASSERT_TRUE(got_request(&log));
    mln_test_destroy_map(map);
    TEST_ASSERT_TRUE(mln_test_await(
      got_cancel, &log, mln_test_deadline_default(), "request cancellation"
    ));
    bool cancelled = false;
    MLN_TEST_OK(mln_test_request_cancelled(log.request, &cancelled));
    TEST_ASSERT_TRUE(cancelled);
    MLN_TEST_INVALID_STATE(mln_test_request_pass_through(log.request));
    MLN_TEST_INVALID_STATE(mln_test_request_cancelled(log.request, &cancelled));
    mln_test_host_close(&log.host);
    mln_test_destroy_runtime(log.runtime);
  }
}

typedef struct cancellation_probe {
  atomic_uint_fast64_t handle;
  atomic_bool disposed;
} cancellation_probe;

static void dispose_cancelled(
  void* data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  cancellation_probe* probe = data;
  if (notice->kind == MLN_NOTICE_RESOURCE_REQUEST) {
    atomic_store(&probe->handle, notice->data.resource_request_value.request);
    mln_test_pulse();
  } else if (notice->kind == MLN_NOTICE_REQUEST_CANCELLED) {
    const uint64_t handle = notice->data.request_cancelled_value;
    if (
      handle == atomic_load(&probe->handle) &&
      mln_handle_dispose(handle, NULL) == MLN_STATUS_OK
    )
      mln_test_flag_set(&probe->disposed);
  }
}

static bool request_started(void* data) {
  return atomic_load(&((cancellation_probe*)data)->handle) != 0;
}

static void a_cancellation_wake_can_dispose_the_request(void) {
  cancellation_probe probe = {0};
  mln_test_host host;
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_serve(runtime, &host, dispose_cancelled, &probe);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "host://cancelled.json"));
  TEST_ASSERT_TRUE(mln_test_await(
    request_started, &probe, mln_test_deadline_default(), "request delivery"
  ));
  mln_test_destroy_map(map);
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe.disposed));
  bool cancelled;
  MLN_TEST_INVALID_STATE(
    mln_test_request_cancelled(atomic_load(&probe.handle), &cancelled)
  );
  mln_test_host_close(&host);
  mln_test_destroy_runtime(runtime);
}

static void closing_a_mailbox_fails_an_unread_request(void) {
  request_log log = {0};
  mln_map map = start_request(&log);
  mln_test_host_close(&log.host);
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(log.runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(log.runtime);
}

static void an_invalid_route_does_not_install_a_provider(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_resource_route route = {
    .url_prefix = MLN_BUFFER_LITERAL("a\0b")
  };
  const mln_msg_option_resource_provider input = {
    true, {.routes = {&route, 1}}
  };
  MLN_TEST_INVALID(mln_rpc_set_resource_provider(
    &rpc.client, runtime, input, rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_FALSE(mln_test_rpc_received(&rpc));
  MLN_TEST_OK(mln_rpc_set_resource_provider(
    &rpc.client, runtime, (mln_msg_option_resource_provider){0}, rpc.mailbox, 1,
    NULL
  ));
  MLN_TEST_OK(mln_test_rpc_finish(&rpc));
  mln_test_destroy_runtime(runtime);
}

#if MLN_TEST_PLATFORM_HTTP
#include "support/http_server.h"
static void answer_with_style(
  void* data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  if (!mln_test_resource(notice, &handle)) return;
  atomic_fetch_add((atomic_int*)data, 1);
  const mln_test_response response = mln_test_text_response(inline_style_json);
  mln_test_request_answer(handle, &response);
}
static void load_style(mln_runtime runtime, const char* url) {
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, url));
  TEST_ASSERT_TRUE_MESSAGE(mln_test_await_style_loaded(runtime, map), url);
  mln_test_destroy_map(map);
}

static void routes_match_on_resource_type_and_url_prefix(void) {
  static const mln_test_http_route served[] = {
    {.path = "/native/style.json",
     .body = inline_style_json,
     .body_size = sizeof(inline_style_json) - 1},
  };
  mln_test_http_server* server = mln_test_http_server_start(served, 1);
  char routed_prefix[256];
  char routed_url[256];
  char native_url[256];
  mln_test_http_server_url(
    server, "/routed/", routed_prefix, sizeof(routed_prefix)
  );
  mln_test_http_server_url(
    server, "/routed/style.json", routed_url, sizeof(routed_url)
  );
  mln_test_http_server_url(
    server, "/native/style.json", native_url, sizeof(native_url)
  );
  static atomic_int calls;
  atomic_store(&calls, 0);
  const uint32_t tile = MLN_RESOURCE_TYPE_TILE, style = MLN_RESOURCE_TYPE_STYLE;
  const mln_msg_resource_route routes[] = {
    {.kinds = {&tile, 1}},
    {.kinds = {&style, 1},
     .url_prefix = mln_buffer_view_from_cstr(routed_prefix)},
  };
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_host_open(&host, answer_with_style, &calls);
  mln_test_enable_provider(
    runtime, &host, (mln_msg_resource_provider){.routes = {routes, 2}}
  );
  // Submitting copied both the route and its prefix.
  memset(routed_prefix, 0, sizeof(routed_prefix));
  load_style(runtime, routed_url);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&calls));
  TEST_ASSERT_EQUAL_INT(
    0, mln_test_http_server_requests(server, "/routed/style.json")
  );
  load_style(runtime, native_url);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&calls));
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/native/style.json")
  );

  mln_test_clear_provider(runtime);
  mln_test_host_close(&host);
  mln_test_destroy_runtime(runtime);
  mln_test_http_server_stop(server);
}

#endif

MLN_TEST_GROUP {
  RUN_TEST(a_drained_request_outlives_its_provider_and_mailbox);
  RUN_TEST(cancellation_follows_the_request_even_before_its_first_drain);
  RUN_TEST(a_cancellation_wake_can_dispose_the_request);
  RUN_TEST(closing_a_mailbox_fails_an_unread_request);
  RUN_TEST(an_invalid_route_does_not_install_a_provider);
#if MLN_TEST_PLATFORM_HTTP
  RUN_TEST(routes_match_on_resource_type_and_url_prefix);
#endif
}
