// Rendered frames and the texture ring that holds them.

#include <math.h>

#include "support/frames.h"

#include "support/style.h"
#include "support/test_support.h"

#if defined(MLN_FFI_TEST_BACKEND_VULKAN) || defined(MLN_FFI_TEST_BACKEND_METAL)
#include "support/host_graphics.h"
#endif

static void attach(
  mln_runtime* runtime, mln_map* map, mln_test_render_fixture* fixture,
  mln_buffer_view style
) {
  *runtime = mln_test_create_runtime();
  *map = mln_test_create_map(*runtime);
  mln_test_load_style_and_wait(*map, style);
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_borrowed(*map, fixture));
}

static void detach(
  mln_runtime runtime, mln_map map, mln_test_render_fixture* fixture
) {
  mln_test_render_fixture_destroy(fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// detach() for a session that keeps its texture ring until the process exits,
// as detach and abandon do once the host's GPU may still read a slot. A kept
// Vulkan ring is a child of the host's device, so the device stays too.
static void detach_keeping_the_ring(
  mln_runtime runtime, mln_map map, mln_test_render_fixture* fixture
) {
#if defined(MLN_FFI_TEST_BACKEND_VULKAN)
  mln_test_render_fixture_keep_graphics_until_exit(fixture);
#endif
  detach(runtime, map, fixture);
}

static void texture_readback_copies_the_latest_rendered_frame(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(mln_test_render_failure(fixture.map, NULL, 0));
  mln_test_rpc readback = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_read_texture(
    &readback.client, fixture.map, readback.mailbox, 1, NULL
  ));
  MLN_TEST_STATUS(
    MLN_STATUS_INVALID_STATE, mln_test_render_rpc_wait(&fixture, &readback)
  );
  mln_test_rpc_expect(&readback, MLN_STATUS_INVALID_STATE, "no rendered frame");
  TEST_ASSERT_EQUAL_size_t(0, readback.payload.size);
  mln_test_rpc_close(&readback);
  MLN_TEST_OK(mln_test_render_failure(fixture.map, NULL, 0));

  mln_test_load_style_and_wait(map, mln_test_red_background_style_json);
  mln_test_render_demand_forced(&fixture, 260);
  mln_test_free_frames(mln_test_render_wait_for_results(&fixture));
  mln_msg_pixel_layout info = {0};
  uint8_t pixel[4] = {0};
  MLN_TEST_OK(mln_test_render_read_back(&fixture, &info, pixel, 4));
  TEST_ASSERT_EQUAL_UINT32(64, info.width);
  TEST_ASSERT_EQUAL_UINT32(64, info.height);
  const uint8_t red[4] = {255, 0, 0, 255};
  TEST_ASSERT_EQUAL_HEX8_ARRAY(red, pixel, 4);
  detach(runtime, map, &fixture);
}

// A preset without a texture kind, such as WebGPU, answers none of them.
enum frame_backend { METAL, VULKAN, OPENGL, NO_TEXTURE_KIND };

#if defined(MLN_FFI_TEST_BACKEND_METAL)
#define PRESET_FRAME_BACKEND METAL
#elif defined(MLN_FFI_TEST_BACKEND_VULKAN)
#define PRESET_FRAME_BACKEND VULKAN
#elif defined(MLN_FFI_TEST_BACKEND_OPENGL)
#define PRESET_FRAME_BACKEND OPENGL
#else
#define PRESET_FRAME_BACKEND NO_TEXTURE_KIND
#endif

typedef struct accessor_entry {
  const char* name;
  mln_acquired_frame_texture_kind kind;
  bool answers;
} accessor_entry;

static const accessor_entry accessors[] = {
  [METAL] =
    {"metal texture", MLN_ACQUIRED_FRAME_TEXTURE_KIND_METAL,
     PRESET_FRAME_BACKEND == METAL},
  [VULKAN] =
    {"vulkan texture", MLN_ACQUIRED_FRAME_TEXTURE_KIND_VULKAN,
     PRESET_FRAME_BACKEND == VULKAN},
  [OPENGL] = {
    "opengl texture", MLN_ACQUIRED_FRAME_TEXTURE_KIND_OPEN_GL,
    PRESET_FRAME_BACKEND == OPENGL
  },
};
enum { accessor_count = sizeof(accessors) / sizeof(accessors[0]) };

// The preset's texture record describes the frame the session rendered.
static void expect_preset_texture(const mln_acquired_frame_texture* record) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  TEST_ASSERT_EQUAL_UINT32(MLN_ACQUIRED_FRAME_TEXTURE_KIND_METAL, record->kind);
  const mln_metal_texture_frame* frame = &record->data.metal;
  TEST_ASSERT_NOT_NULL(frame->texture);
  TEST_ASSERT_NOT_NULL(frame->device);
  TEST_ASSERT_NOT_EQUAL_UINT64(0, frame->pixel_format);
#elif defined(MLN_FFI_TEST_BACKEND_VULKAN)
  TEST_ASSERT_EQUAL_UINT32(
    MLN_ACQUIRED_FRAME_TEXTURE_KIND_VULKAN, record->kind
  );
  const mln_vulkan_texture_frame* frame = &record->data.vulkan;
  TEST_ASSERT_NOT_EQUAL_UINT64(0, frame->image);
  TEST_ASSERT_NOT_EQUAL_UINT64(0, frame->image_view);
  TEST_ASSERT_NOT_NULL(frame->device);
  TEST_ASSERT_NOT_EQUAL_UINT32(0, frame->format);
#elif defined(MLN_FFI_TEST_BACKEND_OPENGL)
  TEST_ASSERT_EQUAL_UINT32(
    MLN_ACQUIRED_FRAME_TEXTURE_KIND_OPEN_GL, record->kind
  );
  const mln_open_gl_texture_frame* frame = &record->data.open_gl;
  TEST_ASSERT_NOT_EQUAL_UINT32(0, frame->texture);
  // GL_TEXTURE_2D.
  TEST_ASSERT_EQUAL_HEX32(0x0DE1, frame->target);
#else
  (void)record;
  TEST_FAIL_MESSAGE("no texture kind answers this preset");
#endif
}

// The info describes the frame's texture at the session's extent.
static void expect_info(const mln_msg_frame_info* info) {
  TEST_ASSERT_EQUAL_UINT32(64, info->width);
  TEST_ASSERT_EQUAL_UINT32(64, info->height);
  TEST_ASSERT_EQUAL_DOUBLE(1.0, info->scale_factor);
}

static void only_the_sessions_backend_describes_its_frame_texture(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_background_style_json);
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 1);
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(fixture.map, &snapshot, NULL));

  for (size_t index = 0; index < accessor_count; index += 1) {
    const accessor_entry* accessor = &accessors[index];
    mln_acquired_frame_texture record = {.size = sizeof(record)};
    const mln_status status = mln_acquired_frame_get_texture(
      frame, accessor->kind, &record, MLN_TEST_DIAGNOSTIC
    );
    if (!accessor->answers) {
      TEST_ASSERT_EQUAL_INT_MESSAGE(
        MLN_STATUS_UNSUPPORTED, status, accessor->name
      );
      TEST_ASSERT_NOT_NULL_MESSAGE(
        strstr(mln_test_last_error(), "different render backend"),
        mln_test_last_error()
      );
      continue;
    }
    MLN_TEST_OK_MESSAGE(status, accessor->name);
    expect_preset_texture(&record);
  }
  mln_rpc_client client = {0};
  mln_msg_frame_info info;
  MLN_TEST_OK(mln_rpc_acquired_frame_info(&client, frame, &info, NULL));
  expect_info(&info);
  mln_msg_frame_result result;
  MLN_TEST_OK(mln_rpc_acquired_frame_result(&client, frame, &result, NULL));
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  TEST_ASSERT_EQUAL_UINT64(snapshot.generation, result.generation);
  TEST_ASSERT_EQUAL_UINT64(snapshot.frame_generation, result.frame_generation);
  const mln_acquired_frame released = frame;
  mln_test_render_release_frame(&frame);
  MLN_TEST_INVALID_STATE(
    mln_rpc_acquired_frame_result(&client, released, &result, NULL)
  );
  mln_rpc_close(&client);

  // The next frame reports its own result.
  frame = mln_test_render_and_acquire(&fixture, 2);
  mln_msg_frame_result next = {0};
  mln_rpc_client next_client = {0};
  MLN_TEST_OK(mln_rpc_acquired_frame_result(&next_client, frame, &next, NULL));
  mln_rpc_close(&next_client);
  TEST_ASSERT_EQUAL_UINT64(2, next.token);
  TEST_ASSERT_GREATER_THAN_UINT64(
    snapshot.frame_generation, next.frame_generation
  );
  mln_test_render_release_frame(&frame);
  detach(runtime, map, &fixture);
}

// One accessor call with its frame or output broken.
typedef struct accessor_call {
  mln_acquired_frame frame;
  uint32_t record_size;
  bool null_output;
} accessor_call;

static mln_acquired_frame released_frame = MLN_HANDLE_NULL;

static void null_frame(void* call) {
  ((accessor_call*)call)->frame = MLN_HANDLE_NULL;
}
static void a_released_frame(void* call) {
  ((accessor_call*)call)->frame = released_frame;
}
static void null_record(void* call) {
  ((accessor_call*)call)->null_output = true;
}
static void undersized_record(void* call) {
  ((accessor_call*)call)->record_size -= 1;
}

static mln_status call_accessor(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  const accessor_entry* accessor = context;
  const accessor_call* call = descriptor;
  mln_acquired_frame_texture record;
  memset(&record, 0, sizeof(record));
  record.size = call->record_size;
  return mln_acquired_frame_get_texture(
    call->frame, accessor->kind, call->null_output ? NULL : &record, diagnostic
  );
}

// Every accessor checks its own output and then leases the frame through one
// shared check, so each runs both steps, and one runs the shared check's every
// rule.
static void accessors_and_release_reject_a_broken_frame_or_record(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_background_style_json);
  released_frame = mln_test_render_and_acquire(&fixture, 1);
  const mln_acquired_frame stale = released_frame;
  mln_test_render_release_frame(&released_frame);
  released_frame = stale;
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 2);

  static const struct {
    const char* label;
    void (*mutate)(void* call);
    mln_status expected;
    // Whether every accessor runs the row, or only the first.
    bool every_accessor;
  } breakages[] = {
    {"released frame", a_released_frame, MLN_STATUS_INVALID_STATE, true},
    {"undersized output", undersized_record, MLN_STATUS_INVALID_ARGUMENT, true},
    {"null output", null_record, MLN_STATUS_INVALID_ARGUMENT, true},
    {"null frame", null_frame, MLN_STATUS_INVALID_ARGUMENT, false},
  };
  enum { breakage_count = sizeof(breakages) / sizeof(breakages[0]) };
  for (size_t index = 0; index < accessor_count; index += 1) {
    char labels[breakage_count][64];
    mln_test_validation_case cases[breakage_count];
    size_t case_count = 0;
    for (size_t row = 0; row < breakage_count; row += 1) {
      if (index != 0 && !breakages[row].every_accessor) continue;
      (void)snprintf(
        labels[case_count], sizeof(labels[case_count]), "%s: %s",
        accessors[index].name, breakages[row].label
      );
      cases[case_count] = (mln_test_validation_case){
        labels[case_count], breakages[row].mutate, breakages[row].expected, NULL
      };
      case_count += 1;
    }
    const accessor_call defaults = {
      .frame = frame, .record_size = sizeof(mln_acquired_frame_texture)
    };
    mln_test_run_validation_table(
      cases, case_count, &defaults, sizeof(defaults), call_accessor,
      (void*)&accessors[index]
    );
  }

  mln_acquired_frame_texture texture = {.size = sizeof(texture)};
  MLN_TEST_INVALID(mln_acquired_frame_get_texture(
    frame, (mln_acquired_frame_texture_kind)999, &texture, NULL
  ));

  const mln_gpu_sync sync = {
    .size = sizeof(mln_gpu_sync), .kind = MLN_GPU_SYNC_CPU_COMPLETE
  };
  MLN_TEST_INVALID(mln_acquired_frame_release(MLN_HANDLE_NULL, &sync, NULL));
  mln_acquired_frame stale_copy = stale;
  MLN_TEST_INVALID_STATE(mln_acquired_frame_release(stale_copy, &sync, NULL));
  mln_gpu_sync refused = sync;
  refused.size = sizeof(mln_gpu_sync) - 1;
  MLN_TEST_INVALID(mln_acquired_frame_release(frame, &refused, NULL));
  MLN_TEST_INVALID(mln_acquired_frame_release(frame, NULL, NULL));
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, frame);
  refused = sync;
  refused.kind = 999;
  MLN_TEST_STATUS(
    MLN_STATUS_UNSUPPORTED,
    mln_acquired_frame_release(frame, &refused, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "gpu sync kind"));
  mln_msg_render_capabilities capabilities = {0};
  MLN_TEST_OK(mln_test_render_capabilities(fixture.map, &capabilities, NULL));
  TEST_ASSERT_BITS_HIGH(
    MLN_GPU_SYNC_KIND_FLAG_CPU_COMPLETE, capabilities.consumer_sync_kinds
  );
  refused.kind =
    (capabilities.consumer_sync_kinds & MLN_GPU_SYNC_KIND_FLAG_QUEUE_ORDER) == 0
      ? MLN_GPU_SYNC_QUEUE_ORDER
      : MLN_GPU_SYNC_OPEN_GL_FENCE;
  refused.handle = 1;
  TEST_ASSERT_BITS_LOW(1U << refused.kind, capabilities.consumer_sync_kinds);
  MLN_TEST_STATUS(
    MLN_STATUS_UNSUPPORTED,
    mln_acquired_frame_release(frame, &refused, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, frame);
  mln_msg_frame_result result = {0};
  mln_rpc_client result_client = {0};
  MLN_TEST_OK(
    mln_rpc_acquired_frame_result(&result_client, frame, &result, NULL)
  );
  mln_rpc_close(&result_client);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  mln_test_render_release_frame(&frame);

  released_frame = MLN_HANDLE_NULL;
  detach(runtime, map, &fixture);
}

// Abandon right after the host acquires a frame succeeds even though a core
// worker may still be inside the call that rendered it. The ring's textures
// are the host's, so abandon destroys a Vulkan or Metal backend and renderer,
// whose objects the host never reads, and keeps an OpenGL or WebGPU one,
// which only its graphics thread may destroy.
static void an_acquired_frame_still_releases_after_abandon(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 250);

  uint32_t kept;
  MLN_TEST_OK(mln_test_abandon_target(
    fixture.map, MLN_ABANDON_MODE_RELEASE_IF_SAFE, &kept, NULL
  ));
#if defined(MLN_FFI_TEST_BACKEND_VULKAN) || defined(MLN_FFI_TEST_BACKEND_METAL)
  TEST_ASSERT_EQUAL_UINT32(0, kept);
#else
  TEST_ASSERT_EQUAL_UINT32(2, kept);
#endif
  // The frame keeps its own result and info, but the session no longer backs
  // the objects that it lends.
  mln_msg_frame_result result = {0};
  mln_rpc_client result_client = {0};
  MLN_TEST_OK(
    mln_rpc_acquired_frame_result(&result_client, frame, &result, NULL)
  );
  mln_rpc_close(&result_client);
  const mln_msg_frame_info info = mln_test_frame_info(frame);
  expect_info(&info);
  mln_gpu_sync sync = {.size = sizeof(mln_gpu_sync)};
  MLN_TEST_STATUS(
    MLN_STATUS_TARGET_LOST, mln_test_producer_sync(frame, &sync, NULL)
  );
  mln_test_render_release_frame(&frame);
  detach(runtime, map, &fixture);
}

// A release while detach is in flight finds the frame already released
// before it looks at the sync kind, which would read the session's backend
// that the detach may be destroying.
static void a_stale_release_during_detach_is_refused_before_its_sync(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 170);
  const mln_acquired_frame stale = frame;
  mln_test_render_release_frame(&frame);

  mln_test_rpc detached = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_detach_target(
    &detached.client, fixture.map, detached.mailbox, 1, NULL
  ));
  mln_gpu_sync unsupported = {.size = sizeof(mln_gpu_sync)};
  unsupported.kind = 999;
  MLN_TEST_INVALID_STATE(mln_acquired_frame_release(stale, &unsupported, NULL));
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &detached));
  mln_test_rpc_close(&detached);
  detach(runtime, map, &fixture);
}

static void borrowed_views_hold_a_frame_until_every_view_ends(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 1);

  MLN_TEST_INVALID(
    mln_acquired_frame_view_begin(frame, NULL, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(mln_test_last_error(), "out_scope must not be null"),
    mln_test_last_error()
  );
  void* scopes[2] = {NULL, NULL};
  for (size_t index = 0; index < 2; index += 1) {
    MLN_TEST_OK(mln_acquired_frame_view_begin(frame, &scopes[index], NULL));
    TEST_ASSERT_NOT_NULL(scopes[index]);
  }
  const mln_gpu_sync sync = {
    .size = sizeof(mln_gpu_sync), .kind = MLN_GPU_SYNC_CPU_COMPLETE
  };
  mln_rpc_client client = {0};
  for (size_t index = 0; index < 2; index += 1) {
    MLN_TEST_STATUS(
      MLN_STATUS_BUSY, mln_rpc_release_frame(
                         &client, frame, MLN_CONSUMER_COMPLETION_CPU_COMPLETE,
                         NULL
                       )
    );
    const mln_acquired_frame held = frame;
    MLN_TEST_STATUS(
      MLN_STATUS_BUSY, mln_acquired_frame_release(frame, &sync, NULL)
    );
    TEST_ASSERT_EQUAL_UINT64(held, frame);
    mln_acquired_frame_view_end(scopes[index]);
  }
  mln_rpc_close(&client);
  mln_acquired_frame_view_end(NULL);

  const mln_acquired_frame released = frame;
  mln_test_render_release_frame(&frame);
  void* stale = NULL;
  MLN_TEST_INVALID_STATE(mln_acquired_frame_view_begin(released, &stale, NULL));
  TEST_ASSERT_NULL(stale);
  detach(runtime, map, &fixture);
}

// A view keeps its frame's texture and sync objects in place, which an abandon
// would let go of.
static void an_open_view_holds_an_abandon_back(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  mln_acquired_frame frame = mln_test_render_and_acquire(&fixture, 1);
  void* scope = NULL;
  MLN_TEST_OK(mln_acquired_frame_view_begin(frame, &scope, NULL));

  uint32_t kept;
  MLN_TEST_STATUS(
    MLN_STATUS_BUSY,
    mln_test_abandon_target(
      fixture.map, MLN_ABANDON_MODE_RELEASE_IF_SAFE, &kept, NULL
    )
  );
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(fixture.map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(MLN_RENDER_STATE_ATTACHED, snapshot.state);
  mln_gpu_sync sync = {.size = sizeof(mln_gpu_sync)};
  MLN_TEST_OK(mln_test_producer_sync(frame, &sync, NULL));

  mln_acquired_frame_view_end(scope);
  MLN_TEST_OK(mln_test_abandon_target(
    fixture.map, MLN_ABANDON_MODE_RELEASE_IF_SAFE, &kept, NULL
  ));
  mln_test_render_release_frame(&frame);
  detach(runtime, map, &fixture);
}

// A frame wake that runs on the session's thread, as one without a delivery
// queue does, opens a view while another thread abandons the session.
typedef struct view_during_abandon {
  mln_map map;
  mln_acquired_frame frame;
  atomic_bool armed;
  atomic_bool entered;
  atomic_bool done;
  mln_status view_status;
} view_during_abandon;

static bool session_abandoned(void* context) {
  const view_during_abandon* probe = context;
  mln_msg_render_snapshot snapshot = {0};
  return mln_test_render_snapshot(probe->map, &snapshot, NULL) ==
           MLN_STATUS_OK &&
         snapshot.state == MLN_RENDER_STATE_ABANDONED;
}

static void open_a_view_once_abandoned(void* user_data) {
  view_during_abandon* probe = user_data;
  mln_test_pulse();
  bool expected = true;
  if (!atomic_compare_exchange_strong(&probe->armed, &expected, false)) return;
  mln_test_flag_set(&probe->entered);
  // The abandon has begun once the session reports it, and waits for this
  // thread to let go of the session's graphics objects.
  if (
    mln_test_await(
      session_abandoned, probe, mln_test_deadline_default(),
      "an abandon from another thread"
    )
  ) {
    void* scope = NULL;
    probe->view_status =
      mln_acquired_frame_view_begin(probe->frame, &scope, NULL);
    mln_acquired_frame_view_end(scope);
  }
  mln_test_flag_set(&probe->done);
}

static void a_view_opened_during_an_abandon_finds_the_session_gone(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  view_during_abandon probe = {.view_status = MLN_STATUS_OK};
  atomic_init(&probe.armed, false);
  atomic_init(&probe.entered, false);
  atomic_init(&probe.done, false);
  mln_render_attach_options options = {
    .size = sizeof(mln_render_attach_options)
  };
  options.frame_wake =
    (mln_wake){.callback = open_a_view_once_abandoned, .user_data = &probe};
  options.driver_work_wake = mln_test_pulse_wake();
  mln_test_render_fixture fixture = {0};
  mln_test_rpc attached = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_test_render_fixture_start_attach(map, &options, &attached, &fixture)
  );
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &attached));
  mln_test_rpc_close(&attached);
  probe.map = fixture.map;
  probe.frame = mln_test_render_and_acquire(&fixture, 1);
  // A caller driver runs the wake on this thread.
  if (fixture.driver != MLN_RENDER_DRIVER_CORE_WORKER) {
    mln_test_render_release_frame(&probe.frame);
    detach(runtime, map, &fixture);
    return;
  }

  atomic_store(&probe.armed, true);
  mln_test_render_demand_forced(&fixture, 2);
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe.entered));
  uint32_t kept;
  MLN_TEST_OK(mln_test_abandon_target(
    fixture.map, MLN_ABANDON_MODE_RELEASE_IF_SAFE, &kept, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe.done));
  MLN_TEST_STATUS(MLN_STATUS_TARGET_LOST, probe.view_status);

  mln_test_render_release_frame(&probe.frame);
  detach(runtime, map, &fixture);
}

// Waits for earlier driver work and verifies that parked demands have no
// result.
static void expect_parked_demand(const mln_test_render_fixture* fixture) {
  MLN_TEST_OK(mln_test_render_run(fixture, mln_rpc_reduce_memory_use));
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture->map, &batch, NULL));
  TEST_ASSERT_NULL(batch);
}

// A binding's finalizer disposes a frame in place of a synchronized release.
static void disposing_a_frame_quarantines_only_its_slot(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  mln_acquired_frame kept = mln_test_render_and_acquire(&fixture, 1);
  const mln_acquired_frame disposed = mln_test_render_and_acquire(&fixture, 2);
  void* open = NULL;
  MLN_TEST_OK(mln_acquired_frame_view_begin(disposed, &open, NULL));

  MLN_TEST_OK(mln_handle_dispose(disposed, MLN_TEST_DIAGNOSTIC));
  MLN_TEST_OK(mln_handle_dispose(disposed, NULL));
  void* stale = NULL;
  MLN_TEST_INVALID_STATE(mln_acquired_frame_view_begin(disposed, &stale, NULL));
  TEST_ASSERT_NULL(stale);
  void* sibling = NULL;
  MLN_TEST_OK(mln_acquired_frame_view_begin(kept, &sibling, NULL));
  mln_msg_frame_result result = {0};
  mln_rpc_client result_client = {0};
  MLN_TEST_OK(
    mln_rpc_acquired_frame_result(&result_client, kept, &result, NULL)
  );
  mln_rpc_close(&result_client);
  TEST_ASSERT_EQUAL_UINT64(1, result.token);
  mln_acquired_frame_view_end(sibling);
  mln_acquired_frame_view_end(open);

  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(fixture.map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(MLN_RENDER_STATE_ATTACHED, snapshot.state);
  TEST_ASSERT_EQUAL_UINT32(1, snapshot.acquired_frame_count);
  mln_test_render_release_frame(&kept);

  // Holding the frame in the one usable slot leaves the next demand nowhere
  // to render, even though the quarantined slot holds no frame.
  mln_acquired_frame held = mln_test_render_and_acquire(&fixture, 3);
  mln_test_render_demand_forced(&fixture, 4);
  expect_parked_demand(&fixture);
  mln_test_render_release_frame(&held);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
  result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(4, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  detach_keeping_the_ring(runtime, map, &fixture);
}

static void a_fully_quarantined_ring_takes_no_more_demands(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture, mln_test_empty_style_json);
  const mln_acquired_frame first = mln_test_render_and_acquire(&fixture, 1);
  const mln_acquired_frame second = mln_test_render_and_acquire(&fixture, 2);
  // Forced demands remain independent, so both park.
  mln_test_render_demand_forced(&fixture, 3);
  mln_test_render_demand_forced(&fixture, 4);
  expect_parked_demand(&fixture);

  MLN_TEST_OK(mln_handle_dispose(first, NULL));
  MLN_TEST_OK(mln_handle_dispose(second, NULL));
  mln_msg_frame_result results[2];
  mln_test_render_wait_for_result_list(&fixture, 2, results);
  for (size_t index = 0; index < 2; index += 1) {
    TEST_ASSERT_EQUAL_UINT64(3 + index, results[index].token);
    TEST_ASSERT_EQUAL_UINT32(
      MLN_FRAME_DISPOSITION_TARGET_NOT_READY, results[index].disposition
    );
  }

  mln_msg_frame_demand demand = {0};
  demand.token = 5;
  MLN_TEST_INVALID_STATE(
    mln_test_demand_frame(fixture.map, demand, MLN_TEST_DIAGNOSTIC)
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(mln_test_last_error(), "quarantined"), mln_test_last_error()
  );
  detach_keeping_the_ring(runtime, map, &fixture);
}

static void render_forced(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  TEST_ASSERT_EQUAL_UINT64(token, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  mln_test_free_frames(batch);
}

// Only an offscreen session resizes its texture; a borrowed ring takes new
// textures instead.
static void a_resize_renders_and_reads_back_at_the_new_size(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  render_forced(&fixture, 301);

  const mln_logical_size resized = {.width = 48, .height = 24};
  MLN_TEST_OK(mln_test_render_resize(
    &fixture, mln_test_render_extent(fixture.map, resized)
  ));
  render_forced(&fixture, 302);
  mln_msg_pixel_layout info = {0};
  MLN_TEST_OK(mln_test_render_read_back(&fixture, &info, NULL, 0));
  TEST_ASSERT_EQUAL_UINT32(48, info.width);
  TEST_ASSERT_EQUAL_UINT32(24, info.height);
  detach(runtime, map, &fixture);
}

// Renders one forced frame and returns its result, releasing any frame the
// ring holds so it never fills.
static mln_msg_frame_result render_one(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  while (mln_test_acquire_frame(fixture->map, &frame, NULL) == MLN_STATUS_OK &&
         frame != MLN_HANDLE_NULL) {
    mln_test_render_release_frame(&frame);
  }
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  return result;
}

static void set_zoom(mln_map map, uint32_t mode, double zoom) {
  mln_msg_camera_update update = {0};
  update.mode = mode;
  update.camera.zoom.present = true;
  update.camera.zoom.value = zoom;
  // Far longer than any run, so an ease is still going at every frame below
  // until the jump ends it.
  update.animation.duration_ms.present = true;
  update.animation.duration_ms.value = 3600000;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

// Renders one forced frame and waits until the map has handled it. The map
// queues the frame-finished event while it handles the frame on the runtime
// worker, so a map command submitted once the event arrives runs after that
// handling, and after any update the handling published. A fence submitted
// before the event would not do: it waits only for earlier submissions, not
// for the worker.
static mln_msg_frame_result render_and_settle(
  const mln_test_render_fixture* fixture, mln_runtime runtime, mln_map map,
  uint64_t token
) {
  const mln_msg_frame_result result = render_one(fixture, token);
  mln_view_runtime_event event = {0};
  TEST_ASSERT_TRUE(mln_test_await_event(
    runtime, MLN_EVENT_KIND_MAP_RENDER_FRAME_FINISHED, map, &event, NULL, 0
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_map_settings(
    &rpc.client, map,
    (mln_msg_map_settings){.event_mask = {true, MLN_EVENT_MASK_ALL}},
    rpc.mailbox, 1, NULL
  ));
  return result;
}

// While a camera transition runs, the map publishes a new update after every
// frame, which is how a render-if-needed host learns to render again. The
// camera alone leaves needs_repaint unset: it reports the renderer's own
// transitions, which this style makes instant, placement fades included. A
// jump ends the camera transition, and the map stops publishing.
static void a_camera_transition_publishes_an_update_after_every_frame(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(
    &runtime, &map, &fixture,
    MLN_BUFFER_LITERAL(
      "{\"version\":8,\"sources\":{},\"layers\":[],"
      "\"transition\":{\"duration\":0,\"delay\":0}}"
    )
  );
  set_zoom(map, MLN_CAMERA_MODE_EASE, 8.0);
  mln_msg_frame_result previous = render_and_settle(&fixture, runtime, map, 1);
  for (uint64_t token = 2; token <= 4; token += 1) {
    const mln_msg_frame_result result =
      render_and_settle(&fixture, runtime, map, token);
    TEST_ASSERT_GREATER_THAN_UINT64(
      previous.map_update_generation, result.map_update_generation
    );
    TEST_ASSERT_FALSE(result.needs_repaint);
    previous = result;
  }

  set_zoom(map, MLN_CAMERA_MODE_JUMP, 2.0);
  const mln_msg_frame_result settled =
    render_and_settle(&fixture, runtime, map, 5);
  TEST_ASSERT_FALSE(settled.needs_repaint);
  TEST_ASSERT_EQUAL_UINT64(
    settled.map_update_generation, render_one(&fixture, 6).map_update_generation
  );
  detach(runtime, map, &fixture);
}

MLN_TEST_GROUP {
  RUN_TEST(texture_readback_copies_the_latest_rendered_frame);
  RUN_TEST(only_the_sessions_backend_describes_its_frame_texture);
  RUN_TEST(accessors_and_release_reject_a_broken_frame_or_record);
  RUN_TEST(an_acquired_frame_still_releases_after_abandon);
  RUN_TEST(a_stale_release_during_detach_is_refused_before_its_sync);
  RUN_TEST(borrowed_views_hold_a_frame_until_every_view_ends);
  RUN_TEST(an_open_view_holds_an_abandon_back);
  RUN_TEST(a_view_opened_during_an_abandon_finds_the_session_gone);
  RUN_TEST(disposing_a_frame_quarantines_only_its_slot);
  RUN_TEST(a_fully_quarantined_ring_takes_no_more_demands);
  RUN_TEST(a_resize_renders_and_reads_back_at_the_new_size);
  RUN_TEST(a_camera_transition_publishes_an_update_after_every_frame);
}
