// Replacing and releasing a session's target.
//
// The targets come from tests/graphics for the preset's backend, so the
// browser presets, whose canvases JavaScript owns, have no cases here.

#include "support/frames.h"
#include "support/host_graphics.h"
#include "support/style.h"
#include "support/test_support.h"

#if defined(MLN_FFI_TEST_BACKEND_METAL)
#include <objc/message.h>
#include <objc/runtime.h>
#elif !defined(MLN_FFI_TEST_BACKEND_VULKAN)
#define HOST_OPENGL 1
#endif

enum { pixel_count = MLN_TEST_HOST_TARGET_SIZE * MLN_TEST_HOST_TARGET_SIZE };

static const uint8_t red[4] = {255, 0, 0, 255};
static const uint8_t blue[4] = {0, 0, 255, 255};

// Creating or reading from another graphics object can leave its context
// current, and an OpenGL fixture's driver needs its own.
static void restore_fixture_context(const mln_test_render_fixture* fixture) {
#if defined(HOST_OPENGL)
  TEST_ASSERT_TRUE(
    mln_test_graphics_make_current(mln_test_render_fixture_graphics(fixture))
  );
#else
  (void)fixture;
#endif
}

// A Metal layer reports the drawable size the session gave it, so the case
// first shrinks the layer tests/graphics sized; the other backends' surfaces
// report nothing a host can read.
#if defined(MLN_FFI_TEST_BACKEND_METAL)
typedef struct layer_size {
  double width;
  double height;
} layer_size;

static id metal_layer(const mln_test_render_surface* surface) {
  id layer = (id)mln_test_render_surface_metal_layer(surface);
  TEST_ASSERT_NOT_NULL(layer);
  return layer;
}

static layer_size drawable_size(const mln_test_render_surface* surface) {
  return ((layer_size (*)(id, SEL))objc_msgSend)(
    metal_layer(surface), sel_registerName("drawableSize")
  );
}
#endif

static void unconfigure_surface(const mln_test_render_surface* surface) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  ((void (*)(id, SEL, layer_size))objc_msgSend)(
    metal_layer(surface), sel_registerName("setDrawableSize:"),
    (layer_size){1.0, 1.0}
  );
  TEST_ASSERT_EQUAL_INT(1, (int)drawable_size(surface).width);
#else
  (void)surface;
#endif
}

static void expect_surface_configured(
  const mln_test_render_surface* surface, int width, int height
) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  const layer_size size = drawable_size(surface);
  TEST_ASSERT_EQUAL_INT(width, (int)size.width);
  TEST_ASSERT_EQUAL_INT(height, (int)size.height);
#else
  (void)surface;
  (void)width;
  (void)height;
#endif
}

static void finish(
  const mln_test_render_fixture* fixture, mln_test_rpc* rpc, bool borrowed,
  const char* what
) {
  TEST_ASSERT_EQUAL_INT_MESSAGE(
    MLN_STATUS_OK, mln_test_render_rpc_wait(fixture, rpc), what
  );
  TEST_ASSERT_EQUAL_UINT32(MLN_OP_SET_TARGET, rpc->reply.opcode);
  mln_wire_reader reader = {rpc->reply.message.data, rpc->reply.message.size};
  mln_msg_option_gpu_sync sync;
  TEST_ASSERT_TRUE(mln_wire_read_option_gpu_sync(&reader, &sync));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  TEST_ASSERT_EQUAL_INT(borrowed, sync.present);
  mln_test_rpc_close(rpc);
}

// No transition, so the next frame shows the change.
static void paint_background_blue(mln_map map) {
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("bg"),
      MLN_BUFFER_LITERAL("background-color-transition"),
      MLN_JSON_LITERAL("{\"duration\":0}")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("bg"), MLN_BUFFER_LITERAL("background-color"),
      MLN_JSON_LITERAL("\"#0000ff\"")
    },
    rpc.mailbox, 1, NULL
  ));
}

static uint32_t render_frame(const mln_test_render_fixture* fixture) {
  static uint64_t next_token = 1;
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_FORCE;
  demand.token = next_token++;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  uint32_t disposition = UINT32_MAX;
  for (size_t index = 0; index < batch->count; index += 1) {
    const mln_msg_frame_result* result = &batch->results[index];
    if (result->token == demand.token) {
      disposition = result->disposition;
    }
  }
  mln_test_free_frames(batch);
  return disposition;
}

static size_t count_color(const uint8_t* pixels, const uint8_t color[4]) {
  size_t matching = 0;
  for (size_t index = 0; index < pixel_count; index += 1) {
    matching += memcmp(&pixels[index * 4], color, 4) == 0;
  }
  return matching;
}

// Every pixel of `texture` holds `color`.
static void expect_texture_color(
  const mln_test_render_fixture* fixture, mln_test_graphics_texture* texture,
  const uint8_t color[4], const char* what
) {
  static uint8_t pixels[pixel_count * 4];
  const bool read =
    texture == NULL
      ? mln_test_render_fixture_read_texture(fixture, pixels, sizeof(pixels))
      : mln_test_graphics_texture_read_rgba8(texture, pixels, sizeof(pixels));
  restore_fixture_context(fixture);
  TEST_ASSERT_TRUE_MESSAGE(read, mln_test_graphics_last_error());
  TEST_ASSERT_EQUAL_size_t_MESSAGE(
    pixel_count, count_color(pixels, color), what
  );
}

// The center pixel of an offscreen session's latest frame holds `color`.
static void expect_offscreen_color(
  const mln_test_render_fixture* fixture, const uint8_t color[4],
  const char* what
) {
  mln_test_rpc readback = mln_test_rpc_open();
  const mln_msg_pixel_layout layout = mln_test_read_texture(fixture, &readback);
  const size_t offset = (size_t)(layout.height / 2) * layout.stride +
                        (size_t)(layout.width / 2) * 4;
  TEST_ASSERT_EQUAL_HEX8_ARRAY_MESSAGE(
    color, (const uint8_t*)readback.payload.data + offset, 4, what
  );
  mln_test_rpc_close(&readback);
}

static void release_target(
  const mln_test_render_fixture* fixture, bool borrowed
);

static bool has_target(const mln_test_render_fixture* fixture) {
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(
    mln_test_render_snapshot(fixture->map, &snapshot, MLN_TEST_DIAGNOSTIC)
  );
  return snapshot.has_target;
}

typedef struct retarget_map {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture;
} retarget_map;

enum target_kind { TARGET_OFFSCREEN, TARGET_BORROWED, TARGET_SURFACE };

static void open_map(enum target_kind kind, retarget_map* out) {
  out->runtime = mln_test_create_runtime();
  out->map = mln_test_create_map(out->runtime);
  mln_test_load_style_and_wait(out->map, mln_test_red_background_style_json);
  bool attached = false;
  switch (kind) {
    case TARGET_OFFSCREEN:
      attached =
        mln_test_render_fixture_create_offscreen(out->map, &out->fixture);
      break;
    case TARGET_BORROWED:
      attached = mln_test_render_fixture_create_borrowed_ring(
        out->map, &out->fixture, 1, MLN_TEST_PRESET_DRIVER
      );
      break;
    case TARGET_SURFACE:
      attached =
        mln_test_render_fixture_create_surface(out->map, &out->fixture);
      break;
  }
  TEST_ASSERT_TRUE_MESSAGE(attached, mln_test_graphics_last_error());
}

static void tear_down_map(retarget_map* map) {
  mln_test_render_fixture_destroy(&map->fixture);
  mln_test_destroy_map(map->map);
  mln_test_destroy_runtime(map->runtime);
}

static void a_borrowed_texture_retarget_renders_into_the_new_texture(void) {
  retarget_map map = {0};
  open_map(TARGET_BORROWED, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  expect_texture_color(fixture, NULL, red, "the first texture");

  mln_test_graphics_texture* replacement =
    mln_test_render_fixture_new_texture(fixture);
  TEST_ASSERT_NOT_NULL_MESSAGE(replacement, mln_test_graphics_last_error());
  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, &replacement, 1, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the texture replacement");

  paint_background_blue(map.map);
  MLN_TEST_OK(mln_test_map_fence(map.map));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  expect_texture_color(fixture, replacement, blue, "the replacement");
  expect_texture_color(fixture, NULL, red, "the replaced texture");
  tear_down_map(&map);
}

static void open_borrowed_ring(retarget_map* out, uint32_t driver) {
  out->runtime = mln_test_create_runtime();
  out->map = mln_test_create_map(out->runtime);
  mln_test_load_style_and_wait(out->map, mln_test_red_background_style_json);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_render_fixture_create_borrowed_ring(
      out->map, &out->fixture, 2, driver
    ),
    mln_test_graphics_last_error()
  );
}

static mln_status acquire(
  const mln_test_render_fixture* fixture, mln_acquired_frame* out_frame
) {
  *out_frame = MLN_HANDLE_NULL;
  return mln_test_acquire_frame(fixture->map, out_frame, NULL);
}

static void release(mln_acquired_frame* frame) {
  const mln_gpu_sync sync = {
    .size = sizeof(mln_gpu_sync), .kind = MLN_GPU_SYNC_CPU_COMPLETE
  };
  MLN_TEST_OK(mln_acquired_frame_release(*frame, &sync, NULL));
  *frame = MLN_HANDLE_NULL;
}

// A replacement is refused while the host holds a frame of the ring, because
// an acquired frame names a texture that the replacement retires.
static void a_borrowed_retarget_is_refused_while_a_frame_is_acquired(void) {
  retarget_map map = {0};
  open_borrowed_ring(&map, MLN_TEST_PRESET_DRIVER);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_graphics_texture* replacements[2] = {
    mln_test_render_fixture_new_texture(fixture),
    mln_test_render_fixture_new_texture(fixture),
  };
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[0], mln_test_graphics_last_error());
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[1], mln_test_graphics_last_error());
  restore_fixture_context(fixture);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  mln_acquired_frame held = MLN_HANDLE_NULL;
  MLN_TEST_OK(acquire(fixture, &held));

  mln_test_rpc refused = mln_test_rpc_open();
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_INVALID_STATE,
    mln_test_render_fixture_set_textures(fixture, replacements, 2, &refused)
  );
  TEST_ASSERT_FALSE(mln_test_rpc_received(&refused));
  mln_test_rpc_close(&refused);

  release(&held);
  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, replacements, 2, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the ring replacement");
  tear_down_map(&map);
}

// A frame disposed without consumer synchronization quarantines its slot, since
// the host's GPU may still read the slot's texture. A replacement retires those
// textures, so it returns every slot to service, even in a ring that refused
// frames because each of its slots was quarantined.
static void a_borrowed_retarget_returns_quarantined_slots_to_service(void) {
  retarget_map map = {0};
  open_borrowed_ring(&map, MLN_TEST_PRESET_DRIVER);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_graphics_texture* replacements[2] = {
    mln_test_render_fixture_new_texture(fixture),
    mln_test_render_fixture_new_texture(fixture),
  };
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[0], mln_test_graphics_last_error());
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[1], mln_test_graphics_last_error());
  restore_fixture_context(fixture);
  for (int index = 0; index < 2; index += 1) {
    TEST_ASSERT_EQUAL_UINT32(
      MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
    );
    mln_acquired_frame frame = MLN_HANDLE_NULL;
    MLN_TEST_OK(acquire(fixture, &frame));
    MLN_TEST_OK(mln_handle_dispose(frame, NULL));
  }
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_FORCE;
  demand.token = 2000;
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_INVALID_STATE, mln_test_demand_frame(fixture->map, demand, NULL)
  );

  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, replacements, 2, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the ring replacement");

  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  MLN_TEST_OK(acquire(fixture, &frame));
  uint32_t slot = UINT32_MAX;
  const uint64_t texture = mln_test_frame_texture_handle(frame, &slot);
  TEST_ASSERT_LESS_THAN_UINT32(2, slot);
  TEST_ASSERT_EQUAL_UINT64(
    mln_test_texture_handle(replacements[slot]), texture
  );
  release(&frame);
  tear_down_map(&map);
}

// Driver service runs the demand and the replacement in queue order, so the
// demand renders into a texture that the replacement retires.
static void frames_published_before_a_retarget_cannot_be_acquired(void) {
  retarget_map map = {0};
  open_borrowed_ring(&map, MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_graphics_texture* replacements[2] = {
    mln_test_render_fixture_new_texture(fixture),
    mln_test_render_fixture_new_texture(fixture),
  };
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[0], mln_test_graphics_last_error());
  TEST_ASSERT_NOT_NULL_MESSAGE(replacements[1], mln_test_graphics_last_error());
  restore_fixture_context(fixture);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );

  // Forced, since the map may have published nothing newer than the frame
  // above.
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_FORCE;
  demand.token = 1000;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, replacements, 2, &completion),
    mln_test_last_error()
  );
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  MLN_TEST_OK(acquire(fixture, &frame));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, frame);

  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(demand.token, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  finish(fixture, &completion, true, "the ring replacement");
  MLN_TEST_OK(acquire(fixture, &frame));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, frame);

  paint_background_blue(map.map);
  MLN_TEST_OK(mln_test_map_fence(map.map));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  MLN_TEST_OK(acquire(fixture, &frame));
  uint32_t slot = UINT32_MAX;
  const uint64_t texture = mln_test_frame_texture_handle(frame, &slot);
  TEST_ASSERT_LESS_THAN_UINT32(2, slot);
  TEST_ASSERT_EQUAL_UINT64(
    mln_test_texture_handle(replacements[slot]), texture
  );
  expect_texture_color(fixture, replacements[slot], blue, "the new texture");
  release(&frame);
  tear_down_map(&map);
}

// A replacement holds no frame of the map's latest update, so a demand that
// waits for an update renders into it with no update to wait for.
static void a_borrowed_retarget_renders_a_waiting_demand(void) {
  retarget_map map = {0};
  open_map(TARGET_BORROWED, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_render_until_idle(map.runtime, map.map, fixture);
  mln_test_graphics_texture* replacement =
    mln_test_render_fixture_new_texture(fixture);
  TEST_ASSERT_NOT_NULL_MESSAGE(replacement, mln_test_graphics_last_error());
  restore_fixture_context(fixture);

  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = 3000;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  // The fence runs after the driver evaluated the demand, which then waits.
  // It publishes no map update, which would end the wait.
  mln_test_render_fence(fixture);
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture->map, &batch, NULL));
  TEST_ASSERT_NULL(batch);

  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, &replacement, 1, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the texture replacement");
  batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(3000, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  expect_texture_color(fixture, replacement, red, "the replacement");
  tear_down_map(&map);
}

// A host may hand the session its current target again, such as on every
// frame. That changes nothing, so a demand that waits for an update keeps
// waiting rather than rendering a frame the target already has. Once the
// session has released that target, handing it over again gives the session a
// target.
static void a_retarget_to_the_current_target_renders_nothing(void) {
  retarget_map map = {0};
  open_map(TARGET_BORROWED, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_graphics_texture* texture =
    mln_test_render_fixture_new_texture(fixture);
  TEST_ASSERT_NOT_NULL_MESSAGE(texture, mln_test_graphics_last_error());
  restore_fixture_context(fixture);
  mln_test_rpc completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, &texture, 1, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the texture replacement");
  mln_test_render_until_idle(map.runtime, map.map, fixture);

  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = 3500;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, &texture, 1, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the same texture again");
  TEST_ASSERT_TRUE(has_target(fixture));
  // The fence runs after the replacement. It publishes no map update, which
  // would end the wait.
  mln_test_render_fence(fixture);
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture->map, &batch, NULL));
  TEST_ASSERT_NULL(batch);

  // A release ends the wait, which shows the demand was still waiting.
  release_target(fixture, true);
  batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(demand.token, result.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, result.disposition
  );
  TEST_ASSERT_FALSE(has_target(fixture));

  completion = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_test_render_fixture_set_textures(fixture, &texture, 1, &completion),
    mln_test_last_error()
  );
  finish(fixture, &completion, true, "the released texture again");
  TEST_ASSERT_TRUE(has_target(fixture));
  tear_down_map(&map);
}

static void a_retarget_sizes_the_map_to_the_new_target(enum target_kind kind) {
  enum { width = 48, height = 40 };
  retarget_map map = {0};
  open_map(kind, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );

  mln_test_rpc completion = mln_test_rpc_open();
  mln_test_render_surface* surface = NULL;
  if (kind == TARGET_SURFACE) {
    surface = mln_test_render_fixture_new_sized_surface(fixture, width, height);
    TEST_ASSERT_NOT_NULL_MESSAGE(surface, mln_test_graphics_last_error());
    unconfigure_surface(surface);
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_surface(fixture, surface, &completion),
      mln_test_last_error()
    );
  } else {
    mln_test_graphics_texture* texture =
      mln_test_render_fixture_new_sized_texture(fixture, width, height);
    TEST_ASSERT_NOT_NULL_MESSAGE(texture, mln_test_graphics_last_error());
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_textures(fixture, &texture, 1, &completion),
      mln_test_last_error()
    );
  }
  finish(fixture, &completion, kind == TARGET_BORROWED, "the replacement");
  if (surface != NULL) {
    expect_surface_configured(surface, width, height);
  }
  // A later query completes after the resize that the replacement submitted.
  MLN_TEST_OK(mln_test_map_fence(map.map));
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map.map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(width, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(height, snapshot.view.extent.height);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  tear_down_map(&map);
}

static void a_borrowed_retarget_sizes_the_map(void) {
  a_retarget_sizes_the_map_to_the_new_target(TARGET_BORROWED);
}

static void a_surface_retarget_sizes_the_map(void) {
  a_retarget_sizes_the_map_to_the_new_target(TARGET_SURFACE);
}

enum target_origin {
  // The graphics object the session attached with.
  ORIGIN_SESSION,
  // The session's Metal device, in a pixel format other than the session's.
  ORIGIN_OTHER_FORMAT,
};

typedef struct refusal_row {
  const char* label;
  enum target_kind session;
  enum target_kind replacement;
  enum target_origin origin;
  // The submission's status, and when that is OK, the completion's. The
  // driver compares a replacement's format with the session's own, so that
  // refusal arrives as a completion, as set_target's Completes-with list
  // says.
  mln_status submission;
  mln_status completion;
  const char* diagnostic;
} refusal_row;

static const refusal_row refusal_rows[] = {
  {"a borrowed texture takes no surface", TARGET_BORROWED, TARGET_SURFACE,
   ORIGIN_SESSION, MLN_STATUS_UNSUPPORTED, MLN_STATUS_OK, "native surface"},
  {"a surface takes no texture", TARGET_SURFACE, TARGET_BORROWED,
   ORIGIN_SESSION, MLN_STATUS_UNSUPPORTED, MLN_STATUS_OK,
   "caller-owned texture"},
// The pixel format is a property of a Metal texture, so a Metal session
// refuses a texture of another one.
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  {"a texture of another pixel format", TARGET_BORROWED, TARGET_BORROWED,
   ORIGIN_OTHER_FORMAT, MLN_STATUS_OK, MLN_STATUS_UNSUPPORTED, "pixel format"},
#endif
};

typedef struct replacement {
  mln_test_graphics_texture* texture;
  mln_test_render_surface* surface;
  // An id<MTLTexture> the case made itself.
  void* metal_texture;
} replacement;

#if defined(MLN_FFI_TEST_BACKEND_METAL)
// MTLPixelFormatRGBA8Unorm, where tests/graphics makes BGRA8Unorm textures.
enum { metal_rgba8_unorm = 70 };

static void* new_rgba_texture(const mln_test_render_fixture* fixture) {
  mln_test_graphics_context context = {0};
  TEST_ASSERT_TRUE(mln_test_graphics_get_context(
    mln_test_render_fixture_graphics(fixture), &context
  ));
  id descriptor = ((
    id (*)(Class, SEL, unsigned long, unsigned long, unsigned long, bool)
  )objc_msgSend)(
    objc_getClass("MTLTextureDescriptor"),
    sel_registerName(
      "texture2DDescriptorWithPixelFormat:width:height:"
      "mipmapped:"
    ),
    metal_rgba8_unorm, MLN_TEST_HOST_TARGET_SIZE, MLN_TEST_HOST_TARGET_SIZE,
    false
  );
  // MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget.
  ((void (*)(id, SEL, unsigned long))objc_msgSend)(
    descriptor, sel_registerName("setUsage:"), 5
  );
  return ((void* (*)(id, SEL, id))objc_msgSend)(
    (id)context.metal_device, sel_registerName("newTextureWithDescriptor:"),
    descriptor
  );
}
#endif

static replacement make_replacement(
  const refusal_row* row, const mln_test_render_fixture* fixture
) {
  replacement made = {0};
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  if (row->origin == ORIGIN_OTHER_FORMAT) {
    made.metal_texture = new_rgba_texture(fixture);
    TEST_ASSERT_NOT_NULL(made.metal_texture);
    return made;
  }
#endif
  if (row->replacement == TARGET_SURFACE) {
    made.surface = mln_test_render_fixture_new_surface(fixture);
  } else {
    made.texture = mln_test_render_fixture_new_texture(fixture);
  }
  TEST_ASSERT_TRUE_MESSAGE(
    made.texture != NULL || made.surface != NULL, mln_test_graphics_last_error()
  );
  return made;
}

static void release_replacement(replacement* made) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  if (made->metal_texture != NULL) {
    ((void (*)(id, SEL))objc_msgSend)(
      (id)made->metal_texture, sel_registerName("release")
    );
  }
#else
  (void)made;
#endif
}

static void expect_old_target_rendering(
  const refusal_row* row, retarget_map* map
) {
  const mln_test_render_fixture* fixture = &map->fixture;
  paint_background_blue(map->map);
  MLN_TEST_OK(mln_test_map_fence(map->map));
  TEST_ASSERT_EQUAL_UINT32_MESSAGE(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture), row->label
  );
  if (row->session == TARGET_BORROWED) {
    expect_texture_color(fixture, NULL, blue, row->label);
  }
}

static mln_status submit_metal_texture(
  const mln_test_render_fixture* fixture, void* texture,
  mln_test_rpc* completion
) {
#if defined(MLN_FFI_TEST_BACKEND_METAL)
  void* const entry = texture;
  const mln_render_target replacement = {
    .size = sizeof(mln_render_target),
    .kind = MLN_RENDER_TARGET_KIND_METAL_BORROWED_TEXTURES,
    .data.metal_borrowed_textures = {
      .logical_size =
        {
          .width = MLN_TEST_HOST_TARGET_SIZE,
          .height = MLN_TEST_HOST_TARGET_SIZE,
        },
      .physical_width = MLN_TEST_HOST_TARGET_SIZE,
      .physical_height = MLN_TEST_HOST_TARGET_SIZE,
      .textures = &entry,
      .texture_count = 1,
    },
  };
  return mln_test_set_target(
    fixture->map, &replacement, completion, MLN_TEST_DIAGNOSTIC
  );
#else
  (void)fixture;
  (void)texture;
  (void)completion;
  return MLN_STATUS_UNSUPPORTED;
#endif
}

static void refused_retargets_leave_the_old_target_rendering(void) {
  for (size_t index = 0; index < sizeof(refusal_rows) / sizeof(refusal_rows[0]);
       index += 1) {
    const refusal_row* row = &refusal_rows[index];
    retarget_map map = {0};
    open_map(row->session, &map);
    const mln_test_render_fixture* fixture = &map.fixture;
    TEST_ASSERT_EQUAL_UINT32_MESSAGE(
      MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture), row->label
    );

    replacement made = make_replacement(row, fixture);
    mln_test_rpc completion = mln_test_rpc_open();
    const mln_status submitted =
      made.metal_texture != NULL
        ? submit_metal_texture(fixture, made.metal_texture, &completion)
      : made.surface != NULL ? mln_test_render_fixture_set_surface(
                                 fixture, made.surface, &completion
                               )
                             : mln_test_render_fixture_set_textures(
                                 fixture, &made.texture, 1, &completion
                               );
    TEST_ASSERT_EQUAL_INT_MESSAGE(row->submission, submitted, row->label);
    if (submitted == MLN_STATUS_OK) {
      TEST_ASSERT_EQUAL_INT_MESSAGE(
        row->completion, mln_test_render_rpc_wait(fixture, &completion),
        row->label
      );
      mln_test_rpc_expect(&completion, row->completion, row->diagnostic);
    } else {
      const char* diagnostic = mln_test_last_error();
      TEST_ASSERT_NOT_NULL_MESSAGE(
        strstr(diagnostic, row->diagnostic), diagnostic
      );
    }
    mln_test_rpc_close(&completion);

    expect_old_target_rendering(row, &map);
    tear_down_map(&map);
    release_replacement(&made);
  }
}

static void release_target(
  const mln_test_render_fixture* fixture, bool borrowed
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_release_target(
    &rpc.client, fixture->map, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(fixture, &rpc));
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_msg_option_gpu_sync sync;
  TEST_ASSERT_TRUE(mln_wire_read_option_gpu_sync(&reader, &sync));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  TEST_ASSERT_EQUAL_INT(borrowed, sync.present);
  if (sync.present) {
    mln_msg_render_capabilities caps;
    MLN_TEST_OK(mln_test_render_capabilities(fixture->map, &caps, NULL));
    TEST_ASSERT_EQUAL_UINT32(caps.producer_sync_kind, sync.value.kind);
  }
  mln_test_rpc_close(&rpc);
}

// The snapshot reports the session without a target from the release until
// the next target.
static void a_released_target_can_be_destroyed_before_the_next(
  enum target_kind kind
) {
  retarget_map map = {0};
  open_map(kind, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_graphics* graphics = mln_test_render_fixture_graphics(fixture);

  // A target that the case owns, so that it can destroy it.
  mln_test_graphics_texture* texture = NULL;
  mln_test_render_surface* surface = NULL;
  mln_test_rpc completion = mln_test_rpc_open();
  if (kind == TARGET_SURFACE) {
    surface = mln_test_render_surface_create(fixture);
    TEST_ASSERT_NOT_NULL_MESSAGE(surface, mln_test_graphics_last_error());
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_surface(fixture, surface, &completion),
      mln_test_last_error()
    );
  } else {
    texture = mln_test_graphics_texture_create(
      graphics, MLN_TEST_HOST_TARGET_SIZE, MLN_TEST_HOST_TARGET_SIZE
    );
    TEST_ASSERT_NOT_NULL_MESSAGE(texture, mln_test_graphics_last_error());
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_textures(fixture, &texture, 1, &completion),
      mln_test_last_error()
    );
  }
  finish(
    fixture, &completion, kind == TARGET_BORROWED, "the first replacement"
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );

  TEST_ASSERT_TRUE(has_target(fixture));
  release_target(fixture, kind == TARGET_BORROWED);
  TEST_ASSERT_FALSE(has_target(fixture));
  mln_test_render_surface_destroy(fixture, surface);
  mln_test_graphics_texture_destroy(texture);
  restore_fixture_context(fixture);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, render_frame(fixture)
  );

  completion = mln_test_rpc_open();
  mln_test_graphics_texture* next_texture = NULL;
  if (kind == TARGET_SURFACE) {
    mln_test_render_surface* next =
      mln_test_render_fixture_new_surface(fixture);
    TEST_ASSERT_NOT_NULL_MESSAGE(next, mln_test_graphics_last_error());
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_surface(fixture, next, &completion),
      mln_test_last_error()
    );
  } else {
    next_texture = mln_test_render_fixture_new_texture(fixture);
    TEST_ASSERT_NOT_NULL_MESSAGE(next_texture, mln_test_graphics_last_error());
    restore_fixture_context(fixture);
    MLN_TEST_OK_MESSAGE(
      mln_test_render_fixture_set_textures(
        fixture, &next_texture, 1, &completion
      ),
      mln_test_last_error()
    );
  }
  finish(fixture, &completion, kind == TARGET_BORROWED, "the next target");
  TEST_ASSERT_TRUE(has_target(fixture));
  paint_background_blue(map.map);
  MLN_TEST_OK(mln_test_map_fence(map.map));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  if (next_texture != NULL) {
    expect_texture_color(fixture, next_texture, blue, "the next texture");
  }
  tear_down_map(&map);
}

static void a_released_texture_can_be_destroyed_before_the_next(void) {
  a_released_target_can_be_destroyed_before_the_next(TARGET_BORROWED);
}

static void a_released_surface_can_be_destroyed_before_the_next(void) {
  a_released_target_can_be_destroyed_before_the_next(TARGET_SURFACE);
}

static const char center_point_style_json[] =
  "{\"version\":8,\"sources\":{\"point\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"Feature\",\"properties\":{},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,0]}}}},"
  "\"layers\":[{\"id\":\"circle\",\"type\":\"circle\",\"source\":\"point\","
  "\"paint\":{\"circle-radius\":4}}]}";

static bool renders_one_feature(void* context) {
  const mln_test_feature_list list = mln_test_style_query_rendered(context);
  return list.status == MLN_STATUS_OK && list.count == 1;
}

static void a_released_target_keeps_the_renderer(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(center_point_style_json)
  );
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_render_fixture_create_surface(map, &fixture),
    mln_test_graphics_last_error()
  );
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, renders_one_feature, (void*)&fixture, "the point to render"
  ));

  release_target(&fixture, false);
  const mln_test_feature_list list = mln_test_style_query_rendered(&fixture);
  TEST_ASSERT_EQUAL_INT(MLN_STATUS_OK, list.status);
  TEST_ASSERT_EQUAL_size_t(1, list.count);

  const mln_logical_size size = {
    .width = MLN_TEST_HOST_TARGET_SIZE / 2,
    .height = MLN_TEST_HOST_TARGET_SIZE / 2,
  };
  MLN_TEST_OK(
    mln_test_render_resize(&fixture, mln_test_render_extent(fixture.map, size))
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, render_frame(&fixture)
  );

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_release_finishes_a_waiting_demand(void) {
  retarget_map map = {0};
  open_map(TARGET_BORROWED, &map);
  const mln_test_render_fixture* fixture = &map.fixture;
  mln_test_render_until_idle(map.runtime, map.map, fixture);

  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = 4000;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  // The fence runs after the driver evaluated the demand, which then waits.
  mln_test_render_fence(fixture);

  release_target(fixture, true);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT64(demand.token, result.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, result.disposition
  );
  tear_down_map(&map);
}

// An offscreen session renders into a texture of its own, so it takes no
// target and releases none, and keeps rendering into its own.
static void an_offscreen_session_refuses_targets(void) {
  retarget_map offscreen = {0};
  open_map(TARGET_OFFSCREEN, &offscreen);
  const mln_test_render_fixture* fixture = &offscreen.fixture;
  // A ring on another map makes the texture that the replacement names.
  mln_map ring_map = mln_test_create_map(offscreen.runtime);
  mln_test_render_fixture ring = {0};
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_render_fixture_create_borrowed_ring(
      ring_map, &ring, 1, MLN_TEST_PRESET_DRIVER
    ),
    mln_test_graphics_last_error()
  );
  mln_test_graphics_texture* texture =
    mln_test_render_fixture_new_texture(&ring);
  TEST_ASSERT_NOT_NULL_MESSAGE(texture, mln_test_graphics_last_error());
  mln_test_rpc refused = mln_test_rpc_open();
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_UNSUPPORTED,
    mln_test_render_fixture_set_textures(fixture, &texture, 1, &refused)
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(mln_test_last_error(), "offscreen session"), mln_test_last_error()
  );
  mln_test_rpc_close(&refused);
  mln_test_render_fixture_destroy(&ring);
  mln_test_destroy_map(ring_map);

  MLN_TEST_STATUS(
    MLN_STATUS_UNSUPPORTED, mln_test_render_run(fixture, mln_rpc_release_target)
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(mln_test_last_error(), "offscreen session"), mln_test_last_error()
  );

  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  expect_offscreen_color(fixture, red, "the offscreen session's own texture");
  tear_down_map(&offscreen);
}

static void releases_that_a_ring_refuses(void) {
  retarget_map map = {0};
  open_borrowed_ring(&map, MLN_TEST_PRESET_DRIVER);
  const mln_test_render_fixture* fixture = &map.fixture;
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  mln_acquired_frame held = MLN_HANDLE_NULL;
  MLN_TEST_OK(acquire(fixture, &held));
  MLN_TEST_STATUS(
    MLN_STATUS_INVALID_STATE,
    mln_test_render_run(fixture, mln_rpc_release_target)
  );
  release(&held);

  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, render_frame(fixture)
  );
  release_target(fixture, true);
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  MLN_TEST_OK(acquire(fixture, &frame));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, frame);
  tear_down_map(&map);
}

MLN_TEST_GROUP {
  RUN_TEST(a_borrowed_texture_retarget_renders_into_the_new_texture);
  RUN_TEST(a_borrowed_retarget_is_refused_while_a_frame_is_acquired);
  RUN_TEST(a_borrowed_retarget_returns_quarantined_slots_to_service);
  RUN_TEST(frames_published_before_a_retarget_cannot_be_acquired);
  RUN_TEST(a_borrowed_retarget_renders_a_waiting_demand);
  RUN_TEST(a_retarget_to_the_current_target_renders_nothing);
  RUN_TEST(a_borrowed_retarget_sizes_the_map);
  RUN_TEST(a_surface_retarget_sizes_the_map);
  RUN_TEST(refused_retargets_leave_the_old_target_rendering);
  RUN_TEST(a_released_texture_can_be_destroyed_before_the_next);
  RUN_TEST(a_released_surface_can_be_destroyed_before_the_next);
  RUN_TEST(a_released_target_keeps_the_renderer);
  RUN_TEST(a_release_finishes_a_waiting_demand);
  RUN_TEST(an_offscreen_session_refuses_targets);
  RUN_TEST(releases_that_a_ring_refuses);
}
