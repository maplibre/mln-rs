// An unconsumed reply cannot keep a closed mailbox or its wake alive.
#include "support/resources.h"
#include "support/test_support.h"

static void closing_a_mailbox_while_a_query_is_pending_releases_the_wake(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE(mln_test_park_map_worker(map, &gate));
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  MLN_TEST_RPC_DISCARD(mln_rpc_camera(&client, map, host.mailbox, 1, NULL));
  mln_test_host_close(&host);
  mln_test_gate_release(&gate);
  MLN_TEST_OK(mln_test_map_fence(map));
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&host.wakes));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void one_wake_announces_all_replies_until_drain(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_host host;
  mln_test_host_open(&host, NULL, NULL);
  for (int round = 1; round <= 2; ++round) {
    for (uint64_t id = 1; id <= 8; ++id) {
      MLN_TEST_RPC_DISCARD(
        mln_rpc_camera(&client, map, host.mailbox, id, NULL)
      );
    }
    MLN_TEST_OK(mln_test_map_fence(map));
    TEST_ASSERT_EQUAL_INT(round, atomic_load(&host.wakes));
    mln_reply batch = {0};
    MLN_TEST_OK(mln_mailbox_drain(host.mailbox, &batch, NULL));
    mln_wire_reader reader = {batch.message.data, batch.message.length};
    uint64_t count;
    TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
    TEST_ASSERT_EQUAL_UINT64(8, count);
    for (uint64_t id = 1; id <= 8; ++id) {
      mln_msg_envelope reply;
      TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &reply));
      TEST_ASSERT_EQUAL_UINT64(id, reply.correlation);
      MLN_TEST_OK(reply.status);
    }
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    mln_reply_free(&batch);
  }
  mln_test_host_close(&host);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(closing_a_mailbox_while_a_query_is_pending_releases_the_wake);
  RUN_TEST(one_wake_announces_all_replies_until_drain);
}
