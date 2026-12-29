// Delivery queues.

#include "support/delivery.h"
#include "support/test_support.h"

static void dispatch_reports_its_status(void) {
  mln_test_delivery_queue queue;
  mln_test_delivery_queue_create(&queue);
  MLN_TEST_OK(mln_delivery_queue_dispatch(queue.handle, NULL));
  MLN_TEST_INVALID(mln_delivery_queue_dispatch(MLN_HANDLE_NULL, NULL));
  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_INVALID(mln_delivery_queue_dispatch(runtime, NULL));
  mln_test_destroy_runtime(runtime);

  mln_delivery_queue other = MLN_HANDLE_NULL;
  const mln_delivery_queue_options options = {
    .size = sizeof(options),
    .wake = {.callback = mln_test_delivery_count_wake, .queue = queue.handle},
  };
  MLN_TEST_INVALID(mln_delivery_queue_create(&options, &other, NULL));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, other);

  mln_test_delivery_queue_release(&queue);
  MLN_TEST_INVALID_STATE(mln_delivery_queue_dispatch(queue.handle, NULL));
}

static void handles_report_their_status(void) {
  mln_handle_dispose(MLN_HANDLE_NULL, NULL);

  mln_delivery_queue unused = MLN_HANDLE_NULL;
  mln_delivery_queue_options options = {.size = 1};
  MLN_TEST_INVALID(mln_delivery_queue_create(&options, &unused, NULL));
  options.size = sizeof(options);
  options.wake.release_user_data = mln_test_delivery_count_wake_release;
  MLN_TEST_INVALID(mln_delivery_queue_create(&options, &unused, NULL));
  options.wake.release_user_data = NULL;
  MLN_TEST_INVALID(mln_delivery_queue_create(&options, NULL, NULL));

  // A queue with a disabled wake waits for the host's own schedule.
  mln_delivery_queue queue = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_delivery_queue_create(&options, &queue, NULL));
  mln_delivery_queue occupied = queue;
  MLN_TEST_INVALID(mln_delivery_queue_create(&options, &occupied, NULL));
  mln_handle_dispose(queue, NULL);
  mln_handle_dispose(queue, NULL);
}

MLN_TEST_GROUP {
  RUN_TEST(handles_report_their_status);
  RUN_TEST(dispatch_reports_its_status);
}
