#include "camera.h"

#include "test_support.h"

mln_msg_camera_state mln_test_camera_state(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_camera(&rpc.client, map, rpc.mailbox, 1, NULL));
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_msg_camera_state result = {0};
  TEST_ASSERT_TRUE(mln_wire_read_camera_state(&reader, &result));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  mln_test_rpc_close(&rpc);
  return result;
}

mln_msg_camera_options mln_test_camera_for(
  mln_map map, mln_msg_camera_fit fit
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_camera_for_area(&rpc.client, map, fit, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_msg_camera_options result = {0};
  TEST_ASSERT_TRUE(mln_wire_read_camera_options(&reader, &result));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  mln_test_rpc_close(&rpc);
  return result;
}
