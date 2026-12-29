// A transition wake already running when exit starts returns after the
// library's exit gate closes. Its release is a separate host callback.

#include "probe.h"

#ifndef _WIN32

static probe_latch callback_entered;
static probe_latch exit_started;
static probe_latch callback_thread_ended;
static bool release_ran_after_exit;

static void signal_latch(probe_latch* latch) {
  probe_latch_signal(latch, MLN_STATUS_OK);
}

static pthread_key_t thread_exit_key;

static void record_thread_exit(void* context) {
  (void)context;
  signal_latch(&callback_thread_ended);
}

static void transition_ended(void* context) {
  (void)context;
  pthread_setspecific(thread_exit_key, &callback_thread_ended);
  signal_latch(&callback_entered);
  probe_require(probe_latch_wait(&exit_started), "exit gate");
}

static void release_transition(void* context) {
  (void)context;
  release_ran_after_exit = true;
}

static void after_library_exit_gate(void) {
  signal_latch(&exit_started);
  probe_require(probe_latch_wait(&callback_thread_ended), "worker exit");
  if (release_ran_after_exit) {
    fputs("transition release callback started after the exit gate\n", stderr);
    _Exit(23);
  }
}

int main(void) {
  probe_latch_init(&callback_entered);
  probe_latch_init(&exit_started);
  probe_latch_init(&callback_thread_ended);
  // Registered first, so this runs after the library's exit handler.
  if (atexit(after_library_exit_gate) != 0) return 2;
  if (pthread_key_create(&thread_exit_key, record_thread_exit) != 0) return 2;
  mln_rpc_client rpc = {0};
  mln_runtime runtime = MLN_HANDLE_NULL;
  probe_require(
    mln_rpc_create_runtime(&rpc, (mln_msg_create_runtime){0}, &runtime, NULL),
    "creating a runtime"
  );
  const mln_map map = probe_empty_map(runtime);
  const mln_msg_camera_update camera = {
    .camera.zoom = {true, 3}, .end_token = {true, 1}
  };
  const mln_wake wake = {
    .callback = transition_ended, .release_user_data = release_transition
  };
  uint64_t notices = 0;
  probe_require(
    mln_mailbox_create(&wake, &notices, NULL), "transition mailbox"
  );
  probe_require(
    mln_rpc_update_camera(&rpc, map, camera, notices, 1, NULL), "camera command"
  );
  probe_require(probe_latch_wait(&callback_entered), "transition callback");
  mln_handle_dispose(notices, NULL);
  uint64_t mailbox = 0;
  probe_require(mln_mailbox_create(NULL, &mailbox, NULL), "create mailbox");
  probe_require(
    mln_rpc_release_map(&rpc, map, mailbox, 1, NULL), "release map"
  );
  probe_require(
    mln_rpc_release_runtime(&rpc, runtime, mailbox, 2, NULL), "release runtime"
  );
  mln_rpc_close(&rpc);
  mln_handle_dispose(mailbox, NULL);
  return 0;
}

#else

// Windows closes its exit gate after the host's exit handlers finish.
int main(void) { return 0; }

#endif
