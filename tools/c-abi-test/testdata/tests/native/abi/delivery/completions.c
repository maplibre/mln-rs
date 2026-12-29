// Queued completions.

#include <string.h>

#include "support/delivery.h"
#include "support/test_support.h"

static void copy_text(char* out, size_t capacity, mln_buffer_view text) {
  const size_t size = text.size < capacity - 1 ? text.size : capacity - 1;
  if (size != 0) memcpy(out, text.data, size);
  out[size] = '\0';
}

static void list_results_outlive_the_runtime(void) {
  mln_test_delivery_queue probe = {0};
  const mln_wake wake = {
    .callback = mln_test_delivery_count_wake, .user_data = &probe
  };
  mln_test_rpc rpc = {0};
  MLN_TEST_OK(mln_mailbox_create(&wake, &rpc.mailbox, NULL));
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);

  MLN_TEST_OK(mln_rpc_style_layers(&rpc.client, map, rpc.mailbox, 1, NULL));
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&probe.wakes, 1));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_wire_sequence layers;
  TEST_ASSERT_TRUE(mln_wire_read_vec_style_layer(&reader, &layers));
  TEST_ASSERT_EQUAL_size_t(1, layers.count);
  mln_msg_style_layer layer;
  TEST_ASSERT_TRUE(mln_wire_read_style_layer(&layers.items, &layer));
  char id[32], type[32];
  copy_text(id, sizeof(id), layer.id);
  copy_text(type, sizeof(type), layer.layer_type);
  TEST_ASSERT_EQUAL_STRING("background", id);
  TEST_ASSERT_EQUAL_STRING("background", type);
  mln_test_rpc_close(&rpc);
}

static void runtime_release_leaves_its_reply_readable_after_teardown(void) {
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_test_open_runtime((mln_msg_create_runtime){0}, &runtime, NULL)
  );
  mln_test_rpc release = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_release_runtime(&release.client, runtime, release.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&release);
  MLN_TEST_OK(release.reply.status);
  TEST_ASSERT_EQUAL_UINT32(MLN_OP_RELEASE_RUNTIME, release.reply.opcode);
  TEST_ASSERT_FALSE(mln_test_rpc_received(&release));
  mln_test_rpc_close(&release);
}

MLN_TEST_GROUP {
  RUN_TEST(list_results_outlive_the_runtime);
  RUN_TEST(runtime_release_leaves_its_reply_readable_after_teardown);
}
