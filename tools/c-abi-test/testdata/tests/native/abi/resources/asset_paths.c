// An asset:// style resolves under the runtime's asset path.

#include "support/resources.h"
#include "support/test_support.h"

static void host_string_views_reject_nul_and_null_data_with_a_length(void) {
  const mln_buffer_view invalid[] = {
    MLN_BUFFER_LITERAL("before\0after"),
    {.data = NULL, .size = 1},
  };
  for (size_t index = 0; index < sizeof(invalid) / sizeof(invalid[0]);
       ++index) {
    mln_runtime runtime = MLN_HANDLE_NULL;
    mln_msg_create_runtime options = {0};
    options.asset_path = (mln_msg_option_string){true, invalid[index]};
    MLN_TEST_INVALID(mln_test_open_runtime(options, &runtime, NULL));
    options.asset_path = (mln_msg_option_string){true, (mln_buffer_view){0}};
    options.cache_path = (mln_msg_option_string){true, invalid[index]};
    MLN_TEST_INVALID(mln_test_open_runtime(options, &runtime, NULL));
    TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, runtime);
  }
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  for (size_t index = 0; index < sizeof(invalid) / sizeof(invalid[0]);
       ++index) {
    mln_rpc_client client = {0};
    MLN_TEST_INVALID(
      mln_rpc_set_style_url(&client, map, invalid[index], 0, 0, NULL)
    );
    mln_test_rpc rpc = mln_test_rpc_open();
    MLN_TEST_INVALID(mln_rpc_merge_offline_regions(
      &client, runtime, invalid[index], rpc.mailbox, 1, NULL
    ));
    mln_test_rpc_close(&rpc);
    mln_rpc_close(&client);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The browser and OpenHarmony have no asset directory on disk. Android reads
// its packaged assets only for a path under /android_asset/, so a directory on
// disk resolves there as it does on the desktop and simulator targets.
#if !defined(__OHOS__)

static const char empty_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

static void an_asset_style_resolves_under_the_runtime_asset_path(void) {
  char path[1024];
  mln_test_temp_path("asset-style.json", path, sizeof(path));
  FILE* file = fopen(path, "wb");
  TEST_ASSERT_NOT_NULL(file);
  TEST_ASSERT_EQUAL_size_t(
    sizeof(empty_style_json) - 1,
    fwrite(empty_style_json, 1, sizeof(empty_style_json) - 1, file)
  );
  TEST_ASSERT_EQUAL_INT(0, fclose(file));

  char directory[1024];
  (void)snprintf(directory, sizeof(directory), "%s", path);
  char* separator = strrchr(directory, '/');
  char* backslash = strrchr(directory, '\\');
  if (backslash != NULL && (separator == NULL || backslash > separator)) {
    separator = backslash;
  }
  TEST_ASSERT_NOT_NULL(separator);
  char url[1100];
  (void)snprintf(url, sizeof(url), "asset://%s", separator + 1);
  *separator = '\0';

  mln_msg_create_runtime options = {0};
  options.asset_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(directory)};
  mln_runtime runtime = mln_test_create_runtime_with_options(options);
  mln_map map = mln_test_create_map(runtime);
  const size_t url_size = strlen(url);
  url[url_size] = '!';
  url[url_size + 1] = '\0';
  MLN_TEST_RPC_OK(mln_rpc_set_style_url(
    &rpc.client, map, (mln_buffer_view){.data = url, .size = url_size},
    rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE_MESSAGE(mln_test_await_style_loaded(runtime, map), url);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  (void)remove(path);
}

#endif

MLN_TEST_GROUP {
  RUN_TEST(host_string_views_reject_nul_and_null_data_with_a_length);
#if !defined(__OHOS__)
  RUN_TEST(an_asset_style_resolves_under_the_runtime_asset_path);
#endif
}
