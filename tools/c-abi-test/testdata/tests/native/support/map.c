
#include <stdbool.h>
#include <stddef.h>

#include "map.h"

#include "env.h"
#include "frames.h"
#include "wait.h"

typedef struct still_image_wait {
  const mln_test_render_fixture* fixture;
  mln_test_rpc* still;
  bool frame_arrived;
  mln_status failure;
} still_image_wait;

// Releases every frame rendered meanwhile so the texture ring never fills.
static void collect_frames(still_image_wait* wait) {
  mln_test_frame_batch* batch = NULL;
  const mln_status drained = mln_test_drain_frame_results(
    wait->fixture->map, &batch, MLN_TEST_DIAGNOSTIC
  );
  if (drained != MLN_STATUS_OK) {
    wait->failure = drained;
    return;
  }
  if (batch == NULL) return;
  for (size_t index = 0; index < batch->count; ++index) {
    if (batch->results[index].token == MLN_FRAME_DEMAND_TOKEN_STILL_IMAGE) {
      wait->frame_arrived = true;
    }
  }
  mln_test_free_frames(batch);
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  while (
    mln_test_acquire_frame(wait->fixture->map, &frame, MLN_TEST_DIAGNOSTIC) ==
      MLN_STATUS_OK &&
    frame != MLN_HANDLE_NULL) {
    mln_rpc_client client = {0};
    const mln_status released = mln_rpc_release_frame(
      &client, frame, MLN_CONSUMER_COMPLETION_CPU_COMPLETE, MLN_TEST_DIAGNOSTIC
    );
    mln_rpc_close(&client);
    if (released != MLN_STATUS_OK) {
      wait->failure = released;
      return;
    }
    frame = MLN_HANDLE_NULL;
  }
}

static bool still_image_settled(void* context) {
  still_image_wait* wait = context;
  collect_frames(wait);
  return wait->failure != MLN_STATUS_OK ||
         ((wait->still->reply.correlation ||
           mln_test_rpc_received(wait->still)) &&
          (wait->frame_arrived || wait->still->reply.status != MLN_STATUS_OK));
}

mln_status mln_test_render_pending_still_image(
  const mln_test_render_fixture* fixture, mln_test_rpc* still
) {
  still_image_wait wait = {
    .fixture = fixture,
    .still = still,
    .frame_arrived = false,
    .failure = MLN_STATUS_OK,
  };
  const mln_status status = mln_test_render_step_until(
    fixture, still_image_settled, &wait, mln_test_deadline_default(),
    "a still image"
  );
  if (status != MLN_STATUS_OK) {
    return status;
  }
  return wait.failure != MLN_STATUS_OK ? wait.failure : still->reply.status;
}

mln_status mln_test_render_still_image(
  const mln_test_render_fixture* fixture, mln_map map
) {
  mln_test_rpc still = mln_test_rpc_open();
  const mln_status submitted = mln_rpc_request_still_image(
    &still.client, map, still.mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  if (submitted != MLN_STATUS_OK) {
    mln_test_rpc_close(&still);
    return submitted;
  }
  const mln_status status =
    mln_test_render_pending_still_image(fixture, &still);
  mln_test_rpc_close(&still);
  return status;
}
