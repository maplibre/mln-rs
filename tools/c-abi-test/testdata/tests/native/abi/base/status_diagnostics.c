// The status and diagnostic contract every call shares, and what the library
// reports about its own build.

#include "support/test_support.h"

static void a_failed_call_writes_its_diagnostic_and_a_successful_call_clears_it(
  void
) {
  mln_diagnostic diagnostic = {.size = sizeof(diagnostic)};
  mln_view_map_snapshot view = {0};
  MLN_TEST_INVALID(mln_test_snapshot(MLN_HANDLE_NULL, &view, &diagnostic));
  TEST_ASSERT_GREATER_THAN_size_t(0, strlen(diagnostic.message));

  mln_reply reply = {0};
  const mln_buffer_view empty = {0};
  MLN_TEST_OK(
    mln_call_sync(MLN_OP_NETWORK_STATE, 0, empty, empty, &reply, &diagnostic)
  );
  mln_reply_free(&reply);
  TEST_ASSERT_EQUAL_size_t(0, strlen(diagnostic.message));
}

static void a_diagnostic_is_written_within_its_declared_size(void) {
  mln_diagnostic diagnostic;
  memset(&diagnostic, 'x', sizeof(diagnostic));
  diagnostic.size = (uint32_t)(offsetof(mln_diagnostic, message) + 4);
  mln_view_map_snapshot view = {0};
  MLN_TEST_INVALID(mln_test_snapshot(MLN_HANDLE_NULL, &view, &diagnostic));
  TEST_ASSERT_EQUAL_size_t(3, strlen(diagnostic.message));
  TEST_ASSERT_EQUAL_INT('x', diagnostic.message[4]);
}

// A style that fails to parse completes with the parser's text, which the
// loading-failed event repeats.
static void a_malformed_style_fails_with_the_parser_text(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_drain_all(runtime);

  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL("{"), rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&rpc);
  MLN_TEST_STATUS(MLN_STATUS_INVALID_ARGUMENT, rpc.reply.status);
  char diagnostic[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
  TEST_ASSERT_GREATER_THAN_size_t(0, rpc.reply.diagnostic.size);
  TEST_ASSERT_LESS_THAN_size_t(sizeof(diagnostic), rpc.reply.diagnostic.size);
  memcpy(diagnostic, rpc.reply.diagnostic.data, rpc.reply.diagnostic.size);
  diagnostic[rpc.reply.diagnostic.size] = 0;
  mln_test_rpc_close(&rpc);

  mln_view_runtime_event event = {0};
  char message[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
  TEST_ASSERT_TRUE(mln_test_await_event(
    runtime, MLN_EVENT_KIND_MAP_LOADING_FAILED, map, &event, message,
    sizeof(message)
  ));
  TEST_ASSERT_EQUAL_STRING(diagnostic, message);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void android_initialization_requires_its_environment_and_context(void) {
  int sentinel = 0;
  mln_diagnostic diagnostic = {.size = sizeof(diagnostic)};
  MLN_TEST_INVALID(mln_android_init(NULL, &sentinel, &diagnostic));
  TEST_ASSERT_EQUAL_STRING(
    "jni_env and context must not be null", diagnostic.message
  );
#ifndef __ANDROID__
  MLN_TEST_STATUS(
    MLN_STATUS_UNSUPPORTED, mln_android_init(&sentinel, &sentinel, &diagnostic)
  );
  TEST_ASSERT_EQUAL_STRING(
    "Android initialization is not supported", diagnostic.message
  );
#endif
}

// The reported render backends decide which render targets a binding offers. A
// build can draw with more backends than the preset's.
static void the_library_reports_its_built_backend(void) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  const uint32_t expected = MLN_RENDER_BACKEND_FLAG_METAL;
#elif defined(MLN_FFI_TEST_BACKEND_VULKAN)
  const uint32_t expected = MLN_RENDER_BACKEND_FLAG_VULKAN;
#elif defined(MLN_FFI_TEST_BACKEND_OPENGL)
  const uint32_t expected = MLN_RENDER_BACKEND_FLAG_OPEN_GL;
#else
#error "the native suite builds for exactly one render backend"
#endif
  TEST_ASSERT_EQUAL_HEX32(
    expected, mln_test_library_capabilities().render_backends & expected
  );
}

static void a_reply_is_reusable_after_a_failure_and_free(void) {
  const mln_buffer_view empty = {0};
  const mln_buffer_view extra = MLN_BUFFER_LITERAL("x");
  const mln_buffer_view invalid = {NULL, 1};
  mln_reply reply = {0};
  MLN_TEST_OK(
    mln_call_sync(MLN_OP_CAPABILITIES, 0, empty, empty, &reply, NULL)
  );
  TEST_ASSERT_NOT_NULL(reply.message.data);
  MLN_TEST_INVALID(
    mln_call_sync(MLN_OP_CAPABILITIES, 1, empty, empty, &reply, NULL)
  );
  MLN_TEST_INVALID(
    mln_call_sync(MLN_OP_CAPABILITIES, 0, invalid, empty, &reply, NULL)
  );
  MLN_TEST_INVALID(
    mln_call_sync(MLN_OP_CAPABILITIES, 0, extra, empty, &reply, NULL)
  );
  MLN_TEST_INVALID(
    mln_call_sync(MLN_OP_CAPABILITIES, 0, empty, extra, &reply, NULL)
  );
  MLN_TEST_INVALID(mln_call_sync(UINT32_MAX, 0, empty, empty, &reply, NULL));
  MLN_TEST_OK(
    mln_call_sync(MLN_OP_NETWORK_STATE, 0, empty, empty, &reply, NULL)
  );
  TEST_ASSERT_EQUAL_size_t(2, reply.message.length);
  mln_reply_free(&reply);
  TEST_ASSERT_NULL(reply.message.data);
  TEST_ASSERT_EQUAL_size_t(0, reply.message.length);
  TEST_ASSERT_EQUAL_size_t(0, reply.message.capacity);
  mln_reply_free(&reply);
  mln_reply_free(NULL);
  MLN_TEST_OK(
    mln_call_sync(MLN_OP_NETWORK_STATE, 0, empty, empty, &reply, NULL)
  );
  mln_reply_free(&reply);
}

MLN_TEST_GROUP {
  RUN_TEST(a_reply_is_reusable_after_a_failure_and_free);
  RUN_TEST(a_failed_call_writes_its_diagnostic_and_a_successful_call_clears_it);
  RUN_TEST(a_diagnostic_is_written_within_its_declared_size);
  RUN_TEST(a_malformed_style_fails_with_the_parser_text);
  RUN_TEST(android_initialization_requires_its_environment_and_context);
  RUN_TEST(the_library_reports_its_built_backend);
}
