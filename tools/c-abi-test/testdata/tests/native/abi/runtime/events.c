// Event delivery ownership, ordering, and subscription masks.

#include "support/test_support.h"

typedef struct foreign_thread_probe {
  mln_runtime runtime;
  mln_map map;
  mln_status drain_status;
  mln_status map_mask_status;
} foreign_thread_probe;

static void call_event_api_from_a_foreign_thread(void* argument) {
  foreign_thread_probe* probe = argument;
  probe->drain_status = mln_test_dispatch_events(probe->runtime, NULL, NULL);
  probe->map_mask_status =
    mln_test_map_set_event_mask(probe->map, MLN_EVENT_MASK_ALL);
}

// Map creation rejects a mask the setter rejects, so one value is not accepted
// at creation and then refused on the way back through a read-modify-write.
static void options_reject_unknown_event_mask_bits(void) {
  const uint64_t unknown = UINT64_C(1) << 40U;

  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map map_options = mln_test_map_options();
  map_options.event_mask.present = true;
  map_options.event_mask.value = MLN_EVENT_MASK_ALL | unknown;
  mln_map bad_map = MLN_HANDLE_NULL;
  MLN_TEST_INVALID(mln_test_map_create_status(runtime, &map_options, &bad_map));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, bad_map);

  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_INVALID(
    mln_test_map_set_event_mask(map, MLN_EVENT_MASK_ALL | unknown)
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// An absent event mask selects every event type, and native leaves the member
// unread. A present mask of zero selects none.
static void options_without_an_event_mask_select_every_event(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map map_options = mln_test_map_options();
  map_options.event_mask.value = UINT64_C(1) << 40U;
  mln_map every = mln_test_create_map_with_options(runtime, &map_options);
  uint64_t mask = 0;
  MLN_TEST_OK(mln_test_map_get_event_mask(every, &mask));
  TEST_ASSERT_EQUAL_UINT64(MLN_EVENT_MASK_ALL, mask);

  map_options.event_mask.present = true;
  map_options.event_mask.value = MLN_EVENT_MASK_NONE;
  mln_map none = mln_test_create_map_with_options(runtime, &map_options);
  MLN_TEST_OK(mln_test_map_get_event_mask(none, &mask));
  TEST_ASSERT_EQUAL_UINT64(MLN_EVENT_MASK_NONE, mask);

  mln_test_destroy_map(none);
  mln_test_destroy_map(every);
  mln_test_destroy_runtime(runtime);
}

static void a_handler_accepted_before_a_map_receives_its_first_events(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_runtime_event event;
  TEST_ASSERT_TRUE(mln_test_await_event(
    runtime, MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE, map, &event, NULL, 0
  ));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void clearing_one_type_leaves_the_others_arriving(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_event_mask(
    map, MLN_EVENT_MASK_ALL & ~(uint64_t)MLN_EVENT_MASK_MAP_STYLE_LOADED
  ));
  mln_test_drain_all(runtime);

  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  TEST_ASSERT_EQUAL_size_t(
    0, mln_test_drain_counting(runtime, MLN_EVENT_KIND_MAP_STYLE_LOADED)
  );

  MLN_TEST_OK(mln_test_map_set_event_mask(map, MLN_EVENT_MASK_ALL));
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  MLN_TEST_OK(mln_test_map_fence(map));
  TEST_ASSERT_GREATER_THAN_size_t(
    0, mln_test_drain_counting(runtime, MLN_EVENT_KIND_MAP_STYLE_LOADED)
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct map_sourced_count {
  mln_map map;
  size_t events;
  size_t wrong_source;
  size_t missing_message;
} map_sourced_count;

static void count_map_sourced(
  const mln_view_runtime_event* event, void* context
) {
  map_sourced_count* count = context;
  count->events += 1;
  if (event->source != count->map) count->wrong_source += 1;
  if (event->message.size != 0 && event->message.data == NULL) {
    count->missing_message += 1;
  }
}

static void queued_events_outlive_the_map_that_produced_them(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_destroy_map(map);

  map_sourced_count count = {.map = map};
  MLN_TEST_OK(mln_test_dispatch_events(runtime, count_map_sourced, &count));
  TEST_ASSERT_GREATER_THAN_size_t(0, count.events);
  TEST_ASSERT_EQUAL_size_t(0, count.wrong_source);
  TEST_ASSERT_EQUAL_size_t(0, count.missing_message);

  mln_test_destroy_runtime(runtime);
}

static void the_event_queue_and_map_mask_accept_any_thread(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_drain_all(runtime);
  foreign_thread_probe probe = {.runtime = runtime, .map = map};
  mln_test_thread* thread =
    mln_test_thread_start(call_event_api_from_a_foreign_thread, &probe);
  mln_test_thread_join(thread);

  // The queue accepts a drain from a foreign thread.
  MLN_TEST_OK(probe.drain_status);
  MLN_TEST_OK(probe.map_mask_status);

  uint64_t map_mask = 0;
  MLN_TEST_OK(mln_test_map_get_event_mask(map, &map_mask));
  TEST_ASSERT_EQUAL_UINT64(MLN_EVENT_MASK_ALL, map_mask);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct event_completion_order {
  mln_runtime runtime;
  mln_map map;
  uint64_t event_generation;
  uint64_t completion_generation;
  mln_status completion_status;
  size_t events_after_completion;
  size_t foreign_events;
  size_t stale_snapshots;
  bool style_loaded_first;
  bool style_loaded;
  bool completed;
} event_completion_order;

// Records rather than asserts: a failing assertion must not unwind through
// the dispatch that calls this.
static void order_event(const mln_view_runtime_event* event, void* context) {
  event_completion_order* order = context;
  if (order->completed) order->events_after_completion += 1;
  if (event->source != order->map) order->foreign_events += 1;
  if (event->payload.kind != MLN_EVENT_KIND_MAP_STYLE_LOADED) return;
  order->style_loaded = true;
  order->event_generation = event->generation;
  mln_view_map_snapshot snapshot = {0};
  if (
    mln_test_snapshot(order->map, &snapshot, NULL) != MLN_STATUS_OK ||
    snapshot.generation < event->generation
  ) {
    order->stale_snapshots += 1;
  }
}

static void order_completion(const mln_msg_envelope* result, void* user_data) {
  event_completion_order* order = user_data;
  order->style_loaded_first = order->style_loaded;
  order->completion_status = result->status;
  order->completion_generation = result->generation;
  order->completed = true;
}

static bool dispatch_until_completion(void* context) {
  event_completion_order* order = context;
  const mln_status status = mln_test_dispatch_with_replies(
    order->runtime, order_event, order_completion, order
  );
  MLN_TEST_OK(status);
  return order->completed;
}

static void events_and_their_completion_share_fifo_order(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_drain_all(runtime);
  event_completion_order order = {.runtime = runtime, .map = map};
  mln_rpc_client client = {0};
  MLN_TEST_OK(mln_rpc_set_style_json(
    &client, map, mln_test_background_style_json,
    mln_test_event_mailbox(runtime), 1, NULL
  ));
  mln_rpc_close(&client);
  TEST_ASSERT_TRUE(mln_test_await(
    dispatch_until_completion, &order, mln_test_deadline_default(),
    "events followed by their completion"
  ));
  TEST_ASSERT_TRUE(order.style_loaded_first);
  MLN_TEST_OK(order.completion_status);
  TEST_ASSERT_EQUAL_size_t(0, order.events_after_completion);
  TEST_ASSERT_EQUAL_size_t(0, order.foreign_events);
  TEST_ASSERT_EQUAL_size_t(0, order.stale_snapshots);
  TEST_ASSERT_EQUAL_UINT64(order.event_generation, order.completion_generation);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void switching_mailboxes_preserves_pending_events_and_stops_future_ones(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_event_mask(map, MLN_EVENT_MASK_MAP_STYLE_LOADED)
  );
  mln_test_drain_all(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_rpc next = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_runtime_events(
    &next.client, runtime, true, next.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&next);
  MLN_TEST_OK(next.reply.status);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  TEST_ASSERT_EQUAL_size_t(
    1, mln_test_drain_counting(runtime, MLN_EVENT_KIND_MAP_STYLE_LOADED)
  );
  mln_test_rpc stop = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_runtime_events(
    &stop.client, runtime, false, stop.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&stop);
  MLN_TEST_OK(stop.reply.status);
  mln_test_rpc_close(&stop);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  mln_reply batch = {0};
  MLN_TEST_OK(mln_mailbox_drain(next.mailbox, &batch, NULL));
  mln_wire_reader reader = {batch.message.data, batch.message.length};
  uint64_t count;
  TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  TEST_ASSERT_EQUAL_UINT64(1, count);
  mln_msg_envelope envelope;
  TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &envelope));
  TEST_ASSERT_EQUAL_UINT64(0, envelope.correlation);
  mln_wire_reader body = {envelope.message.data, envelope.message.size};
  mln_view_notice notice;
  TEST_ASSERT_TRUE(mln_wire_read_notice(&body, &notice));
  TEST_ASSERT_EQUAL_UINT64(runtime, notice.data.runtime_events_value.runtime);
  mln_wire_sequence events = notice.data.runtime_events_value.events;
  TEST_ASSERT_EQUAL_size_t(1, events.count);
  mln_view_runtime_event event;
  TEST_ASSERT_TRUE(mln_wire_read_runtime_event(&events.items, &event));
  TEST_ASSERT_EQUAL_UINT64(map, event.source);
  TEST_ASSERT_EQUAL_UINT32(MLN_EVENT_KIND_MAP_STYLE_LOADED, event.payload.kind);
  mln_reply_free(&batch);
  mln_test_rpc_close(&next);
}

MLN_TEST_GROUP {
  RUN_TEST(a_handler_accepted_before_a_map_receives_its_first_events);
  RUN_TEST(switching_mailboxes_preserves_pending_events_and_stops_future_ones);
  RUN_TEST(events_and_their_completion_share_fifo_order);
  RUN_TEST(the_event_queue_and_map_mask_accept_any_thread);
  RUN_TEST(options_reject_unknown_event_mask_bits);
  RUN_TEST(options_without_an_event_mask_select_every_event);
  RUN_TEST(clearing_one_type_leaves_the_others_arriving);
  RUN_TEST(queued_events_outlive_the_map_that_produced_them);
}
