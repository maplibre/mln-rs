// Transforms for a host that cannot run code on a MapLibre thread: rules, which
// the library applies itself.

#include <stdlib.h>
#include <string.h>

#include "support/resources.h"
#include "support/test_support.h"

#if MLN_TEST_PLATFORM_HTTP
#include "support/http_server.h"
#endif

#if defined(__OHOS__)
#define MLN_TEST_HEADER_TRANSFORM_SUPPORTED 0
#else
#define MLN_TEST_HEADER_TRANSFORM_SUPPORTED 1
#endif

static const char empty_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

#if MLN_TEST_PLATFORM_HTTP && MLN_TEST_HEADER_TRANSFORM_SUPPORTED
static mln_buffer_view copy_view(const char* text) {
  const size_t size = strlen(text);
  char* copy = malloc(size);
  TEST_ASSERT_NOT_NULL(copy);
  memcpy(copy, text, size);
  return (mln_buffer_view){.data = copy, .size = size};
}
#endif

// Rules that the library can't read leave the transform as it was.
static void rule_registrations_reject_rules_they_cannot_read(void) {
  mln_runtime runtime = mln_test_create_runtime();
#if MLN_TEST_HEADER_TRANSFORM_SUPPORTED
  mln_diagnostic diagnostic = {.size = sizeof(diagnostic)};
  const mln_http_header_rule null_headers = {
    .size = sizeof(mln_http_header_rule),
    .kinds = MLN_RESOURCE_KIND_FLAG_ALL,
    .url = MLN_BUFFER_LITERAL("custom://headers"),
    .header_count = 1,
  };
  mln_http_header_transform transform = {
    .size = sizeof(mln_http_header_transform),
    .rules = &null_headers,
    .rule_count = 1,
    .rule_size = sizeof(mln_http_header_rule),
  };
  mln_test_completion completion = mln_test_completion_default(0);
  MLN_TEST_INVALID(mln_runtime_set_http_header_transform(
    runtime, &transform, &completion.descriptor, &diagnostic
  ));
  mln_test_completion_reject(&completion);
  mln_test_completion_destroy(&completion);
  TEST_ASSERT_NOT_NULL(strstr(diagnostic.message, "headers"));

  // A rule smaller than this header's struct has no size to step by.
  mln_http_header_rule undersized_rule = {.size = sizeof(mln_http_header_rule)};
  undersized_rule.size = sizeof(undersized_rule) - sizeof(uint64_t);
  undersized_rule.url = (mln_buffer_view)MLN_BUFFER_LITERAL("custom://headers");
  transform.rules = &undersized_rule;
  MLN_TEST_INVALID(mln_test_set_http_header_transform(runtime, &transform));

  const mln_http_header_rule unknown_kinds = {
    .size = sizeof(mln_http_header_rule),
    .kinds = 1U << 31U,
    .url = MLN_BUFFER_LITERAL("custom://headers"),
  };
  transform.rules = &unknown_kinds;
  MLN_TEST_INVALID(mln_test_set_http_header_transform(runtime, &transform));
#endif
  const mln_resource_transform_rule unknown_flags = {
    .size = sizeof(mln_resource_transform_rule),
    .flags = 1U << 31U,
    .url = MLN_BUFFER_LITERAL("custom://query"),
  };
  const mln_resource_transform query_transform = {
    .size = sizeof(mln_resource_transform),
    .rules = &unknown_flags,
    .rule_count = 1,
    .rule_size = sizeof(mln_resource_transform_rule),
  };
  MLN_TEST_INVALID(mln_test_set_resource_transform(runtime, &query_transform));
  mln_test_destroy_runtime(runtime);
}

#if MLN_TEST_PLATFORM_HTTP && MLN_TEST_HEADER_TRANSFORM_SUPPORTED

static void load_style(mln_runtime runtime, const char* url) {
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, url));
  TEST_ASSERT_TRUE_MESSAGE(mln_test_await_style_loaded(runtime, map), url);
  mln_test_destroy_map(map);
}

static void the_first_matching_header_rule_supplies_its_headers(void) {
  static const mln_test_http_route routes[] = {
    {.path = "/style.json",
     .body = empty_style_json,
     .body_size = sizeof(empty_style_json) - 1},
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 1);
  char url[256];
  mln_test_http_server_url(server, "/style.json", url, sizeof(url));

  // The first rule's last header is one that the library drops.
  mln_http_header first[] = {
    {.name = copy_view("X-Token"), .value = copy_view("first")},
    {.name = copy_view("X-Extra"), .value = copy_view("extra")},
    {.name = copy_view("Authorization"), .value = copy_view("secret\r\n")},
  };
  mln_http_header second[] = {
    {.name = copy_view("X-Token"), .value = copy_view("second")},
    {.name = copy_view("X-Second"), .value = copy_view("second")},
    {.name = copy_view("X-Third"), .value = copy_view("third")},
  };
  // A glob of more than 4096 tokens matches no request.
  static char long_glob[4097];
  memset(long_glob, '?', sizeof(long_glob));
  mln_http_header_rule rules[] = {
    {.size = sizeof(mln_http_header_rule),
     .kinds = MLN_RESOURCE_KIND_FLAG_ALL,
     .flags = MLN_URL_MATCH_FLAG_GLOB,
     .url = {.data = long_glob, .size = sizeof(long_glob)},
     .headers = second,
     .header_count = 3},
    {.size = sizeof(mln_http_header_rule),
     .kinds = MLN_RESOURCE_KIND_FLAG_TILE,
     .flags = MLN_URL_MATCH_FLAG_GLOB,
     .url = copy_view("**"),
     .headers = second,
     .header_count = 3},
    {.size = sizeof(mln_http_header_rule),
     .kinds = MLN_RESOURCE_KIND_FLAG_STYLE,
     .flags = MLN_URL_MATCH_FLAG_GLOB,
     .url = copy_view("http://127.0.0.1:*/**"),
     .headers = first,
     .header_count = 3},
    {.size = sizeof(mln_http_header_rule),
     .kinds = MLN_RESOURCE_KIND_FLAG_ALL,
     .flags = MLN_URL_MATCH_FLAG_GLOB,
     .url = copy_view("**"),
     .headers = second,
     .header_count = 3},
  };
  const mln_http_header_transform transform = {
    .size = sizeof(mln_http_header_transform),
    .rules = rules,
    .rule_count = sizeof(rules) / sizeof(rules[0]),
    .rule_size = sizeof(mln_http_header_rule),
  };
  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_OK(mln_test_set_http_header_transform(runtime, &transform));
  for (size_t index = 0; index < 3; index += 1) {
    free((char*)first[index].name.data);
    free((char*)first[index].value.data);
    free((char*)second[index].name.data);
    free((char*)second[index].value.data);
  }
  for (size_t index = 1; index < sizeof(rules) / sizeof(rules[0]); index += 1) {
    free((char*)rules[index].url.data);
  }
  memset(first, 0, sizeof(first));
  memset(second, 0, sizeof(second));

  load_style(runtime, url);
  char value[64];
  TEST_ASSERT_TRUE(mln_test_http_server_request_header(
    server, "/style.json", 0, "X-Token", value, sizeof(value)
  ));
  TEST_ASSERT_EQUAL_STRING("first", value);
  TEST_ASSERT_TRUE(mln_test_http_server_request_header(
    server, "/style.json", 0, "X-Extra", value, sizeof(value)
  ));
  TEST_ASSERT_FALSE(mln_test_http_server_request_header(
    server, "/style.json", 0, "X-Second", value, sizeof(value)
  ));
  TEST_ASSERT_FALSE(mln_test_http_server_request_header(
    server, "/style.json", 0, "Authorization", value, sizeof(value)
  ));

  MLN_TEST_OK(mln_test_clear_http_header_transform(runtime));
  mln_test_destroy_runtime(runtime);
  mln_test_http_server_stop(server);
}

#endif

MLN_TEST_GROUP {
  RUN_TEST(rule_registrations_reject_rules_they_cannot_read);
#if MLN_TEST_PLATFORM_HTTP && MLN_TEST_HEADER_TRANSFORM_SUPPORTED
  RUN_TEST(the_first_matching_header_rule_supplies_its_headers);
#endif
}
