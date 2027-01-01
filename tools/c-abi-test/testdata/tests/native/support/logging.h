#ifndef MLN_NATIVE_TESTS_LOGGING_H
#define MLN_NATIVE_TESTS_LOGGING_H

#include "resources.h"
#include "test_support.h"

typedef void (*mln_test_record_log)(void*, const mln_msg_log_record*);

typedef struct mln_test_logs {
  mln_test_host host;
  mln_test_record_log record;
  void* context;
  atomic_bool ended;
} mln_test_logs;

static inline void mln_test_log_notice(
  void* context, const mln_view_notice* notice, mln_buffer_view bulk
) {
  mln_test_logs* logs = context;
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  if (notice->kind == MLN_NOTICE_LOGS_RELEASED) {
    TEST_ASSERT_EQUAL_UINT64(1, notice->data.logs_released_value);
    mln_test_flag_set(&logs->ended);
    return;
  }
  TEST_ASSERT_EQUAL_UINT32(MLN_NOTICE_LOG, notice->kind);
  const mln_msg_log_record* record = &notice->data.log_value;
  TEST_ASSERT_EQUAL_UINT64(1, record->subscription);
  logs->record(logs->context, record);
}

static inline void mln_test_start_logs(
  mln_test_logs* logs, mln_test_record_log record, void* context,
  mln_msg_log_severities asynchronous
) {
  atomic_init(&logs->ended, false);
  logs->record = record;
  logs->context = context;
  mln_test_host_open(&logs->host, mln_test_log_notice, logs);
  mln_rpc_client client = {0};
  const mln_msg_log_options options = {
    .subscription = 1, .asynchronous = {true, asynchronous}
  };
  MLN_TEST_OK(mln_rpc_set_logging(
    &client, (mln_msg_option_log_options){true, options}, logs->host.mailbox, 1,
    NULL
  ));
  mln_rpc_close(&client);
  mln_test_host_wait(&logs->host);
}

static inline void mln_test_clear_logs(void) {
  MLN_TEST_RPC_OK(
    mln_rpc_set_logging(
      &rpc.client, (mln_msg_option_log_options){0}, rpc.mailbox, 1, NULL
    )
  );
}

static inline void mln_test_end_logs(mln_test_logs* logs) {
  mln_test_clear_logs();
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&logs->ended));
  mln_test_host_close(&logs->host);
}

static inline bool mln_test_log_contains(
  const mln_msg_log_record* record, const char* text
) {
  const size_t size = strlen(text);
  const uint8_t* data = record->message.data;
  for (size_t i = 0; i + size <= record->message.size; ++i) {
    if (memcmp(&data[i], text, size) == 0) return true;
  }
  return false;
}
#endif
