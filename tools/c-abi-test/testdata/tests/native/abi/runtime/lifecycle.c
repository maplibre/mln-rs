// Runtime and map lifecycle through the public ABI: creation and its
// validation, stale and foreign handles, and release.

#include <math.h>
#include <stdio.h>
#include <string.h>

#include "support/resources.h"
#include "support/test_support.h"

static void runtime_options_with_zero_workers(void* descriptor) {
  mln_msg_create_runtime* options = descriptor;
  options->worker_thread_count.present = true;
  options->worker_thread_count.value = 0;
}

static void runtime_options_with_twelve_workers(void* descriptor) {
  mln_msg_create_runtime* options = descriptor;
  options->worker_thread_count.present = true;
  options->worker_thread_count.value = 12;
}

static void runtime_options_with_user_agent(void* descriptor) {
  ((mln_msg_create_runtime*)descriptor)->user_agent =
    (mln_msg_option_string){true, MLN_BUFFER_LITERAL("MyApp/1.0")};
}

static void runtime_options_with_line_break_user_agent(void* descriptor) {
  ((mln_msg_create_runtime*)descriptor)->user_agent = (mln_msg_option_string){
    true, MLN_BUFFER_LITERAL("MyApp/1.0\r\nX-Injected: 1")
  };
}

static void runtime_options_with_whitespace_user_agent(void* descriptor) {
  ((mln_msg_create_runtime*)descriptor)->user_agent =
    (mln_msg_option_string){true, MLN_BUFFER_LITERAL("   ")};
}

static const mln_test_validation_case runtime_option_cases[] = {
  {"defaults", NULL, MLN_STATUS_OK, NULL},
  {"twelve workers", runtime_options_with_twelve_workers, MLN_STATUS_OK, NULL},
  {"zero workers", runtime_options_with_zero_workers,
   MLN_STATUS_INVALID_ARGUMENT, "worker_thread_count"},
  {"valid user_agent", runtime_options_with_user_agent, MLN_STATUS_OK, NULL},
  {"user_agent with line break", runtime_options_with_line_break_user_agent,
   MLN_STATUS_INVALID_ARGUMENT, "User-Agent"},
  {"whitespace user_agent", runtime_options_with_whitespace_user_agent,
   MLN_STATUS_INVALID_ARGUMENT, "User-Agent"},
};

// A rejected creation leaves the output null; an accepted one is released at
// once so that the table creates nothing it leaves behind.
static mln_status create_runtime_from(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  (void)context;
  mln_runtime runtime = MLN_HANDLE_NULL;
  const mln_status status = mln_test_open_runtime(
    *(const mln_msg_create_runtime*)descriptor, &runtime, diagnostic
  );
  if (status == MLN_STATUS_OK) {
    MLN_TEST_OK(mln_test_runtime_release(runtime));
  } else {
    TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, runtime);
  }
  return status;
}

static void runtime_creation_validates_its_options(void) {
  const mln_msg_create_runtime defaults = {0};
  mln_test_run_validation_table(
    runtime_option_cases,
    sizeof(runtime_option_cases) / sizeof(*runtime_option_cases), &defaults,
    sizeof(defaults), create_runtime_from, NULL
  );

  MLN_TEST_INVALID(mln_test_open_runtime(defaults, NULL, NULL));
  mln_msg_create_runtime bad = {.registry = {true, UINT64_MAX}};
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_INVALID(mln_test_open_runtime(bad, &runtime, NULL));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, runtime);
}

// Creation fails, naming the path, when the cache file can't be created, and
// creates the file when it can.
static void runtime_creation_opens_its_cache_database(void) {
  char directory[1024];
  mln_test_temp_path("missing-directory", directory, sizeof(directory));
  char unwritable[1100];
  (void)snprintf(unwritable, sizeof(unwritable), "%s/cache.db", directory);
  mln_msg_create_runtime options = {0};
  options.cache_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(unwritable)};
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_INVALID(
    mln_test_open_runtime(options, &runtime, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, runtime);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(mln_test_last_error(), unwritable), mln_test_last_error()
  );

  char writable[1024];
  mln_test_temp_path("lifecycle-cache.db", writable, sizeof(writable));
  (void)remove(writable);
  options.cache_path =
    (mln_msg_option_string){true, mln_buffer_view_from_cstr(writable)};
  runtime = mln_test_create_runtime_with_options(options);
  FILE* file = fopen(writable, "rb");
  TEST_ASSERT_NOT_NULL_MESSAGE(file, "creation didn't create the cache file");
  (void)fclose(file);
  mln_test_destroy_runtime(runtime);
  (void)remove(writable);
}

// Null options create a runtime with the defaults, which can host a map.
static void empty_options_create_a_runtime_with_the_defaults(void) {
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_test_open_runtime((mln_msg_create_runtime){0}, &runtime, NULL)
  );
  mln_map map = mln_test_create_map(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void expect_runtime_calls_reject(
  mln_runtime handle, mln_status expected
) {
  const mln_msg_create_map map_options = mln_test_map_options();
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_STATUS(expected, mln_test_runtime_release(handle));
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_STATUS(
    expected,
    mln_rpc_set_runtime_events(&rpc.client, handle, true, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_STATUS(
    expected, mln_rpc_create_map(
                &rpc.client, handle, map_options, rpc.mailbox, 1, &map, NULL
              )
  );
  mln_test_rpc_close(&rpc);
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, map);
}

// The null handle and a live handle of another kind name no runtime, so every
// runtime entry point rejects them as invalid arguments. A released runtime
// once named one, so the same entry points report it as invalid state.
static void runtime_calls_reject_a_value_that_names_no_runtime(void) {
  mln_runtime live = mln_test_create_runtime();
  mln_map map = mln_test_create_map(live);
  mln_runtime released = mln_test_create_runtime();
  mln_test_destroy_runtime(released);

  expect_runtime_calls_reject(MLN_HANDLE_NULL, MLN_STATUS_INVALID_ARGUMENT);
  expect_runtime_calls_reject(map, MLN_STATUS_INVALID_ARGUMENT);
  expect_runtime_calls_reject(released, MLN_STATUS_INVALID_STATE);

  MLN_TEST_OK(mln_test_map_request_repaint(map));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(live);
}

static void map_options_with_unknown_mode(void* descriptor) {
  ((mln_msg_create_map*)descriptor)->map_mode = 999;
}

// The initial extent is required, so the zeroed default options are rejected.
static void map_options_without_extent(void* descriptor) {
  *(mln_msg_create_map*)descriptor = (mln_msg_create_map){0};
}

static void map_options_with_zero_width(void* descriptor) {
  ((mln_msg_create_map*)descriptor)->initial_extent.width = 0;
}

static void map_options_with_infinite_scale(void* descriptor) {
  ((mln_msg_create_map*)descriptor)->initial_extent.scale_factor = INFINITY;
}

static const mln_test_validation_case map_creation_cases[] = {
  {"unknown map mode", map_options_with_unknown_mode,
   MLN_STATUS_INVALID_ARGUMENT, NULL},
  {"zero initial extent", map_options_without_extent,
   MLN_STATUS_INVALID_ARGUMENT, "initial extent"},
  {"zero width", map_options_with_zero_width, MLN_STATUS_INVALID_ARGUMENT,
   "initial extent"},
  {"infinite scale factor", map_options_with_infinite_scale,
   MLN_STATUS_INVALID_ARGUMENT, "initial extent"},
};

static mln_status create_map_from(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_map map = MLN_HANDLE_NULL;
  const mln_status status = mln_rpc_create_map(
    &rpc.client, *(const mln_runtime*)context,
    *(const mln_msg_create_map*)descriptor, rpc.mailbox, 1, &map, diagnostic
  );
  TEST_ASSERT_NOT_EQUAL_INT(MLN_STATUS_OK, status);
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, map);
  TEST_ASSERT_FALSE(mln_test_rpc_received(&rpc));
  mln_test_rpc_close(&rpc);
  return status;
}

static void map_creation_validates_its_options(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_msg_create_map defaults = mln_test_map_options();
  mln_test_run_validation_table(
    map_creation_cases,
    sizeof(map_creation_cases) / sizeof(*map_creation_cases), &defaults,
    sizeof(defaults), create_map_from, &runtime
  );
  mln_test_destroy_runtime(runtime);
}

static void map_creation_checks_its_output(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_msg_create_map options = mln_test_map_options();
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_INVALID(mln_rpc_create_map(
    &rpc.client, runtime, options, rpc.mailbox, 1, NULL, NULL
  ));
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_rpc_create_map(
    &rpc.client, runtime, options, rpc.mailbox, 1, &map, NULL
  ));
  MLN_TEST_OK(mln_test_rpc_finish(&rpc));
  MLN_TEST_OK(mln_test_map_release(map));
  mln_test_destroy_runtime(runtime);
}

static void style_functions_reject_null_inputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_INVALID(mln_test_map_set_style_json(map, (mln_buffer_view){0}));
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_INVALID(mln_rpc_style_url(&rpc.client, map, 0, 0, NULL));
  MLN_TEST_INVALID(mln_rpc_loaded_style_json(
    &rpc.client, MLN_HANDLE_NULL, rpc.mailbox, 1, NULL
  ));
  MLN_TEST_INVALID(
    mln_rpc_style_url(&rpc.client, MLN_HANDLE_NULL, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_FALSE(mln_test_rpc_received(&rpc));
  mln_test_rpc_close(&rpc);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void release_preflight_keeps_a_runtime_with_a_live_child(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_STATUS(MLN_STATUS_INVALID_STATE, mln_test_runtime_release(runtime));

  mln_test_clear_transform(runtime);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct creator_thread_probe {
  mln_runtime runtime;
  mln_map map;
  mln_status status;
} creator_thread_probe;

static void create_on_temporary_thread(void* argument) {
  creator_thread_probe* probe = argument;
  const mln_msg_create_runtime options = {0};
  probe->status = mln_test_open_runtime(options, &probe->runtime, NULL);
  if (probe->status != MLN_STATUS_OK) return;

  const mln_msg_create_map map_options = mln_test_map_options();
  probe->status =
    mln_test_map_create_status(probe->runtime, &map_options, &probe->map);
  if (probe->status != MLN_STATUS_OK) {
    (void)mln_test_runtime_release(probe->runtime);
  }
}

static void runtime_and_map_outlive_the_creating_host_thread(void) {
  creator_thread_probe probe = {.status = MLN_STATUS_NATIVE_ERROR};
  mln_test_thread_join(
    mln_test_thread_start(create_on_temporary_thread, &probe)
  );
  MLN_TEST_OK(probe.status);

  const mln_msg_logical_extent extent = {320, 240, 1.0};
  mln_test_rpc resize = mln_test_rpc_open();
  mln_status resize_status = mln_test_resize(probe.map, extent, &resize);
  if (resize_status == MLN_STATUS_OK)
    resize_status = mln_test_rpc_finish(&resize);
  else
    mln_test_rpc_close(&resize);
  mln_view_map_snapshot snapshot = {0};
  const mln_status snapshot_status =
    mln_test_snapshot(probe.map, &snapshot, NULL);
  const mln_status map_release_status = mln_test_map_release(probe.map);
  const mln_status runtime_release_status =
    mln_test_runtime_release(probe.runtime);

  MLN_TEST_OK(resize_status);
  MLN_TEST_OK(snapshot_status);
  TEST_ASSERT_EQUAL_UINT32(extent.width, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(extent.height, snapshot.view.extent.height);
  MLN_TEST_OK(map_release_status);
  MLN_TEST_OK(runtime_release_status);
}

typedef struct release_probe {
  mln_runtime runtime;
  mln_test_rpc rpc;
  atomic_int status;
} release_probe;

static mln_runtime create_untracked_runtime(void) {
  const mln_msg_create_runtime options = {0};
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_open_runtime(options, &runtime, NULL));
  return runtime;
}

static void release_from_foreign_thread(void* argument) {
  release_probe* probe = argument;
  atomic_store(
    &probe->status,
    mln_rpc_release_runtime(
      &probe->rpc.client, probe->runtime, probe->rpc.mailbox, 1, NULL
    )
  );
}

static void accepted_release_is_any_thread_and_retires_the_handle(void) {
  mln_runtime runtime = create_untracked_runtime();
  release_probe probe = {
    .runtime = runtime,
    .rpc = mln_test_rpc_open(),
  };
  atomic_init(&probe.status, MLN_STATUS_NATIVE_ERROR);
  mln_test_thread* thread =
    mln_test_thread_start(release_from_foreign_thread, &probe);
  mln_test_thread_join(thread);
  MLN_TEST_OK(atomic_load(&probe.status));

  MLN_TEST_INVALID_STATE(mln_test_runtime_release(runtime));
  mln_test_rpc_wait(&probe.rpc);
  MLN_TEST_OK(probe.rpc.reply.status);
  mln_test_rpc_close(&probe.rpc);
}

static void disposing_the_runtime_keeps_existing_maps_alive(void) {
  mln_runtime runtime = create_untracked_runtime();
  mln_map map = MLN_HANDLE_NULL;
  const mln_msg_create_map options = mln_test_map_options();
  MLN_TEST_OK(mln_test_map_create_status(runtime, &options, &map));
  MLN_TEST_OK(mln_handle_dispose(runtime, NULL));
  MLN_TEST_INVALID_STATE(mln_test_runtime_release(runtime));
  MLN_TEST_OK(mln_test_map_fence(map));
  MLN_TEST_OK(mln_handle_dispose(map, NULL));
}

// A dispose after a release or another dispose succeeds, and leaves the
// handle retired.
static void dispose_after_a_teardown_succeeds(void) {
  const mln_msg_create_map map_options = mln_test_map_options();
  mln_runtime runtime = create_untracked_runtime();
  mln_map released_map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_map_create_status(runtime, &map_options, &released_map));
  MLN_TEST_OK(mln_test_map_release(released_map));
  MLN_TEST_OK(mln_handle_dispose(released_map, NULL));

  mln_map disposed_map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_map_create_status(runtime, &map_options, &disposed_map));
  MLN_TEST_OK(mln_handle_dispose(disposed_map, NULL));
  MLN_TEST_OK(mln_handle_dispose(disposed_map, NULL));
  MLN_TEST_INVALID_STATE(mln_test_map_release(disposed_map));

  MLN_TEST_OK(mln_handle_dispose(runtime, NULL));
  MLN_TEST_OK(mln_handle_dispose(runtime, NULL));
  MLN_TEST_INVALID_STATE(mln_test_runtime_release(runtime));

  mln_runtime released_runtime = mln_test_create_runtime();
  mln_test_destroy_runtime(released_runtime);
  MLN_TEST_OK(mln_handle_dispose(released_runtime, NULL));
}

// The null handle leaves nothing to dispose of, and a value that the library
// never issued is no handle.
static void dispose_accepts_the_null_handle_and_rejects_what_is_no_handle(
  void
) {
  MLN_TEST_OK(mln_handle_dispose(MLN_HANDLE_NULL, NULL));
  MLN_TEST_INVALID(mln_handle_dispose(UINT64_C(0xFF00000000000001), NULL));
}

typedef struct retirement_wait {
  atomic_bool entered;
  atomic_bool other_released;
  atomic_bool observed_other;
  atomic_bool returned;
} retirement_wait;

static void wait_for_other_retirement(void* user_data) {
  retirement_wait* wait = user_data;
  mln_test_flag_set(&wait->entered);
  atomic_store(
    &wait->observed_other, mln_test_wait_for_flag(&wait->other_released)
  );
  mln_test_flag_set(&wait->returned);
}

static void a_release_wake_can_wait_for_another_runtime(void) {
  retirement_wait wait = {0};
  mln_msg_create_runtime options = {0};
  mln_runtime waiting = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_open_runtime(options, &waiting, NULL));
  const mln_runtime other = create_untracked_runtime();
  const mln_wake wake = {
    .callback = wait_for_other_retirement, .user_data = &wait
  };
  mln_test_rpc waiting_release = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &waiting_release.mailbox, NULL));
  MLN_TEST_OK(mln_rpc_release_runtime(
    &waiting_release.client, waiting, waiting_release.mailbox, 1, NULL
  ));
  const bool entered = mln_test_wait_for_flag(&wait.entered);
  const mln_status other_status = mln_test_runtime_release(other);
  mln_test_flag_set(&wait.other_released);
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&wait.returned));
  mln_test_rpc_wait(&waiting_release);
  MLN_TEST_OK(waiting_release.reply.status);
  mln_test_rpc_close(&waiting_release);
  TEST_ASSERT_TRUE(entered);
  MLN_TEST_OK(other_status);
  TEST_ASSERT_TRUE(atomic_load(&wait.observed_other));
}

typedef struct release_parent {
  mln_runtime runtime;
  mln_test_rpc* release;
  atomic_bool submitted;
  atomic_int submission_status;
} release_parent;

static void release_runtime_from_map_completion(void* user_data) {
  release_parent* parent = user_data;
  atomic_store(
    &parent->submission_status, mln_rpc_release_runtime(
                                  &parent->release->client, parent->runtime,
                                  parent->release->mailbox, 1, NULL
                                )
  );
  mln_test_flag_set(&parent->submitted);
}

static void a_map_release_completion_can_release_its_runtime(void) {
  const mln_runtime runtime = create_untracked_runtime();
  mln_map map = MLN_HANDLE_NULL;
  const mln_msg_create_map map_options = mln_test_map_options();
  MLN_TEST_OK(mln_test_map_create_status(runtime, &map_options, &map));
  mln_test_rpc runtime_release = mln_test_rpc_open();
  release_parent parent = {
    .runtime = runtime,
    .release = &runtime_release,
    .submission_status = MLN_STATUS_NATIVE_ERROR,
  };
  const mln_wake wake = {
    .callback = release_runtime_from_map_completion, .user_data = &parent
  };
  mln_test_rpc release = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &release.mailbox, NULL));
  MLN_TEST_OK(
    mln_rpc_release_map(&release.client, map, release.mailbox, 1, NULL)
  );
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&parent.submitted));
  MLN_TEST_OK(atomic_load(&parent.submission_status));
  MLN_TEST_OK(mln_test_rpc_finish(&release));
  MLN_TEST_OK(mln_test_rpc_finish(&runtime_release));
}

MLN_TEST_GROUP {
  RUN_TEST(runtime_creation_validates_its_options);
  RUN_TEST(runtime_creation_opens_its_cache_database);
  RUN_TEST(empty_options_create_a_runtime_with_the_defaults);
  RUN_TEST(runtime_calls_reject_a_value_that_names_no_runtime);
  RUN_TEST(map_creation_validates_its_options);
  RUN_TEST(map_creation_checks_its_output);
  RUN_TEST(style_functions_reject_null_inputs);
  RUN_TEST(disposing_the_runtime_keeps_existing_maps_alive);
  RUN_TEST(dispose_after_a_teardown_succeeds);
  RUN_TEST(dispose_accepts_the_null_handle_and_rejects_what_is_no_handle);
  RUN_TEST(release_preflight_keeps_a_runtime_with_a_live_child);
  RUN_TEST(accepted_release_is_any_thread_and_retires_the_handle);
  RUN_TEST(runtime_and_map_outlive_the_creating_host_thread);
  RUN_TEST(a_release_wake_can_wait_for_another_runtime);
  RUN_TEST(a_map_release_completion_can_release_its_runtime);
}
