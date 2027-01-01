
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
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_FORCE;
  demand.token = token;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
}

typedef struct results_wait {
  const mln_test_render_fixture* fixture;
  mln_test_frame_batch* batch;
  bool failed;
} results_wait;

static bool results_ready(void* context) {
  results_wait* wait = context;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->map, &wait->batch, NULL);
  wait->failed = status != MLN_STATUS_OK;
  return wait->failed || wait->batch != NULL;
}

typedef struct result_list_wait {
  const mln_test_render_fixture* fixture;
  size_t count;
  size_t received;
  mln_msg_frame_result* out;
  bool failed;
} result_list_wait;

static bool result_list_ready(void* context) {
  result_list_wait* wait = context;
  mln_test_frame_batch* batch = NULL;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->map, &batch, NULL);
  if (status != MLN_STATUS_OK) {
    wait->failed = true;
    return true;
  }
  if (batch == NULL) return false;
  for (size_t index = 0; index < batch->count; index += 1) {
    if (wait->received < wait->count) {
      wait->out[wait->received] = batch->results[index];
    }
    wait->received += 1;
  }
  mln_test_free_frames(batch);
  return wait->received >= wait->count;
}

mln_test_frame_batch* mln_test_render_wait_for_results(
  const mln_test_render_fixture* fixture
) {
  results_wait wait = {.fixture = fixture, .batch = NULL};
  MLN_TEST_OK(mln_test_render_step_until(
    fixture, results_ready, &wait, mln_test_deadline_default(), "frame results"
  ));
  TEST_ASSERT_FALSE(wait.failed);
  return wait.batch;
}

void mln_test_render_wait_for_result_list(
  const mln_test_render_fixture* fixture, size_t count,
  mln_msg_frame_result* out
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
  mln_test_frame_batch* batch = NULL;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->map, &batch, NULL);
  if (status != MLN_STATUS_OK) {
    wait->failed = true;
    return true;
  }
  if (batch == NULL) return false;
  bool rendered = false;
  for (size_t index = 0; index < batch->count; index += 1) {
    const mln_msg_frame_result* result = &batch->results[index];
    rendered =
      rendered || (result->disposition == MLN_FRAME_DISPOSITION_RENDERED &&
                   result->map_update_generation >= wait->generation);
  }
  mln_test_free_frames(batch);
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

void mln_test_free_frames(mln_test_frame_batch* batch) {
  if (batch == NULL) return;
  mln_rpc_close(&batch->client);
  free(batch->results);
  free(batch);
}

mln_status mln_test_drain_frame_results(
  mln_map map, mln_test_frame_batch** out_batch, mln_diagnostic* diagnostic
) {
  *out_batch = NULL;
  mln_rpc_client client = {0};
  mln_wire_sequence frames;
  const mln_status status =
    mln_rpc_drain_frame_results(&client, map, &frames, diagnostic);
  if (status != MLN_STATUS_OK || frames.count == 0) {
    mln_rpc_close(&client);
    return status;
  }
  mln_test_frame_batch* batch = calloc(1, sizeof(*batch));
  if (!batch) {
    mln_rpc_close(&client);
    return MLN_STATUS_NATIVE_ERROR;
  }
  batch->client = client;
  batch->count = frames.count;
  batch->results = calloc(frames.count, sizeof(*batch->results));
  if (!batch->results) {
    mln_test_free_frames(batch);
    return MLN_STATUS_NATIVE_ERROR;
  }
  for (size_t i = 0; i < frames.count; ++i) {
    if (!mln_wire_read_frame_result(&frames.items, &batch->results[i])) {
      mln_test_free_frames(batch);
      return MLN_STATUS_NATIVE_ERROR;
    }
  }
  *out_batch = batch;
  return MLN_STATUS_OK;
}

mln_msg_frame_result mln_test_render_batch_result(
  const mln_test_frame_batch* batch, size_t index
) {
  TEST_ASSERT_NOT_NULL(batch);
  TEST_ASSERT_LESS_THAN_size_t(batch->count, index);
  return batch->results[index];
}

// Whether a rendered frame shows the map settled: fully loaded, wanting no
// further frame, and drawing the newest update the map has published.
static bool frame_shows_settled_map(
  mln_map map, const mln_msg_frame_result* frame
) {
  if (frame->mode != MLN_FRAME_MODE_FULL || frame->needs_repaint) {
    return false;
  }
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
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
  mln_msg_demand_mode mode = MLN_DEMAND_MODE_IF_CHANGED;
  for (;;) {
    mln_msg_frame_demand demand = {0};
    demand.mode = mode;
    MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
    mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
    const mln_msg_frame_result frame = mln_test_render_batch_result(batch, 0);
    mln_test_free_frames(batch);
    (void)mln_test_drain_all(runtime);
    if (frame.disposition == MLN_FRAME_DISPOSITION_RENDERED) {
      if (frame_shows_settled_map(map, &frame)) {
        return;
      }
      mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
    } else if (frame.disposition == MLN_FRAME_DISPOSITION_NO_UPDATE) {
      mode = MLN_DEMAND_MODE_FORCE;
    }
    TEST_ASSERT_FALSE_MESSAGE(
      mln_test_deadline_passed(deadline), "the map never settled"
    );
  }
}

mln_status mln_test_producer_sync(
  mln_acquired_frame frame, mln_gpu_sync* sync, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  mln_msg_gpu_sync value;
  const mln_status status =
    mln_rpc_producer_sync(&client, frame, &value, diagnostic);
  if (status == MLN_STATUS_OK) {
    *sync = (mln_gpu_sync){
      .size = sizeof(*sync),
      .kind = value.kind,
      .handle = value.handle,
      .value = value.value
    };
  }
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_acquire_frame(
  mln_map map, mln_acquired_frame* frame, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  mln_msg_option_frame_lease lease = {0};
  const mln_status status =
    mln_rpc_acquire_frame(&client, map, &lease, diagnostic);
  *frame = lease.present ? lease.value.handle : MLN_HANDLE_NULL;
  mln_rpc_close(&client);
  return status;
}

mln_acquired_frame mln_test_render_and_acquire(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(token, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  mln_rpc_client client = {0};
  mln_msg_option_frame_lease lease;
  MLN_TEST_OK(mln_rpc_acquire_frame(&client, fixture->map, &lease, NULL));
  mln_rpc_close(&client);
  TEST_ASSERT_TRUE(lease.present);
  TEST_ASSERT_NOT_EQUAL(MLN_HANDLE_NULL, lease.value.handle);
  TEST_ASSERT_EQUAL_UINT64(
    result.frame_generation, lease.value.frame_generation
  );
  mln_gpu_sync sync;
  MLN_TEST_OK(mln_test_producer_sync(lease.value.handle, &sync, NULL));
  TEST_ASSERT_EQUAL_UINT32(sync.kind, lease.value.producer_sync.kind);
  TEST_ASSERT_EQUAL_UINT64(sync.handle, lease.value.producer_sync.handle);
  TEST_ASSERT_EQUAL_UINT64(sync.value, lease.value.producer_sync.value);
  return lease.value.handle;
}

mln_msg_frame_info mln_test_frame_info(mln_acquired_frame frame) {
  mln_rpc_client client = {0};
  mln_msg_frame_info info;
  MLN_TEST_OK(
    mln_rpc_acquired_frame_info(&client, frame, &info, MLN_TEST_DIAGNOSTIC)
  );
  mln_rpc_close(&client);
  return info;
}

mln_acquired_frame_texture_data mln_test_frame_texture(
  mln_acquired_frame frame, mln_acquired_frame_texture_kind kind
) {
  mln_acquired_frame_texture texture = {.size = sizeof(texture)};
  MLN_TEST_OK(
    mln_acquired_frame_get_texture(frame, kind, &texture, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_EQUAL_UINT32(kind, texture.kind);
  return texture.data;
}

mln_status mln_test_frame_texture_status(
  mln_acquired_frame frame, mln_acquired_frame_texture_kind kind
) {
  mln_acquired_frame_texture texture = {.size = sizeof(texture)};
  return mln_acquired_frame_get_texture(
    frame, kind, &texture, MLN_TEST_DIAGNOSTIC
  );
}

void mln_test_render_fence(const mln_test_render_fixture* fixture) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_rendered_query query = {
    .geometry.kind = MLN_QUERY_GEOMETRY_POINT
  };
  MLN_TEST_OK(mln_rpc_query_rendered_features(
    &rpc.client, fixture->map, query, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(fixture, &rpc));
  mln_test_rpc_close(&rpc);
}

void mln_test_expect_physical_size(
  const mln_msg_frame_info* info, uint32_t logical_width,
  uint32_t logical_height
) {
  TEST_ASSERT_DOUBLE_WITHIN(
    0.5, (double)logical_width * info->scale_factor, (double)info->width
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    0.5, (double)logical_height * info->scale_factor, (double)info->height
  );
}

void mln_test_render_release_frame(mln_acquired_frame* frame) {
  mln_rpc_client client = {0};
  MLN_TEST_OK(mln_rpc_release_frame(
    &client, *frame, MLN_CONSUMER_COMPLETION_CPU_COMPLETE, NULL
  ));
  mln_rpc_close(&client);
  *frame = MLN_HANDLE_NULL;
}

static mln_status read_pixels(
  const mln_test_render_fixture* fixture, mln_test_rpc* rpc,
  mln_msg_pixel_layout* layout
) {
  mln_status status =
    mln_rpc_read_texture(&rpc->client, fixture->map, rpc->mailbox, 1, NULL);
  if (status != MLN_STATUS_OK) return status;
  status = mln_test_render_rpc_wait(fixture, rpc);
  if (status == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc->reply.message.data, rpc->reply.message.size};
    TEST_ASSERT_TRUE(mln_wire_read_pixel_layout(&reader, layout));
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    TEST_ASSERT_EQUAL_size_t((size_t)layout->width * 4, layout->stride);
    TEST_ASSERT_EQUAL_size_t(
      (size_t)layout->height * layout->stride, rpc->payload.size
    );
  }
  return status;
}

mln_msg_pixel_layout mln_test_read_texture(
  const mln_test_render_fixture* fixture, mln_test_rpc* rpc
) {
  mln_msg_pixel_layout layout;
  MLN_TEST_OK(read_pixels(fixture, rpc, &layout));
  return layout;
}

mln_status mln_test_render_read_back(
  const mln_test_render_fixture* fixture, mln_msg_pixel_layout* out_info,
  uint8_t* out_pixels, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_status status = read_pixels(fixture, &rpc, out_info);
  if (status == MLN_STATUS_OK && out_pixels != NULL && capacity != 0) {
    const size_t size =
      rpc.payload.size < capacity ? rpc.payload.size : capacity;
    memcpy(out_pixels, rpc.payload.data, size);
  }
  mln_test_rpc_close(&rpc);
  return status;
}
