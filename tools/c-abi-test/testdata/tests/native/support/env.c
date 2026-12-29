
#if !defined(_WIN32)
#define _POSIX_C_SOURCE 200809L
#endif

#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "env.h"

#include "render.h"
#include "status.h"
#include "unity.h"
#include "wait.h"

static const char empty_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";
static const char background_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[{\"id\":\"background\",\"type\":"
  "\"background\",\"paint\":{\"background-color\":\"#102030\"}}]}";
static const char red_background_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[{\"id\":\"bg\","
  "\"type\":\"background\",\"paint\":{\"background-color\":\"#ff0000\"}}]}";

const mln_buffer_view mln_test_empty_style_json =
  MLN_BUFFER_LITERAL(empty_style_json);
const mln_buffer_view mln_test_background_style_json =
  MLN_BUFFER_LITERAL(background_style_json);
const mln_buffer_view mln_test_red_background_style_json =
  MLN_BUFFER_LITERAL(red_background_style_json);

#if defined(_WIN32)
#include <windows.h>
#else
#include <pthread.h>
#include <unistd.h>
#endif

// Per-thread record of the handles these helpers created. A failing assertion
// longjmps out of the test body, so suite teardown reclaims what the test still
// holds. Tracking is thread local so one thread's teardown leaves another
// thread's runtime alone.
static MLN_TEST_THREAD_LOCAL mln_runtime tracked_runtime;
static atomic_flag event_mailboxes_lock = ATOMIC_FLAG_INIT;
static struct {
  mln_runtime runtime;
  uint64_t mailbox;
} event_mailboxes[128];

static void lock_event_mailboxes(void) {
  while (atomic_flag_test_and_set_explicit(
    &event_mailboxes_lock, memory_order_acquire
  )) {
  }
}

uint64_t mln_test_event_mailbox(mln_runtime runtime) {
  lock_event_mailboxes();
  uint64_t mailbox = MLN_HANDLE_NULL;
  for (size_t index = 0; index < 128; ++index) {
    if (event_mailboxes[index].runtime == runtime) {
      mailbox = event_mailboxes[index].mailbox;
      break;
    }
  }
  atomic_flag_clear_explicit(&event_mailboxes_lock, memory_order_release);
  return mailbox;
}

void mln_test_configure_events(mln_runtime runtime, mln_wake wake) {
  uint64_t mailbox = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_mailbox_create(&wake, &mailbox, NULL));
  lock_event_mailboxes();
  size_t slot = 0;
  while (slot < 128 && event_mailboxes[slot].runtime != MLN_HANDLE_NULL) ++slot;
  if (slot < 128) {
    event_mailboxes[slot].runtime = runtime;
    event_mailboxes[slot].mailbox = mailbox;
  }
  atomic_flag_clear_explicit(&event_mailboxes_lock, memory_order_release);
  TEST_ASSERT_LESS_THAN_size_t(128, slot);
  mln_rpc_client client = {0};
  MLN_TEST_OK(mln_rpc_set_runtime_events(
    &client, runtime, true, mailbox, UINT64_MAX, NULL
  ));
  mln_rpc_close(&client);
}

static void release_event_mailbox(mln_runtime runtime) {
  lock_event_mailboxes();
  uint64_t mailbox = MLN_HANDLE_NULL;
  for (size_t index = 0; index < 128; ++index) {
    if (event_mailboxes[index].runtime == runtime) {
      mailbox = event_mailboxes[index].mailbox;
      event_mailboxes[index].runtime = MLN_HANDLE_NULL;
      event_mailboxes[index].mailbox = MLN_HANDLE_NULL;
      break;
    }
  }
  atomic_flag_clear_explicit(&event_mailboxes_lock, memory_order_release);
  mln_handle_dispose(mailbox, NULL);
}
static MLN_TEST_THREAD_LOCAL mln_map* tracked_maps;
static MLN_TEST_THREAD_LOCAL size_t tracked_map_count;
static MLN_TEST_THREAD_LOCAL size_t tracked_map_capacity;

// Grows before the handle exists: failing after creation would strand it.
static void reserve_map_slot(void) {
  if (tracked_map_count < tracked_map_capacity) {
    return;
  }
  const size_t capacity =
    tracked_map_capacity == 0 ? 8 : tracked_map_capacity * 2;
  mln_map* grown = realloc(tracked_maps, capacity * sizeof(*tracked_maps));
  TEST_ASSERT_NOT_NULL_MESSAGE(grown, "tracking a map failed");
  tracked_maps = grown;
  tracked_map_capacity = capacity;
}

static void release_empty_map_slots(void) {
  if (tracked_map_count == 0) {
    free(tracked_maps);
    tracked_maps = NULL;
    tracked_map_capacity = 0;
  }
}

static void track_map(mln_map map) {
  tracked_maps[tracked_map_count] = map;
  tracked_map_count += 1;
}

static void untrack_map(const mln_map map) {
  for (size_t index = 0; index < tracked_map_count; index += 1) {
    if (tracked_maps[index] == map) {
      tracked_maps[index] = tracked_maps[tracked_map_count - 1];
      tracked_map_count -= 1;
      release_empty_map_slots();
      return;
    }
  }
}

mln_status mln_test_runtime_release(mln_runtime runtime) {
  mln_test_rpc teardown = mln_test_rpc_open();
  mln_status status = mln_rpc_release_runtime(
    &teardown.client, runtime, teardown.mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  if (status == MLN_STATUS_OK) {
    mln_test_rpc_wait(&teardown);
    status = teardown.reply.status;
  }
  mln_test_rpc_close(&teardown);
  return status;
}

mln_status mln_test_open_runtime(
  mln_msg_create_runtime options, mln_runtime* out, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  mln_status status = mln_rpc_create_runtime(&client, options, out, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_runtime mln_test_create_runtime(void) {
  return mln_test_create_runtime_with_options((mln_msg_create_runtime){0});
}

mln_runtime mln_test_create_runtime_with_options(
  mln_msg_create_runtime options
) {
  mln_runtime runtime = MLN_HANDLE_NULL;
  // Event waits block on this wake rather than polling the queue.
  MLN_TEST_OK(mln_test_open_runtime(options, &runtime, MLN_TEST_DIAGNOSTIC));
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, runtime);
  mln_test_configure_events(runtime, mln_test_pulse_wake());
  tracked_runtime = runtime;
  return runtime;
}

mln_status mln_test_map_create_status(
  mln_runtime runtime, const mln_msg_create_map* options, mln_map* out_map
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_map map = MLN_HANDLE_NULL;
  mln_status status = mln_rpc_create_map(
    &rpc.client, runtime, *options, rpc.mailbox, 1, &map, MLN_TEST_DIAGNOSTIC
  );
  if (status != MLN_STATUS_OK) {
    mln_test_rpc_close(&rpc);
    return status;
  }
  status = mln_test_rpc_finish(&rpc);
  if (status != MLN_STATUS_OK) {
    (void)mln_handle_dispose(map, MLN_TEST_DIAGNOSTIC);
    return status;
  }
  *out_map = map;
  return MLN_STATUS_OK;
}

mln_status mln_test_rpc_finish(mln_test_rpc* rpc) {
  mln_test_rpc_wait(rpc);
  const mln_status status = rpc->reply.status;
  mln_test_rpc_close(rpc);
  return status;
}

mln_status mln_test_map_start_release(mln_map map, mln_test_rpc* teardown) {
  *teardown = mln_test_rpc_open();
  const mln_status status = mln_rpc_release_map(
    &teardown->client, map, teardown->mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  if (status != MLN_STATUS_OK) {
    mln_test_rpc_close(teardown);
    return status;
  }
  untrack_map(map);
  return MLN_STATUS_OK;
}

mln_status mln_test_map_release(mln_map map) {
  mln_test_rpc teardown;
  const mln_status status = mln_test_map_start_release(map, &teardown);
  if (status != MLN_STATUS_OK) return status;
  return mln_test_rpc_finish(&teardown);
}

mln_status mln_test_gpu_device_capabilities(
  mln_gpu_device device, mln_msg_gpu_device_capabilities* out,
  mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_gpu_device_capabilities(&client, device, out, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_render_capabilities(
  mln_map map, mln_msg_render_capabilities* out, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_render_capabilities(&client, map, out, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_demand_frame(
  mln_map map, mln_msg_frame_demand demand, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_demand_frame(&client, map, demand, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_service_driver(mln_map map, mln_diagnostic* diagnostic) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_service_driver_work(&client, map, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_render_snapshot(
  mln_map map, mln_msg_render_snapshot* snapshot, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_render_snapshot(&client, map, snapshot, diagnostic);
  if (status == MLN_STATUS_OK) snapshot->failure_message = (mln_buffer_view){0};
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_map_get_event_mask(mln_map map, uint64_t* out_mask) {
  if (out_mask == NULL) {
    return MLN_STATUS_INVALID_ARGUMENT;
  }
  mln_view_map_snapshot snapshot = {0};
  const mln_status status =
    mln_test_snapshot(map, &snapshot, MLN_TEST_DIAGNOSTIC);
  if (status == MLN_STATUS_OK) {
    *out_mask = snapshot.event_mask;
  }
  return status;
}

static MLN_TEST_THREAD_LOCAL mln_rpc_client snapshots;

mln_status mln_test_snapshot(
  mln_map map, mln_view_map_snapshot* out, mln_diagnostic* diagnostic
) {
  return mln_rpc_map_snapshot(&snapshots, map, out, diagnostic);
}

static MLN_TEST_THREAD_LOCAL mln_diagnostic test_diagnostic;

mln_diagnostic* mln_test_diagnostic(void) {
  test_diagnostic.size = sizeof(test_diagnostic);
  return &test_diagnostic;
}

const char* mln_test_last_error(void) { return test_diagnostic.message; }

mln_test_capabilities mln_test_library_capabilities(void) {
  mln_rpc_client client = {0};
  mln_test_capabilities result;
  MLN_TEST_OK(mln_rpc_capabilities(&client, &result, MLN_TEST_DIAGNOSTIC));
  mln_rpc_close(&client);
  return result;
}

mln_status mln_test_set_network_mode(uint8_t mode, mln_diagnostic* diagnostic) {
  mln_rpc_client client = {0};
  mln_status status = mln_rpc_set_network_mode(&client, mode, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_registry_builder mln_test_create_registry_builder(bool builtins) {
  mln_registry_builder builder;
  MLN_TEST_RPC_DISCARD(mln_rpc_create_registry_builder(
    &client, builtins, &builder, MLN_TEST_DIAGNOSTIC
  ));
  return builder;
}

mln_registry mln_test_build_registry(mln_registry_builder builder) {
  mln_registry registry;
  MLN_TEST_RPC_DISCARD(
    mln_rpc_build_registry(&client, builder, &registry, MLN_TEST_DIAGNOSTIC)
  );
  return registry;
}

mln_test_rpc mln_test_rpc_open(void) {
  mln_test_rpc rpc = {0};
  const mln_wake wake = mln_test_pulse_wake();
  MLN_TEST_OK(mln_mailbox_create(&wake, &rpc.mailbox, MLN_TEST_DIAGNOSTIC));
  return rpc;
}

bool mln_test_rpc_received(void* context) {
  mln_test_rpc* rpc = context;
  mln_reply* batch = &rpc->client.reply;
  MLN_TEST_OK(mln_mailbox_drain(rpc->mailbox, batch, MLN_TEST_DIAGNOSTIC));
  mln_wire_reader reader = {batch->message.data, batch->message.length};
  uint64_t count;
  TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  if (!count) {
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    return false;
  }
  TEST_ASSERT_EQUAL_UINT64(1, count);
  TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &rpc->reply));
  TEST_ASSERT_EQUAL_UINT64(1, rpc->reply.correlation);
  mln_wire_reader payload = {batch->payload.data, batch->payload.length};
  TEST_ASSERT_TRUE(
    mln_wire_take_payload(&payload, rpc->reply.payload_size, &rpc->payload)
  );
  TEST_ASSERT_EQUAL_size_t(0, payload.length);
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  return true;
}

void mln_test_rpc_wait(mln_test_rpc* rpc) {
  TEST_ASSERT_TRUE(mln_test_await(
    mln_test_rpc_received, rpc, mln_test_deadline_default(), "an RPC reply"
  ));
}

void mln_test_rpc_close(mln_test_rpc* rpc) {
  MLN_TEST_OK(mln_handle_dispose(rpc->mailbox, NULL));
  mln_rpc_close(&rpc->client);
}

void mln_test_rpc_expect(
  mln_test_rpc* rpc, mln_status status, const char* fragment
) {
  const mln_buffer_view diagnostic = rpc->reply.diagnostic;
  char* text = malloc(diagnostic.size + 1);
  TEST_ASSERT_NOT_NULL(text);
  if (diagnostic.size) memcpy(text, diagnostic.data, diagnostic.size);
  text[diagnostic.size] = 0;
  TEST_ASSERT_EQUAL_INT_MESSAGE(status, rpc->reply.status, text);
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(text, fragment), text);
  free(text);
}

mln_status mln_test_rpc_text(
  mln_test_rpc* rpc, char* out, size_t capacity, bool* found
) {
  mln_test_rpc_wait(rpc);
  const mln_status status = rpc->reply.status;
  mln_msg_option_string result = {0};
  if (status == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc->reply.message.data, rpc->reply.message.size};
    switch (rpc->reply.opcode) {
      case MLN_OP_FEATURE_STATE:
      case MLN_OP_GLOBAL_STATE:
      case MLN_OP_LOADED_STYLE_JSON:
      case MLN_OP_STYLE_SOURCES_JSON:
        result.present = true;
        TEST_ASSERT_TRUE(mln_wire_read_string(&reader, &result.value));
        break;
      default:
        TEST_ASSERT_TRUE(mln_wire_read_option_string(&reader, &result));
        break;
    }
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
  }
  if (found) *found = result.present;
  TEST_ASSERT_LESS_THAN_size_t(capacity, result.value.size);
  if (result.value.size) memcpy(out, result.value.data, result.value.size);
  out[result.value.size] = 0;
  mln_test_rpc_close(rpc);
  return status;
}

void mln_test_begin_group(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_begin_command_group(
    &rpc.client, map, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  mln_test_rpc_wait(&rpc);
  TEST_ASSERT_EQUAL_UINT32(MLN_OP_BEGIN_COMMAND_GROUP, rpc.reply.opcode);
  MLN_TEST_OK(rpc.reply.status);
  mln_test_rpc_close(&rpc);
}

uint64_t mln_test_end_group(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_end_command_group(
    &rpc.client, map, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  mln_test_rpc_wait(&rpc);
  TEST_ASSERT_EQUAL_UINT32(MLN_OP_END_COMMAND_GROUP, rpc.reply.opcode);
  MLN_TEST_OK(rpc.reply.status);
  const uint64_t generation = rpc.reply.render_update_generation;
  mln_test_rpc_close(&rpc);
  return generation;
}

mln_status mln_test_resize(
  mln_map map, mln_msg_logical_extent extent, mln_test_rpc* rpc
) {
  if (rpc)
    return mln_rpc_resize(
      &rpc->client, map, extent, rpc->mailbox, 1, MLN_TEST_DIAGNOSTIC
    );
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_resize(&client, map, extent, 0, 0, MLN_TEST_DIAGNOSTIC);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_map_request_repaint(mln_map map) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_request_repaint(&client, map, 0, 0, MLN_TEST_DIAGNOSTIC);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_submit_settings(
  mln_map map, mln_msg_map_settings settings, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_set_map_settings(&client, map, settings, 0, 0, diagnostic);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_map_set_event_mask(mln_map map, uint64_t mask) {
  return mln_test_submit_settings(
    map, (mln_msg_map_settings){.event_mask = {true, mask}}, MLN_TEST_DIAGNOSTIC
  );
}

mln_status mln_test_map_set_style_json(mln_map map, mln_buffer_view json) {
  mln_rpc_client client = {0};
  mln_status status =
    mln_rpc_set_style_json(&client, map, json, 0, 0, MLN_TEST_DIAGNOSTIC);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_map_set_style_url(mln_map map, const char* url) {
  mln_rpc_client client = {0};
  mln_status status = mln_rpc_set_style_url(
    &client, map, mln_buffer_view_from_cstr(url), 0, 0, MLN_TEST_DIAGNOSTIC
  );
  mln_rpc_close(&client);
  return status;
}

mln_map mln_test_create_map_with_options(
  mln_runtime runtime, const mln_msg_create_map* options
) {
  mln_map map = MLN_HANDLE_NULL;
  reserve_map_slot();
  MLN_TEST_OK(mln_test_map_create_status(runtime, options, &map));
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, map);
  track_map(map);
  return map;
}

mln_msg_create_map mln_test_map_options(void) {
  mln_msg_create_map options = {0};
  options.initial_extent =
    (mln_msg_logical_extent){.width = 256, .height = 256, .scale_factor = 1.0};
  return options;
}

mln_map mln_test_create_map(mln_runtime runtime) {
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 64;
  options.initial_extent.height = 64;
  return mln_test_create_map_with_options(runtime, &options);
}

mln_map mln_test_create_styled_map(mln_runtime runtime) {
  const mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  return map;
}

void mln_test_destroy_runtime(mln_runtime runtime) {
  MLN_TEST_OK(mln_test_runtime_release(runtime));
  release_event_mailbox(runtime);
  if (tracked_runtime == runtime) {
    tracked_runtime = MLN_HANDLE_NULL;
  }
}

mln_status mln_test_map_fence(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_status status =
    mln_rpc_style_url(&rpc.client, map, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC);
  if (status == MLN_STATUS_OK) {
    mln_test_rpc_wait(&rpc);
    status = rpc.reply.status;
  }
  mln_test_rpc_close(&rpc);
  return status;
}

static void park_worker(void* context) { mln_test_gate_park(context); }

bool mln_test_park_map_worker(mln_map map, mln_test_gate* gate) {
  const mln_wake wake = {.callback = park_worker, .user_data = gate};
  mln_test_rpc rpc = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &rpc.mailbox, NULL));
  MLN_TEST_OK(mln_rpc_camera(&rpc.client, map, rpc.mailbox, 1, NULL));
  const bool entered = mln_test_gate_wait_entered(gate);
  mln_test_rpc_close(&rpc);
  return entered;
}

void mln_test_destroy_map(mln_map map) {
  mln_test_rpc teardown;
  MLN_TEST_OK(mln_test_map_start_release(map, &teardown));
  mln_test_rpc_close(&teardown);
}

bool mln_test_fixture_path(
  const char* relative_path, char* out_path, size_t out_path_capacity
) {
  const char* fixture_dir = getenv("MLN_FFI_TEST_FIXTURE_DIR");
  TEST_ASSERT_TRUE_MESSAGE(
    fixture_dir != NULL && fixture_dir[0] != '\0',
    "MLN_FFI_TEST_FIXTURE_DIR is unset; run the suite through ctest"
  );

  const int written =
    snprintf(out_path, out_path_capacity, "%s/%s", fixture_dir, relative_path);
  return written >= 0 && (size_t)written < out_path_capacity;
}

void mln_test_temp_path(const char* name, char* out_path, size_t capacity) {
  const char* directory = getenv("TMPDIR");
#if defined(_WIN32)
  char windows_directory[MAX_PATH + 1];
  if (directory == NULL || directory[0] == '\0') {
    const DWORD size =
      GetTempPathA(sizeof(windows_directory), windows_directory);
    directory =
      size > 0 && size < sizeof(windows_directory) ? windows_directory : NULL;
  }
  const unsigned long process = (unsigned long)GetCurrentProcessId();
#else
  const unsigned long process = (unsigned long)getpid();
#endif
  // Absolute, because cases name these files in file:// URLs.
  if (directory == NULL || directory[0] == '\0') {
#if defined(_WIN32)
    directory = ".";
#else
    directory = "/tmp";
#endif
  }
  const size_t length = strlen(directory);
  const bool has_separator = length > 0 && (directory[length - 1] == '/' ||
                                            directory[length - 1] == '\\');
  const int written = snprintf(
    out_path, capacity, "%s%smln-native-%lu-%s", directory,
    has_separator ? "" : "/", process, name
  );
  TEST_ASSERT_TRUE_MESSAGE(
    written > 0 && (size_t)written < capacity, "the temporary path does not fit"
  );
  (void)remove(out_path);
}

uint8_t* mln_test_read_fixture(const char* relative_path, size_t* out_size) {
  if (out_size != NULL) {
    *out_size = 0;
  }
  char path[1024];
  if (!mln_test_fixture_path(relative_path, path, sizeof(path))) {
    return NULL;
  }

  FILE* file = fopen(path, "rb");
  if (file == NULL) {
    return NULL;
  }
  if (fseek(file, 0, SEEK_END) != 0) {
    fclose(file);
    return NULL;
  }
  const long length = ftell(file);
  if (length < 0 || fseek(file, 0, SEEK_SET) != 0) {
    fclose(file);
    return NULL;
  }

  uint8_t* bytes = malloc((size_t)length == 0 ? 1 : (size_t)length);
  if (bytes == NULL) {
    fclose(file);
    return NULL;
  }
  const size_t read_count = fread(bytes, 1, (size_t)length, file);
  fclose(file);
  if (read_count != (size_t)length) {
    free(bytes);
    return NULL;
  }
  if (out_size != NULL) {
    *out_size = read_count;
  }
  return bytes;
}

struct mln_test_thread {
  void (*entry)(void*);
  void* argument;
#if defined(_WIN32)
  HANDLE handle;
#else
  pthread_t handle;
#endif
};

// Every thread the suite starts releases its graphics device here: on browser
// WebGPU a thread that returns still holding one is never reported as exited.
#if defined(_WIN32)
static DWORD WINAPI thread_trampoline(LPVOID argument) {
  mln_test_thread* thread = argument;
  thread->entry(thread->argument);
  mln_test_release_thread_gpu_resources();
  return 0;
}
#else
static void* thread_trampoline(void* argument) {
  mln_test_thread* thread = argument;
  thread->entry(thread->argument);
  mln_test_release_thread_gpu_resources();
  return NULL;
}
#endif

mln_test_thread* mln_test_thread_start(void (*entry)(void*), void* argument) {
  mln_test_thread* thread = calloc(1, sizeof(*thread));
  TEST_ASSERT_NOT_NULL(thread);
  thread->entry = entry;
  thread->argument = argument;
#if defined(_WIN32)
  thread->handle = CreateThread(NULL, 0, thread_trampoline, thread, 0, NULL);
  TEST_ASSERT_NOT_NULL(thread->handle);
#else
  TEST_ASSERT_EQUAL_INT(
    0, pthread_create(&thread->handle, NULL, thread_trampoline, thread)
  );
#endif
  return thread;
}

void mln_test_thread_join(mln_test_thread* thread) {
  if (thread == NULL) {
    return;
  }
#if defined(_WIN32)
  WaitForSingleObject(thread->handle, INFINITE);
  CloseHandle(thread->handle);
#else
  pthread_join(thread->handle, NULL);
#endif
  free(thread);
}

static bool visit_batch(
  mln_runtime runtime, mln_wire_reader reader, mln_test_event_visit visit,
  mln_test_reply_visit reply, void* context
) {
  uint64_t count;
  if (!mln_wire_read_u64(&reader, &count)) return false;
  for (uint64_t i = 0; i < count; ++i) {
    mln_msg_envelope envelope;
    if (!mln_wire_read_envelope(&reader, &envelope) || envelope.payload_size)
      return false;
    if (envelope.correlation == UINT64_MAX) {
      if (
        envelope.opcode != MLN_OP_SET_RUNTIME_EVENTS ||
        envelope.status != MLN_STATUS_OK
      )
        return false;
    } else if (envelope.correlation != 0) {
      if (!reply) return false;
      reply(&envelope, context);
    } else {
      mln_wire_reader body = {envelope.message.data, envelope.message.size};
      mln_view_notice notice;
      if (
        envelope.opcode || envelope.status ||
        !mln_wire_read_notice(&body, &notice) || body.length ||
        notice.kind != MLN_NOTICE_RUNTIME_EVENTS ||
        notice.data.runtime_events_value.runtime != runtime
      )
        return false;
      mln_wire_sequence events = notice.data.runtime_events_value.events;
      for (size_t j = 0; j < events.count; ++j) {
        mln_view_runtime_event event = {0};
        if (!mln_wire_read_runtime_event(&events.items, &event)) return false;
        if (visit) visit(&event, context);
      }
    }
  }
  return reader.length == 0;
}

mln_status mln_test_dispatch_with_replies(
  mln_runtime runtime, mln_test_event_visit visit, mln_test_reply_visit reply,
  void* context
) {
  mln_reply batch = {0};
  mln_status status = mln_mailbox_drain(
    mln_test_event_mailbox(runtime), &batch, MLN_TEST_DIAGNOSTIC
  );
  mln_wire_reader reader = {batch.message.data, batch.message.length};
  if (
    status == MLN_STATUS_OK &&
    !visit_batch(runtime, reader, visit, reply, context)
  ) {
    status = MLN_STATUS_NATIVE_ERROR;
  }
  mln_reply_free(&batch);
  return status;
}

mln_status mln_test_dispatch_events(
  mln_runtime runtime, mln_test_event_visit visit, void* context
) {
  return mln_test_dispatch_with_replies(runtime, visit, NULL, context);
}

size_t mln_test_drain_all(mln_runtime runtime) {
  return mln_test_drain_counting(runtime, UINT32_MAX);
}

typedef struct type_count {
  uint32_t type;
  size_t total;
} type_count;

static void count_type(const mln_view_runtime_event* event, void* context) {
  type_count* count = context;
  if (count->type == UINT32_MAX || event->payload.kind == count->type)
    count->total += 1;
}

size_t mln_test_drain_counting(mln_runtime runtime, uint32_t type) {
  type_count count = {.type = type};
  (void)mln_test_dispatch_events(runtime, count_type, &count);
  return count.total;
}

typedef struct event_search {
  mln_runtime runtime;
  mln_test_event_match match;
  void* context;
  bool matched;
  bool drain_failed;
} event_search;

static void match_event(const mln_view_runtime_event* event, void* context) {
  event_search* search = context;
  if (!search->matched) search->matched = search->match(event, search->context);
}

// Dispatches the whole queue, so a match leaves the queue empty and the events
// after it discarded.
static bool drain_until_match(void* context) {
  event_search* search = context;
  if (
    mln_test_dispatch_events(search->runtime, match_event, search) !=
    MLN_STATUS_OK
  ) {
    search->drain_failed = true;
    return true;
  }
  return search->matched;
}

bool mln_test_await_event_matching(
  mln_runtime runtime, mln_test_event_match match, void* context,
  mln_test_deadline deadline
) {
  event_search search = {
    .runtime = runtime,
    .match = match,
    .context = context,
  };
  return mln_test_await(drain_until_match, &search, deadline, "an event") &&
         !search.drain_failed;
}

typedef struct match_count {
  mln_test_event_match match;
  void* context;
  size_t total;
} match_count;

static void count_match(const mln_view_runtime_event* event, void* context) {
  match_count* count = context;
  if (count->match(event, count->context)) count->total += 1;
}

size_t mln_test_drain_counting_matching(
  mln_runtime runtime, mln_test_event_match match, void* context
) {
  match_count count = {.match = match, .context = context};
  (void)mln_test_dispatch_events(runtime, count_match, &count);
  return count.total;
}

typedef struct event_copy {
  uint32_t type;
  mln_map source;
  mln_view_runtime_event* out_event;
  char* out_message;
  size_t message_capacity;
} event_copy;

static bool copy_matching_event(
  const mln_view_runtime_event* event, void* context
) {
  event_copy* copy = context;
  if (
    event->payload.kind != copy->type ||
    (copy->source != MLN_HANDLE_NULL && event->source != copy->source)
  ) {
    return false;
  }
  if (copy->out_event != NULL) {
    *copy->out_event = *event;
  }
  if (copy->out_message != NULL && copy->message_capacity > 0) {
    size_t copied = event->message.size;
    if (copied > copy->message_capacity - 1) {
      copied = copy->message_capacity - 1;
    }
    if (copied > 0) {
      memcpy(copy->out_message, event->message.data, copied);
    }
    copy->out_message[copied] = '\0';
  }
  return true;
}

bool mln_test_await_event(
  mln_runtime runtime, uint32_t type, mln_map source,
  mln_view_runtime_event* out_event, char* out_message, size_t message_capacity
) {
  event_copy copy = {
    .type = type,
    .source = source,
    .out_event = out_event,
    .out_message = out_message,
    .message_capacity = message_capacity,
  };
  return mln_test_await_event_matching(
    runtime, copy_matching_event, &copy, mln_test_deadline_default()
  );
}

typedef struct flag_while_draining {
  mln_runtime runtime;
  const atomic_bool* flag;
} flag_while_draining;

static bool drained_flag_is_set(void* context) {
  flag_while_draining* wait = context;
  if (atomic_load(wait->flag)) {
    return true;
  }
  // Drain so the queue does not grow without bound while the flag is unset.
  mln_test_drain_all(wait->runtime);
  return atomic_load(wait->flag);
}

bool mln_test_wait_until_deadline(
  mln_runtime runtime, const atomic_bool* flag, mln_test_deadline deadline
) {
  flag_while_draining wait = {.runtime = runtime, .flag = flag};
  return mln_test_await(drained_flag_is_set, &wait, deadline, "a flag");
}

bool mln_test_wait_until(mln_runtime runtime, const atomic_bool* flag) {
  return mln_test_wait_until_deadline(
    runtime, flag, mln_test_deadline_default()
  );
}

void mln_test_load_style_and_wait(mln_map map, mln_buffer_view json) {
  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, json, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
}

bool mln_test_reclaim_thread_resources(void) {
  mln_rpc_close(&snapshots);
  // Render session before map before runtime: the C API keeps a map with a live
  // session and a runtime with live maps alive on purpose.
  bool reclaimed = mln_test_render_reclaim_thread_sessions();
  while (tracked_map_count > 0) {
    tracked_map_count -= 1;
    (void)mln_test_map_release(tracked_maps[tracked_map_count]);
    reclaimed = true;
  }
  release_empty_map_slots();
  if (tracked_runtime != MLN_HANDLE_NULL) {
    (void)mln_test_runtime_release(tracked_runtime);
    release_event_mailbox(tracked_runtime);
    tracked_runtime = MLN_HANDLE_NULL;
    reclaimed = true;
  }
  return reclaimed;
}
