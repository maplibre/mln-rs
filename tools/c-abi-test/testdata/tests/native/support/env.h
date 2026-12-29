#ifndef MLN_NATIVE_TESTS_ENV_H
#define MLN_NATIVE_TESTS_ENV_H

// Runtime and map fixtures, event draining, fixture files, and host threads.
//
// The runtime fixture installs an event mailbox with a wake
// that pulses, so event waits block until the runtime publishes.

#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "maplibre_native_c.h"
#include "maplibre_rpc.h"
#include "wait.h"

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_MSC_VER) && !defined(__clang__)
#define MLN_TEST_THREAD_LOCAL __declspec(thread)
#else
#define MLN_TEST_THREAD_LOCAL _Thread_local
#endif

#define MLN_BUFFER_LITERAL(literal) \
  ((mln_buffer_view){.data = (literal), .size = sizeof(literal) - 1})

// Inline style documents the suite loads so a test never reaches the network.
// The empty one parses with no layer, the background one paints one opaque
// layer, and the red one paints a layer a readback can recognize.
extern const mln_buffer_view mln_test_empty_style_json;
extern const mln_buffer_view mln_test_background_style_json;
extern const mln_buffer_view mln_test_red_background_style_json;

static inline mln_buffer_view mln_test_buffer_view(
  const void* data, size_t size
) {
  return (mln_buffer_view){.data = data, .size = size};
}

// Whether the `size` bytes at `bytes` are all zero. Only for a value without
// padding, since the C API promises nothing about padding bytes.
static inline bool mln_test_all_zero(const void* bytes, size_t size) {
  const unsigned char* byte = (const unsigned char*)bytes;
  for (size_t index = 0; index < size; index += 1) {
    if (byte[index] != 0) return false;
  }
  return true;
}

// The calling thread's diagnostic, which these helpers pass to every C API
// call. Tests pass MLN_TEST_DIAGNOSTIC to direct calls whose message they read.
mln_diagnostic* mln_test_diagnostic(void);
#define MLN_TEST_DIAGNOSTIC mln_test_diagnostic()
const char* mln_test_last_error(void);

// What this build of the library renders with, which the library must answer.
typedef mln_msg_capabilities mln_test_capabilities;

mln_test_capabilities mln_test_library_capabilities(void);
mln_status mln_test_set_network_mode(uint8_t mode, mln_diagnostic* diagnostic);

// Open an untracked runtime, leaving lifetime management to the test.
mln_status mln_test_open_runtime(
  mln_msg_create_runtime options, mln_runtime* out, mln_diagnostic* diagnostic
);

// These helpers track what they create per calling thread so the suite can
// reclaim handles a test left behind. The matching destroy helpers untrack.
mln_runtime mln_test_create_runtime(void);
// The same, from options the case fills in, with a mailbox.
mln_runtime mln_test_create_runtime_with_options(
  mln_msg_create_runtime options
);
// Queries the map's style URL after earlier commands and waits for the result.
// A snapshot read after it observes earlier discarded commands. The query
// publishes nothing and cannot fence work that the runtime worker starts on
// its own, such as handling a frame that a render session finished.
mln_status mln_test_map_fence(mln_map map);
// Parks the runtime worker in a camera query wake without publishing a render
// update.
bool mln_test_park_map_worker(mln_map map, mln_test_gate* gate);
mln_status mln_test_runtime_release(mln_runtime runtime);
// Map options with a 256 by 256 initial extent at one device pixel per UI
// pixel, the extent the cases assume unless they set their own.
mln_msg_create_map mln_test_map_options(void);
mln_map mln_test_create_map(mln_runtime runtime);
// mln_test_create_map() with mln_test_empty_style_json loaded, for a case
// that edits the style, which a map accepts only once a style has loaded.
mln_map mln_test_create_styled_map(mln_runtime runtime);
mln_map mln_test_create_map_with_options(
  mln_runtime runtime, const mln_msg_create_map* options
);
mln_status mln_test_map_create_status(
  mln_runtime runtime, const mln_msg_create_map* options, mln_map* out_map
);
typedef struct {
  mln_rpc_client client;
  uint64_t mailbox;
  mln_msg_envelope reply;
  mln_buffer_view payload;
} mln_test_rpc;

// Releases the map and waits for its release completion, after which the map's
// callbacks have released their user data.
mln_status mln_test_map_release(mln_map map);
// On success the caller owns the mailbox for the teardown reply.
mln_status mln_test_map_start_release(mln_map map, mln_test_rpc* teardown);
mln_status mln_test_rpc_finish(mln_test_rpc* rpc);
mln_status mln_test_gpu_device_capabilities(
  mln_gpu_device device, mln_msg_gpu_device_capabilities* out,
  mln_diagnostic* diagnostic
);
mln_status mln_test_render_capabilities(
  mln_map map, mln_msg_render_capabilities* out, mln_diagnostic* diagnostic
);
mln_status mln_test_demand_frame(
  mln_map map, mln_msg_frame_demand demand, mln_diagnostic* diagnostic
);
mln_status mln_test_service_driver(mln_map map, mln_diagnostic* diagnostic);
// Reads the scalar fields only. Use mln_test_render_failure for the message.
mln_status mln_test_render_snapshot(
  mln_map map, mln_msg_render_snapshot* snapshot, mln_diagnostic* diagnostic
);
mln_status mln_test_map_get_event_mask(mln_map map, uint64_t* out_mask);
// Projection names and notch sequences borrow this test thread's client
// until its next snapshot or teardown.
mln_status mln_test_snapshot(
  mln_map map, mln_view_map_snapshot* out, mln_diagnostic* diagnostic
);
mln_status mln_test_submit_settings(
  mln_map map, mln_msg_map_settings settings, mln_diagnostic* diagnostic
);
static inline mln_msg_option_string mln_test_optional_string(
  mln_buffer_view value
) {
  const mln_msg_option_string result = {value.size != 0, value};
  return result;
}

mln_registry_builder mln_test_create_registry_builder(bool builtins);
mln_registry mln_test_build_registry(mln_registry_builder builder);
mln_test_rpc mln_test_rpc_open(void);
bool mln_test_rpc_received(void* context);
void mln_test_rpc_wait(mln_test_rpc* rpc);
void mln_test_rpc_close(mln_test_rpc* rpc);
void mln_test_rpc_expect(
  mln_test_rpc* rpc, mln_status status, const char* fragment
);
mln_status mln_test_rpc_text(
  mln_test_rpc* rpc, char* out, size_t capacity, bool* found
);

#define MLN_TEST_RPC_DISCARD(expression) \
  do {                                   \
    mln_rpc_client client = {0};         \
    MLN_TEST_OK(expression);             \
    mln_rpc_close(&client);              \
  } while (false)

#define MLN_TEST_RPC_EXPECT(status, fragment, expression) \
  do {                                                    \
    mln_test_rpc rpc = mln_test_rpc_open();               \
    MLN_TEST_OK(expression);                              \
    mln_test_rpc_wait(&rpc);                              \
    mln_test_rpc_expect(&rpc, status, fragment);          \
    mln_test_rpc_close(&rpc);                             \
  } while (false)
#define MLN_TEST_RPC_OK(expression) \
  MLN_TEST_RPC_EXPECT(MLN_STATUS_OK, "", expression)

void mln_test_begin_group(mln_map map);
uint64_t mln_test_end_group(mln_map map);
mln_status mln_test_resize(
  mln_map map, mln_msg_logical_extent extent, mln_test_rpc* rpc
);
mln_status mln_test_map_request_repaint(mln_map map);
mln_status mln_test_map_set_event_mask(mln_map map, uint64_t mask);
mln_status mln_test_map_set_style_json(mln_map map, mln_buffer_view json);
mln_status mln_test_map_set_style_url(mln_map map, const char* url);
void mln_test_destroy_runtime(mln_runtime runtime);
void mln_test_destroy_map(mln_map map);

// Applies an inline style and waits for the map to finish loading it, so a test
// that needs a loaded style does not depend on the network. Fails the test when
// the style never loads.
void mln_test_load_style_and_wait(mln_map map, mln_buffer_view json);

// Destroys everything this thread still has tracked, render session first, then
// map, then runtime, and reports whether it reclaimed anything. Reports through
// its return value rather than assertions, which would longjmp out of teardown.
bool mln_test_reclaim_thread_resources(void);

// Resolves relative_path under the fixture directory into out_path. Returns
// false when out_path is too small.
bool mln_test_fixture_path(
  const char* relative_path, char* out_path, size_t out_path_capacity
);

// Writes a path for `name` in the temporary directory: TMPDIR, the Windows
// temporary directory, or /tmp elsewhere when TMPDIR is unset. The path
// carries the process ID, so the files a case writes do not collide with
// another suite's run of the same case. Removes any file already at the path.
// Fails the case when the path does not fit.
void mln_test_temp_path(const char* name, char* out_path, size_t capacity);

// Reads relative_path under the fixture directory. On success, returns bytes
// that the caller frees and writes their length to out_size. Returns null when
// the file cannot be read.
uint8_t* mln_test_read_fixture(const char* relative_path, size_t* out_size);

// Each host thread releases its cached graphics device before it exits.
typedef struct mln_test_thread mln_test_thread;

mln_test_thread* mln_test_thread_start(void (*entry)(void*), void* argument);
void mln_test_thread_join(mln_test_thread* thread);

// Installs a queue before event producers start; the test teardown owns it.
void mln_test_configure_events(mln_runtime runtime, mln_wake wake);
uint64_t mln_test_event_mailbox(mln_runtime runtime);

// Receives one queued runtime event in mln_test_dispatch_events(). The event
// and what it points to are borrowed for the call.
typedef void (*mln_test_event_visit)(
  const mln_view_runtime_event* event, void* context
);

// Visit replies and notices in publication order. All views expire on return.
typedef void (*mln_test_reply_visit)(
  const mln_msg_envelope* reply, void* context
);
mln_status mln_test_dispatch_with_replies(
  mln_runtime runtime, mln_test_event_visit visit, mln_test_reply_visit reply,
  void* context
);
mln_status mln_test_dispatch_events(
  mln_runtime runtime, mln_test_event_visit visit, void* context
);
// Dispatches every queued event, and returns how many it discarded.
size_t mln_test_drain_all(mln_runtime runtime);

// The same, counting the events whose type matches.
size_t mln_test_drain_counting(mln_runtime runtime, uint32_t type);

// Returns true to end an event wait. Message bytes belong to the event.
typedef bool (*mln_test_event_match)(
  const mln_view_runtime_event* event, void* context
);

// Dispatches until `match` accepts an event, blocking on the event handler's
// delivery queue wake between dispatches, and discards the rest. Returns false
// at the deadline or when a dispatch fails.
bool mln_test_await_event_matching(
  mln_runtime runtime, mln_test_event_match match, void* context,
  mln_test_deadline deadline
);

// Dispatches until no event is queued, and returns how many events `match`
// accepted. Here `match` counts an event instead of ending a wait.
size_t mln_test_drain_counting_matching(
  mln_runtime runtime, mln_test_event_match match, void* context
);

// Blocks until an event of `type` from `source` arrives, within the default
// deadline, copies it and its message out of the call, and discards the rest
// of the queue. Pass MLN_HANDLE_NULL as `source` to match any source. The
// message is written null-terminated and truncated to message_capacity.
bool mln_test_await_event(
  mln_runtime runtime, uint32_t type, mln_map source,
  mln_view_runtime_event* out_event, char* out_message, size_t message_capacity
);

// Waits until `flag` is set, draining runtime events meanwhile. Returns whether
// the flag was set before the default deadline.
bool mln_test_wait_until(mln_runtime runtime, const atomic_bool* flag);
bool mln_test_wait_until_deadline(
  mln_runtime runtime, const atomic_bool* flag, mln_test_deadline deadline
);

#ifdef __cplusplus
}
#endif

#endif
