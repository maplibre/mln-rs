// Display-driven requests and host-driven frames share the same result stream.

#if defined(__APPLE__)
#include <TargetConditionals.h>
#endif

#include "support/frames.h"
#include "support/test_support.h"

#if (defined(__APPLE__) && !TARGET_OS_VISION) || defined(__ANDROID__) || \
  defined(__OHOS__)
#define HAS_DISPLAY_SOURCE 1
#endif

static mln_status pace(mln_map map, mln_msg_frame_pacing pacing) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_set_frame_pacing(&client, map, pacing, MLN_TEST_DIAGNOSTIC);
  mln_rpc_close(&client);
  return status;
}

static const mln_msg_frame_pacing display = {.kind = MLN_FRAME_PACING_DISPLAY};
static const mln_msg_frame_pacing off = {.kind = MLN_FRAME_PACING_OFF};

static void with_session(void (*body)(mln_map session)) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  body(fixture.map);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

#define SESSION_CASE(name)                              \
  static void name##_body(mln_map session);             \
  static void name(void) { with_session(name##_body); } \
  static void name##_body(mln_map session)

// Options are checked before the library looks for a display.
SESSION_CASE(invalid_frame_pacing_options_are_refused) {
  mln_msg_frame_pacing limited = display;
  limited.data.display_value = (mln_msg_option_u32){true, 0};
  MLN_TEST_INVALID(pace(session, limited));
  const mln_msg_frame_pacing wrong = {
    .kind = MLN_FRAME_PACING_PACER, .data.pacer_value = session
  };
  MLN_TEST_INVALID(pace(session, wrong));
}

SESSION_CASE(stopping_an_unpaced_session_is_allowed) {
  MLN_TEST_OK(pace(session, off));
}

// The token of paced frames' results is the library's own.
SESSION_CASE(a_demand_cannot_use_the_paced_token) {
  mln_msg_frame_demand demand = {0};
  demand.token = MLN_FRAME_DEMAND_TOKEN_PACED;
  MLN_TEST_INVALID(mln_test_demand_frame(session, demand, NULL));
}

#if !defined(__APPLE__)
static void a_view_needs_an_apple_platform(void) {
  int view = 0;
  mln_frame_pacer pacer = 0;
  MLN_TEST_STATUS(
    MLN_STATUS_UNSUPPORTED,
    mln_apple_frame_pacer_create(&view, 0, &pacer, MLN_TEST_DIAGNOSTIC)
  );
}
#endif

#if defined(HAS_DISPLAY_SOURCE)
// Returns the render update generation that shows the change.
static uint64_t move_camera(mln_map map, double zoom) {
  mln_msg_camera_update update = {0};
  update.camera.zoom.present = true;
  update.camera.zoom.value = zoom;
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  const uint64_t generation = rpc.reply.render_update_generation;
  mln_test_rpc_close(&rpc);
  return generation;
}

// An update under each setting reaches a frame without an explicit demand.
static void expect_paced_frames(mln_msg_frame_pacing initial) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(pace(map, initial));
  mln_test_render_wait_for_update(&fixture, move_camera(map, 2.0));
  MLN_TEST_OK(pace(map, display));
  mln_test_render_wait_for_update(&fixture, move_camera(map, 3.0));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_paced_session_draws_each_change_without_a_demand(void) {
  expect_paced_frames(display);
}

static void a_paced_session_follows_a_new_frame_rate_limit(void) {
  mln_msg_frame_pacing limited = display;
  limited.data.display_value = (mln_msg_option_u32){true, 30};
  expect_paced_frames(limited);
}
#else
SESSION_CASE(a_platform_without_a_display_source_has_no_frame_pacing) {
  MLN_TEST_STATUS(MLN_STATUS_UNSUPPORTED, pace(session, display));
}
#endif

static void a_session_with_a_redraw_wake_takes_no_frame_pacing(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_render_attach_options options = {
    .size = sizeof(mln_render_attach_options)
  };
  options.redraw_wake = mln_test_pulse_wake();
  mln_test_rpc attach = mln_test_rpc_open();
  mln_test_render_fixture fixture = {0};
  MLN_TEST_OK(
    mln_test_render_fixture_start_attach(map, &options, &attach, &fixture)
  );
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &attach));
  mln_test_rpc_close(&attach);

  MLN_TEST_INVALID_STATE(pace(fixture.map, off));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(invalid_frame_pacing_options_are_refused);
  RUN_TEST(stopping_an_unpaced_session_is_allowed);
  RUN_TEST(a_demand_cannot_use_the_paced_token);
#if !defined(__APPLE__)
  RUN_TEST(a_view_needs_an_apple_platform);
#endif
#if defined(HAS_DISPLAY_SOURCE)
  RUN_TEST(a_paced_session_draws_each_change_without_a_demand);
  RUN_TEST(a_paced_session_follows_a_new_frame_rate_limit);
#else
  RUN_TEST(a_platform_without_a_display_source_has_no_frame_pacing);
#endif
  RUN_TEST(a_session_with_a_redraw_wake_takes_no_frame_pacing);
}
