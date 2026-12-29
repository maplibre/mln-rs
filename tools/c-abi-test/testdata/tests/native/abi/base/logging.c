// Logging is process-wide. Clear the destination after a failed assertion too.
#include "support/logging.h"

// Runs body, then restores the defaults whether it passed or failed. A failed
// assertion in body lands here, and Unity still reports it.
static void restoring_log_state(void (*body)(void)) {
  if (TEST_PROTECT()) {
    body();
  }
  mln_test_clear_logs();
}

#define LOG_STATE_CASE(name)                                   \
  static void name##_body(void);                               \
  static void name(void) { restoring_log_state(name##_body); } \
  static void name##_body(void)

static void fail_command(mln_map map) {
  MLN_TEST_RPC_DISCARD(mln_rpc_remove_style_layer(
    &client, map, MLN_BUFFER_LITERAL("missing"), 0, 0, NULL
  ));
  MLN_TEST_OK(mln_test_map_fence(map));
}

typedef struct {
  int warnings;
  int releases;
  int warnings_at_release;
} warning_log;

static void read_warning(
  void* context, const mln_view_notice* notice, mln_buffer_view bulk
) {
  warning_log* log = context;
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  if (notice->kind == MLN_NOTICE_LOGS_RELEASED) {
    TEST_ASSERT_EQUAL_UINT64(77, notice->data.logs_released_value);
    log->warnings_at_release = log->warnings;
    ++log->releases;
    return;
  }
  TEST_ASSERT_EQUAL_UINT32(MLN_NOTICE_LOG, notice->kind);
  const mln_msg_log_record* record = &notice->data.log_value;
  TEST_ASSERT_EQUAL_UINT64(77, record->subscription);
  if (!mln_test_log_contains(record, "discarded command failed")) return;
  ++log->warnings;
  TEST_ASSERT_EQUAL_UINT32(MLN_LOG_SEVERITY_WARNING, record->severity);
  TEST_ASSERT_EQUAL_UINT32(MLN_LOG_EVENT_GENERAL, record->event);
  char status[32];
  snprintf(status, sizeof(status), "status=%d", MLN_STATUS_INVALID_STATE);
  TEST_ASSERT_TRUE(mln_test_log_contains(record, status));
  TEST_ASSERT_TRUE(mln_test_log_contains(record, "style is not loaded"));
}

LOG_STATE_CASE(queued_records_survive_replacement_and_precede_release) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  static mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  const mln_msg_option_log_options options = {
    .present = true, .value = {.subscription = 77, .asynchronous.present = true}
  };
  mln_rpc_client client = {0};
  MLN_TEST_OK(mln_rpc_set_logging(&client, options, host.mailbox, 1, NULL));
  mln_test_host_wait(&host);
  // A rejected replacement leaves the active subscription in place.
  MLN_TEST_INVALID(mln_rpc_set_logging(&client, options, 0, 0, NULL));
  mln_rpc_close(&client);
  fail_command(map);
  fail_command(map);
  mln_test_clear_logs();
  fail_command(map);
  warning_log log = {0};
  mln_test_host_drain(&host, read_warning, &log);
  TEST_ASSERT_EQUAL_INT(2, log.warnings);
  TEST_ASSERT_EQUAL_INT(2, log.warnings_at_release);
  TEST_ASSERT_EQUAL_INT(1, log.releases);
  mln_test_host_close(&host);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A marker whose address differs on every thread, which tells the thread that
// ran a callback apart from the others without a platform thread API.
static MLN_TEST_THREAD_LOCAL char thread_marker;

typedef struct warning_probe {
  atomic_int count;
  uint32_t severity;
  const void* thread;
  const void* command_thread;
  atomic_bool command_thread_recorded;
  atomic_int count_at_completion;
  atomic_bool completed;
} warning_probe;

// A query wake identifies the map worker.
static void record_command_thread(void* user_data) {
  warning_probe* probe = user_data;
  probe->command_thread = &thread_marker;
  mln_test_flag_set(&probe->command_thread_recorded);
}

static void record_warning(void* context, const mln_msg_log_record* record) {
  warning_probe* probe = context;
  if (!mln_test_log_contains(record, "discarded command failed")) return;
  // The wake may drain a crash record but cannot reenter the renderer.
  mln_rpc_client client = {0};
  MLN_TEST_INVALID_STATE(
    mln_rpc_set_logging(&client, (mln_msg_option_log_options){0}, 0, 0, NULL)
  );
  mln_rpc_close(&client);
  if (atomic_fetch_add(&probe->count, 1) == 0) {
    probe->severity = record->severity;
    probe->thread = &thread_marker;
  }
  mln_test_pulse();
}

static void record_fence_completion(void* user_data) {
  warning_probe* probe = user_data;
  atomic_store(&probe->count_at_completion, atomic_load(&probe->count));
  mln_test_flag_set(&probe->completed);
}

static void query_with_wake(
  mln_map map, mln_wake_callback callback, warning_probe* probe,
  const atomic_bool* ready
) {
  const mln_wake wake = {.callback = callback, .user_data = probe};
  mln_test_rpc rpc = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &rpc.mailbox, NULL));
  MLN_TEST_OK(mln_rpc_camera(&rpc.client, map, rpc.mailbox, 1, NULL));
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(ready));
  MLN_TEST_OK(mln_test_rpc_finish(&rpc));
}

// Sends a command that fails without a completion, which logs one warning,
// then a query whose completion records how many warnings came before it.
static void fail_a_discarded_command(mln_map map, warning_probe* probe) {
  MLN_TEST_RPC_DISCARD(mln_rpc_remove_style_layer(
    &client, map, MLN_BUFFER_LITERAL("missing"), 0, 0, NULL
  ));
  query_with_wake(map, record_fence_completion, probe, &probe->completed);
}

// The probe must outlive a failed case: a failed wait leaves the
// callback registered until restoring_log_state() clears it, and a late
// record or completion still writes to the probe.
static void log_one_warning(warning_probe* probe, bool asynchronous) {
  memset(probe, 0, sizeof(*probe));
  atomic_init(&probe->count, 0);
  atomic_init(&probe->command_thread_recorded, false);
  atomic_init(&probe->count_at_completion, -1);
  atomic_init(&probe->completed, false);
  static mln_test_logs logs;
  mln_test_start_logs(
    &logs, record_warning, probe,
    (mln_msg_log_severities){.warning = asynchronous}
  );
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  query_with_wake(
    map, record_command_thread, probe, &probe->command_thread_recorded
  );
  fail_a_discarded_command(map, probe);
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&probe->count, 1));
  mln_test_end_logs(&logs);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  TEST_ASSERT_EQUAL_INT(1, atomic_load(&probe->count));
  TEST_ASSERT_EQUAL_UINT32(MLN_LOG_SEVERITY_WARNING, probe->severity);
}

LOG_STATE_CASE(a_synchronous_record_arrives_on_the_logging_thread) {
  static warning_probe probe;
  log_one_warning(&probe, false);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&probe.count_at_completion));
  TEST_ASSERT_EQUAL_PTR(probe.command_thread, probe.thread);
}

// MapLibre delivers asynchronous records on its own log thread.
LOG_STATE_CASE(an_asynchronous_record_arrives_on_the_log_thread) {
  static warning_probe probe;
  log_one_warning(&probe, true);
  TEST_ASSERT_NOT_EQUAL(probe.command_thread, probe.thread);
  TEST_ASSERT_NOT_EQUAL(&thread_marker, probe.thread);
}

MLN_TEST_GROUP {
  RUN_TEST(queued_records_survive_replacement_and_precede_release);
  RUN_TEST(a_synchronous_record_arrives_on_the_logging_thread);
  RUN_TEST(an_asynchronous_record_arrives_on_the_log_thread);
}
