
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "frames.h"

#include "env.h"
#include "status.h"
#include "unity.h"
#include "wait.h"

// The style turns its transition off. A default transition keeps the map
// publishing an update after every frame for its 300 ms, and nothing paces a
// fixture's frames, so a wait for idle would render thousands of them. A
// browser WebGPU device then spends seconds after the case on their returns.
static const char prepared_style_json[] =
  "{\"version\":8,\"transition\":{\"duration\":0,\"delay\":0},"
  "\"sources\":{},\"layers\":[]}";

void mln_test_render_prepare_map(mln_map map) {
  MLN_TEST_OK(
    mln_test_map_set_style_json(map, MLN_BUFFER_LITERAL(prepared_style_json))
  );
  MLN_TEST_OK(mln_test_map_fence(map));
}

void mln_test_render_demand_forced(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_frame_demand demand = {.size = sizeof(mln_frame_demand)};
  demand.flags = MLN_FRAME_DEMAND_FLAG_FORCE;
  demand.token = token;
  MLN_TEST_OK(mln_render_session_demand_frame(fixture->session, &demand, NULL));
}

typedef struct results_wait {
  const mln_test_render_fixture* fixture;
  mln_test_frame_batch batch;
  bool failed;
} results_wait;

static bool results_ready(void* context) {
  results_wait* wait = context;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->session, &wait->batch, NULL);
  wait->failed = status != MLN_STATUS_OK;
  return wait->failed || wait->batch != MLN_HANDLE_NULL;
}

typedef struct result_list_wait {
  const mln_test_render_fixture* fixture;
  size_t count;
  size_t received;
  mln_render_frame_result* out;
  bool failed;
} result_list_wait;

static bool result_list_ready(void* context) {
  result_list_wait* wait = context;
  mln_test_frame_batch batch = MLN_HANDLE_NULL;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->session, &batch, NULL);
  if (status != MLN_STATUS_OK) {
    wait->failed = true;
    return true;
  }
  if (batch == MLN_HANDLE_NULL) return false;
  const mln_render_frame_result_list view = mln_test_render_batch_view(batch);
  for (size_t index = 0; index < view.count; index += 1) {
    if (wait->received < wait->count) {
      wait->out[wait->received] = *mln_test_render_view_result(&view, index);
    }
    wait->received += 1;
  }
  mln_test_frame_batch_release(batch);
  return wait->received >= wait->count;
}

mln_test_frame_batch mln_test_render_wait_for_results(
  const mln_test_render_fixture* fixture
) {
  results_wait wait = {.fixture = fixture, .batch = MLN_HANDLE_NULL};
  MLN_TEST_OK(mln_test_render_step_until(
    fixture, results_ready, &wait, mln_test_deadline_default(), "frame results"
  ));
  TEST_ASSERT_FALSE(wait.failed);
  return wait.batch;
}

void mln_test_render_wait_for_result_list(
  const mln_test_render_fixture* fixture, size_t count,
  mln_render_frame_result* out
) {
  result_list_wait wait = {.fixture = fixture, .count = count, .out = out};
  MLN_TEST_OK(mln_test_render_step_until(
    fixture, result_list_ready, &wait, mln_test_deadline_default(),
    "frame results"
  ));
  TEST_ASSERT_FALSE(wait.failed);
  TEST_ASSERT_EQUAL_size_t(count, wait.received);
}

typedef struct update_wait {
  const mln_test_render_fixture* fixture;
  uint64_t generation;
  bool failed;
} update_wait;

static bool update_rendered(void* context) {
  update_wait* wait = context;
  mln_test_frame_batch batch = MLN_HANDLE_NULL;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->session, &batch, NULL);
  if (status != MLN_STATUS_OK) {
    wait->failed = true;
    return true;
  }
  if (batch == MLN_HANDLE_NULL) return false;
  const mln_render_frame_result_list view = mln_test_render_batch_view(batch);
  bool rendered = false;
  for (size_t index = 0; index < view.count; index += 1) {
    const mln_render_frame_result* result =
      mln_test_render_view_result(&view, index);
    rendered = rendered || (result->disposition == MLN_RENDER_RESULT_RENDERED &&
                            result->map_update_generation >= wait->generation);
  }
  mln_test_frame_batch_release(batch);
  return rendered;
}

void mln_test_render_wait_for_update(
  const mln_test_render_fixture* fixture, uint64_t generation
) {
  update_wait wait = {.fixture = fixture, .generation = generation};
  MLN_TEST_OK(mln_test_render_step_until(
    fixture, update_rendered, &wait, mln_test_deadline_default(),
    "a frame of the map update"
  ));
  TEST_ASSERT_FALSE(wait.failed);
}

// The batches that a case holds. A case holds few batches at once.
static struct {
  mln_test_frame_batch batch;
  mln_render_frame_result_list list;
} batches[64];
static mln_test_frame_batch next_batch = 1;

void mln_test_frame_batch_release(mln_test_frame_batch batch) {
  if (batch == 0) return;
  for (size_t index = 0; index < sizeof(batches) / sizeof(*batches);
       index += 1) {
    if (batches[index].batch == batch) {
      free((void*)batches[index].list.items);
      batches[index].batch = 0;
      batches[index].list = (mln_render_frame_result_list){0};
      return;
    }
  }
  TEST_FAIL_MESSAGE("the batch did not come from mln_test_drain_frame_results");
}

mln_status mln_test_drain_frame_results(
  mln_render_session session, mln_test_frame_batch* out_batch,
  mln_diagnostic* out_diagnostic
) {
  mln_render_frame_result_list list = {
    .size = sizeof(mln_render_frame_result_list)
  };
  const mln_status status =
    mln_render_session_drain_frame_results(session, &list, out_diagnostic);
  *out_batch = 0;
  if (status != MLN_STATUS_OK || list.count == 0) return status;
  TEST_ASSERT_GREATER_OR_EQUAL_UINT32(
    sizeof(mln_render_frame_result), list.item_size
  );
  const size_t bytes = list.count * list.item_size;
  void* items = malloc(bytes);
  TEST_ASSERT_NOT_NULL(items);
  memcpy(items, list.items, bytes);
  for (size_t index = 0; index < sizeof(batches) / sizeof(*batches);
       index += 1) {
    if (batches[index].batch == 0) {
      batches[index].batch = next_batch++;
      batches[index].list = list;
      batches[index].list.items = items;
      *out_batch = batches[index].batch;
      return status;
    }
  }
  free(items);
  TEST_FAIL_MESSAGE("a case holds too many frame batches");
  return status;
}

mln_render_frame_result_list mln_test_render_batch_view(
  mln_test_frame_batch batch
) {
  for (size_t index = 0; index < sizeof(batches) / sizeof(*batches);
       index += 1) {
    if (batches[index].batch == batch && batch != 0) {
      return batches[index].list;
    }
  }
  TEST_FAIL_MESSAGE("the batch did not come from mln_test_drain_frame_results");
  return (mln_render_frame_result_list){0};
}

const mln_render_frame_result* mln_test_render_view_result(
  const mln_render_frame_result_list* view, size_t index
) {
  TEST_ASSERT_LESS_THAN_size_t(view->count, index);
  return MLN_STRIDED_AT(
    mln_render_frame_result, view->items, view->item_size, index
  );
}

mln_render_frame_result mln_test_render_batch_result(
  mln_test_frame_batch batch, size_t index
) {
  const mln_render_frame_result_list view = mln_test_render_batch_view(batch);
  return *mln_test_render_view_result(&view, index);
}

// Whether a rendered frame shows the map settled: fully loaded, wanting no
// further frame, and drawing the newest update the map has published.
static bool frame_shows_settled_map(
  mln_map map, const mln_render_frame_result* frame
) {
  if (frame->mode != MLN_RENDER_MODE_FULL || frame->needs_repaint) {
    return false;
  }
  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  return !snapshot.transition_in_progress &&
         frame->map_update_generation >=
           snapshot.latest_render_update_generation;
}

void mln_test_render_until_idle(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  MLN_TEST_OK(mln_test_map_fence(map));
  const mln_test_deadline deadline = mln_test_deadline_default();
  // The first demand renders an update the case published. When there is none,
  // a forced frame shows whether the update the session last drew settled the
  // map. After an unsettled frame, the next update brings what the map lacked.
  mln_frame_demand_flags flags = 0;
  for (;;) {
    mln_frame_demand demand = {.size = sizeof(mln_frame_demand)};
    demand.flags = flags;
    MLN_TEST_OK(
      mln_render_session_demand_frame(fixture->session, &demand, NULL)
    );
    const mln_test_frame_batch batch =
      mln_test_render_wait_for_results(fixture);
    const mln_render_frame_result frame =
      mln_test_render_batch_result(batch, 0);
    mln_test_frame_batch_release(batch);
    (void)mln_test_drain_all(runtime);
    if (frame.disposition == MLN_RENDER_RESULT_RENDERED) {
      if (frame_shows_settled_map(map, &frame)) {
        return;
      }
      flags = MLN_FRAME_DEMAND_FLAG_WAIT_FOR_UPDATE;
    } else if (frame.disposition == MLN_RENDER_RESULT_NO_UPDATE) {
      flags = MLN_FRAME_DEMAND_FLAG_FORCE;
    }
    TEST_ASSERT_FALSE_MESSAGE(
      mln_test_deadline_passed(deadline), "the map never settled"
    );
  }
}

mln_acquired_frame mln_test_render_and_acquire(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  const mln_test_frame_batch batch =
    mln_test_render_wait_for_results(fixture);
  const mln_render_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_frame_batch_release(batch);
  TEST_ASSERT_EQUAL_UINT64(token, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_RENDER_RESULT_RENDERED, result.disposition);
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_render_session_acquire_frame(fixture->session, &frame, NULL));
  TEST_ASSERT_NOT_EQUAL(MLN_HANDLE_NULL, frame);
  return frame;
}

mln_acquired_frame_info mln_test_frame_info(mln_acquired_frame frame) {
  mln_acquired_frame_info info = {.size = sizeof(info)};
  MLN_TEST_OK(mln_acquired_frame_get_info(frame, &info, MLN_TEST_DIAGNOSTIC));
  return info;
}

void mln_test_render_release_frame(mln_acquired_frame* frame) {
  const mln_gpu_sync sync = {
    .size = sizeof(mln_gpu_sync), .kind = MLN_GPU_SYNC_KIND_CPU_COMPLETE
  };
  MLN_TEST_OK(mln_acquired_frame_release(*frame, &sync, NULL));
  *frame = MLN_HANDLE_NULL;
}

mln_status mln_test_render_read_back(
  const mln_test_render_fixture* fixture, mln_test_image_info* out_info,
  uint8_t* out_pixels, size_t capacity
) {
  mln_test_completion readback = mln_test_completion_readback();
  MLN_TEST_OK(mln_render_session_read_texture(
    fixture->session, &readback.descriptor, NULL
  ));
  const mln_status status =
    mln_test_render_fixture_finish_operation(fixture, &readback);
  if (status == MLN_STATUS_OK) {
    mln_premultiplied_rgba8_image result = {0};
    TEST_ASSERT_TRUE(
      mln_test_completion_copy_value(&readback, &result, sizeof(result))
    );
    TEST_ASSERT_EQUAL_UINT32(sizeof(result), result.size);
    *out_info = (mln_test_image_info){
      .width = result.width,
      .height = result.height,
      .stride = result.stride,
      .byte_length = result.byte_length,
    };
    if (out_pixels != NULL) {
      const size_t size =
        result.byte_length < capacity ? result.byte_length : capacity;
      memcpy(out_pixels, result.pixels, size);
    }
  }
  mln_test_completion_destroy(&readback);
  return status;
}
