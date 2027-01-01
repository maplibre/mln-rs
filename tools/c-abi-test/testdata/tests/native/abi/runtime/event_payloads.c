// Runtime event tags, source handles, messages and payload fields.

#include "support/frames.h"
#include "support/map.h"
#include "support/resources.h"
#include "support/style.h"
#include "support/test_support.h"

// A GeoJSON point under a circle and an icon whose image the style never
// provides, so rendering it to idle reports tile work and a missing image
// without a sprite, glyphs, or any request.
static const char render_style_json[] =
  "{\"version\":8,\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
  "\"coordinates\":[0,0]},\"properties\":{}}}},"
  "\"layers\":[{\"id\":\"bg\",\"type\":\"background\","
  "\"paint\":{\"background-color\":\"#000000\"}},"
  "{\"id\":\"dot\",\"type\":\"circle\",\"source\":\"points\"},"
  "{\"id\":\"icon\",\"type\":\"symbol\",\"source\":\"points\","
  "\"layout\":{\"icon-image\":\"missing-icon\"}}]}";

static const char missing_image_id[] = "missing-icon";
static const char geojson_source_id[] = "points";
static const char offline_style_url[] = "test://offline/style.json";
static const char denied_message[] = "the test provider serves nothing";

// A GeoJSON source whose data only the resource provider can answer.
static const char remote_source_style_json[] =
  "{\"version\":8,\"sources\":{\"remote\":{\"type\":\"geojson\",\"data\":"
  "\"test://missing.geojson\"}},\"layers\":[{\"id\":\"dots\",\"type\":"
  "\"circle\",\"source\":\"remote\"}]}";

// A vector source described by TileJSON that only the provider serves.
static const char tilejson_source_id[] = "described";
static const char tilejson_url[] = "test://tiles.json";
static const char tilejson_style_json[] =
  "{\"version\":8,\"sources\":{\"described\":{\"type\":\"vector\","
  "\"url\":\"test://tiles.json\"}},\"layers\":[]}";
static const char tilejson[] =
  "{\"tilejson\":\"2.2.0\",\"tiles\":[\"test://tiles/{z}/{x}/{y}.pbf\"],"
  "\"attribution\":\"Served tiles\"}";

static const char unrouted_message[] =
  "the test provider has no route for this URL";

// Two sprites and two font stacks: the provider serves one of each and has no
// route for the other. Each symbol layer requests its font stack's first glyph
// range.
static const char resource_style_json[] =
  "{\"version\":8,"
  "\"sprite\":[{\"id\":\"good\",\"url\":\"test://sprites/good\"},"
  "{\"id\":\"bad\",\"url\":\"test://sprites/bad\"}],"
  "\"glyphs\":\"test://fonts/{fontstack}/{range}.pbf\","
  "\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
  "\"coordinates\":[0,0]},\"properties\":{}}}},"
  "\"layers\":[{\"id\":\"good\",\"type\":\"symbol\",\"source\":\"points\","
  "\"layout\":{\"text-field\":\"A\",\"text-font\":[\"GoodFont\"]}},"
  "{\"id\":\"bad\",\"type\":\"symbol\",\"source\":\"points\","
  "\"layout\":{\"text-field\":\"A\","
  "\"text-font\":[\"BadFont\",\"Fallback\"]}}]}";

static const char good_sprite_json[] = "{}";

// A transparent 1x1 RGBA PNG.
static const uint8_t good_sprite_png[] = {
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
  0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
  0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00,
  0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x02, 0x00,
  0x00, 0x05, 0x00, 0x01, 0x7a, 0x5e, 0xab, 0x3f, 0x00, 0x00, 0x00, 0x00,
  0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
};

static const mln_test_provided_resource sprite_and_glyph_resources[] = {
  {.url = "test://sprites/good.json",
   .response =
     {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)good_sprite_json,
       .body.size = sizeof(good_sprite_json) - 1,
     }},
  {.url = "test://sprites/good.png",
   .response =
     {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = good_sprite_png,
       .body.size = sizeof(good_sprite_png),
     }},
  {.url = "test://fonts/GoodFont/0-255.pbf",
   .response = {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NO_CONTENT}},
};

typedef struct recorded_event {
  mln_view_runtime_event event;
  char message[128];
  // Copies of the payload's text, which the event borrows only until the
  // drain releases its batch: a font stack's first names, a sprite's ID and
  // URL, or an image or source ID. The payload's own views are not read after
  // the drain.
  char strings[2][64];
  size_t string_count;
} recorded_event;

// The first events of each type a scenario drained, in queue order. Rendering
// repeats a few types once per frame, so the log keeps a bounded sample of
// each and counts the rest.
#define MLN_TEST_EVENTS_KEPT_PER_TYPE 32U

typedef struct event_log {
  recorded_event events[1024];
  size_t count;
  size_t seen_per_type[64];
  bool overflowed;
  bool drain_failed;
} event_log;

static event_log scenario_log;

static void copy_view(char* out, size_t capacity, mln_buffer_view view) {
  const size_t length = view.size < capacity - 1 ? view.size : capacity - 1;
  if (length != 0) memcpy(out, view.data, length);
  out[length] = '\0';
}

static const mln_view_glyphs* glyph_payload(
  const mln_view_event_kind* payload
) {
  switch (payload->kind) {
    case MLN_EVENT_KIND_MAP_GLYPHS_REQUESTED:
      return &payload->data.map_glyphs_requested_value;
    case MLN_EVENT_KIND_MAP_GLYPHS_LOADED:
      return &payload->data.map_glyphs_loaded_value;
    case MLN_EVENT_KIND_MAP_GLYPHS_ERROR:
      return &payload->data.map_glyphs_error_value;
    default:
      return NULL;
  }
}

static void record_payload_text(
  recorded_event* record, const mln_view_runtime_event* event
) {
  record->string_count = 0;
  const mln_view_event_kind* payload = &event->payload;
  const mln_view_glyphs* glyphs = glyph_payload(payload);
  if (glyphs) {
    mln_wire_sequence names = glyphs->font_stack;
    record->string_count = names.count;
    for (size_t i = 0; i < names.count && i < 2; ++i) {
      mln_buffer_view name;
      TEST_ASSERT_TRUE(mln_wire_read_string(&names.items, &name));
      copy_view(record->strings[i], sizeof(record->strings[i]), name);
    }
    return;
  }
  const mln_msg_sprite* sprite = NULL;
  mln_buffer_view id = {0};
  switch (payload->kind) {
    case MLN_EVENT_KIND_MAP_SPRITE_REQUESTED:
      sprite = &payload->data.map_sprite_requested_value;
      break;
    case MLN_EVENT_KIND_MAP_SPRITE_LOADED:
      sprite = &payload->data.map_sprite_loaded_value;
      break;
    case MLN_EVENT_KIND_MAP_SPRITE_ERROR:
      sprite = &payload->data.map_sprite_error_value;
      break;
    case MLN_EVENT_KIND_MAP_STYLE_IMAGE_MISSING:
      id = payload->data.map_style_image_missing_value;
      break;
    case MLN_EVENT_KIND_MAP_TILE_ACTION:
      id = payload->data.map_tile_action_value.source_id;
      break;
    case MLN_EVENT_KIND_MAP_SOURCE_CHANGED:
      id = payload->data.map_source_changed_value;
      break;
    default:
      return;
  }
  record->string_count = sprite ? 2 : 1;
  copy_view(
    record->strings[0], sizeof(record->strings[0]), sprite ? sprite->id : id
  );
  if (sprite)
    copy_view(record->strings[1], sizeof(record->strings[1]), sprite->url);
}

static void log_reset(event_log* log) {
  log->count = 0;
  memset(log->seen_per_type, 0, sizeof(log->seen_per_type));
  log->overflowed = false;
  log->drain_failed = false;
}

static void log_event(const mln_view_runtime_event* event, void* context) {
  event_log* log = context;
  if (log->overflowed) return;
  const size_t type_slot = event->payload.kind % 64U;
  log->seen_per_type[type_slot] += 1;
  if (log->seen_per_type[type_slot] > MLN_TEST_EVENTS_KEPT_PER_TYPE) {
    return;
  }
  if (log->count == sizeof(log->events) / sizeof(*log->events)) {
    log->overflowed = true;
    return;
  }
  recorded_event* record = &log->events[log->count];
  log->count += 1;
  record->event = *event;
  copy_view(record->message, sizeof(record->message), event->message);
  record_payload_text(record, event);
}

// Drains without asserting, so a wait predicate may call it; the log records a
// failure for the next assertion to report.
static void log_drain_quietly(mln_runtime runtime, event_log* log) {
  if (mln_test_dispatch_events(runtime, log_event, log) != MLN_STATUS_OK) {
    log->drain_failed = true;
  }
}

static void log_drain(mln_runtime runtime, event_log* log) {
  log_drain_quietly(runtime, log);
  TEST_ASSERT_FALSE_MESSAGE(log->drain_failed, "a drain failed");
  TEST_ASSERT_FALSE_MESSAGE(
    log->overflowed, "a scenario queued more events than the log holds"
  );
}

static const recorded_event* log_find(
  const event_log* log, uint32_t type, uint64_t source
) {
  for (size_t index = 0; index < log->count; index += 1) {
    const mln_view_runtime_event* event = &log->events[index].event;
    if (event->payload.kind == type && event->source == source) {
      return &log->events[index];
    }
  }
  return NULL;
}

static bool log_contains(const event_log* log, uint32_t type, uint64_t source) {
  return log_find(log, type, source) != NULL;
}

typedef enum scenario {
  SCENARIO_CAMERA,
  SCENARIO_NOTCH,
  SCENARIO_RENDER,
  SCENARIO_STILL_IMAGE_FAILURE,
  SCENARIO_OFFLINE,
  SCENARIO_SOURCE_DESCRIPTION,
  SCENARIO_SPRITES_AND_GLYPHS,
  // No local input reaches the event; the row's reason says why.
  SCENARIO_UNREACHABLE,
} scenario;

typedef struct scenario_context {
  mln_runtime runtime;
  mln_map map;
  int64_t region_id;
} scenario_context;

typedef enum message_rule {
  MESSAGE_NONE,
  MESSAGE_TEXT,
} message_rule;

typedef struct payload_row {
  uint32_t type;
  scenario scenario;
  uint32_t source_type;
  message_rule message;
  // The exact message, or null to accept any nonempty one.
  const char* expected_message;
  // Checks the active member's fields, or null when it has none.
  void (*check)(const recorded_event* record, const scenario_context* context);
  const char* unreachable_reason;
} payload_row;

static void check_render_frame(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const mln_msg_render_frame* frame =
    &record->event.payload.data.map_render_frame_finished_value;
  TEST_ASSERT_TRUE(
    frame->mode == MLN_FRAME_MODE_PARTIAL || frame->mode == MLN_FRAME_MODE_FULL
  );
}

static void check_camera_notch(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const mln_msg_camera_notch notch =
    record->event.payload.data.map_camera_notch_value;
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_AXIS_ZOOM, notch.axis);
  TEST_ASSERT_EQUAL_DOUBLE(0.5, notch.value);
  TEST_ASSERT_EQUAL_UINT32(7, notch.kind);
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_NOTCH_SOURCE_ACTIVE, notch.source);
}

static void check_camera_motion(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const mln_msg_camera_motion motion =
    record->event.payload.kind == MLN_EVENT_KIND_MAP_CAMERA_IS_CHANGING
      ? record->event.payload.data.map_camera_is_changing_value
      : record->event.payload.data.map_camera_motion_changed_value;
  if (record->event.payload.kind == MLN_EVENT_KIND_MAP_CAMERA_IS_CHANGING) {
    TEST_ASSERT_TRUE(motion.transition_in_progress);
  }
  TEST_ASSERT_FALSE(motion.gesture_in_progress);
}

static void check_camera_change(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const mln_msg_camera_change change =
    record->event.payload.kind == MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE
      ? record->event.payload.data.map_camera_will_change_value
      : record->event.payload.data.map_camera_did_change_value;
  TEST_ASSERT_TRUE(
    change.mode == MLN_CAMERA_CHANGE_MODE_IMMEDIATE ||
    change.mode == MLN_CAMERA_CHANGE_MODE_ANIMATED
  );
  // The scenario's changes are commands, which report no parts.
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_CHANGE_SOURCE_COMMAND, change.source);
  TEST_ASSERT_FALSE(
    change.pan || change.zoom || change.bearing || change.pitch
  );
  TEST_ASSERT_FALSE(change.gesture_in_progress);
}

// The scenario's only failed load is a style JSON that doesn't parse.
static void check_loading_failed(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  TEST_ASSERT_EQUAL_UINT32(
    MLN_MAP_LOAD_ERROR_STYLE_PARSE,
    record->event.payload.data.map_loading_failed_value
  );
}

static void check_style_image(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  TEST_ASSERT_EQUAL_size_t(1, record->string_count);
  TEST_ASSERT_EQUAL_STRING(missing_image_id, record->strings[0]);
}

static void check_source_changed(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  TEST_ASSERT_EQUAL_size_t(1, record->string_count);
  TEST_ASSERT_EQUAL_STRING(tilejson_source_id, record->strings[0]);
}

static void check_tile_action(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  TEST_ASSERT_EQUAL_size_t(1, record->string_count);
  TEST_ASSERT_EQUAL_STRING(geojson_source_id, record->strings[0]);
  const mln_msg_tile_action* action =
    &record->event.payload.data.map_tile_action_value;
  TEST_ASSERT_LESS_OR_EQUAL_UINT32(
    MLN_TILE_OPERATION_CANCELLED, action->operation
  );
  const mln_msg_wire_tile_id* tile = &action->tile_id;
  TEST_ASSERT_LESS_OR_EQUAL_UINT32(tile->overscaled_z, tile->canonical_z);
  TEST_ASSERT_LESS_THAN_UINT32(32, tile->canonical_z);
  TEST_ASSERT_LESS_THAN_UINT64(
    UINT64_C(1) << tile->canonical_z, tile->canonical_x
  );
  TEST_ASSERT_LESS_THAN_UINT64(
    UINT64_C(1) << tile->canonical_z, tile->canonical_y
  );
}

static void check_offline_status(
  const recorded_event* record, const scenario_context* context
) {
  const mln_msg_region_progress* status =
    &record->event.payload.data.offline_region_status_changed_value;
  TEST_ASSERT_EQUAL_INT64(context->region_id, status->region_id);
  TEST_ASSERT_LESS_OR_EQUAL_UINT32(
    MLN_DOWNLOAD_STATE_ACTIVE, status->status.download_state
  );
}

static void check_offline_response_error(
  const recorded_event* record, const scenario_context* context
) {
  const mln_msg_region_error* error =
    &record->event.payload.data.offline_region_response_error_value;
  TEST_ASSERT_EQUAL_INT64(context->region_id, error->region_id);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_FAILURE_NOT_FOUND, error->reason);
}

// GoodFont's range loads and the stack of BadFont and Fallback fails; both
// request the range that holds "A".
static void check_glyphs(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const mln_view_glyphs* glyphs = glyph_payload(&record->event.payload);
  TEST_ASSERT_EQUAL_UINT32(0, glyphs->first);
  TEST_ASSERT_EQUAL_UINT32(255, glyphs->last);
  TEST_ASSERT_FALSE(glyphs->font_face);
  const bool good = strcmp(record->strings[0], "GoodFont") == 0;
  if (record->event.payload.kind == MLN_EVENT_KIND_MAP_GLYPHS_LOADED) {
    TEST_ASSERT_TRUE(good);
  } else if (record->event.payload.kind == MLN_EVENT_KIND_MAP_GLYPHS_ERROR) {
    TEST_ASSERT_FALSE(good);
  }
  if (good) {
    TEST_ASSERT_EQUAL_size_t(1, record->string_count);
  } else {
    TEST_ASSERT_EQUAL_size_t(2, record->string_count);
    TEST_ASSERT_EQUAL_STRING("BadFont", record->strings[0]);
    TEST_ASSERT_EQUAL_STRING("Fallback", record->strings[1]);
  }
}

static void check_sprite(
  const recorded_event* record, const scenario_context* context
) {
  (void)context;
  const bool good = strcmp(record->strings[0], "good") == 0;
  if (record->event.payload.kind == MLN_EVENT_KIND_MAP_SPRITE_LOADED) {
    TEST_ASSERT_TRUE(good);
  } else if (record->event.payload.kind == MLN_EVENT_KIND_MAP_SPRITE_ERROR) {
    TEST_ASSERT_FALSE(good);
  }
  if (!good) {
    TEST_ASSERT_EQUAL_STRING("bad", record->strings[0]);
  }
  TEST_ASSERT_EQUAL_STRING(
    good ? "test://sprites/good" : "test://sprites/bad", record->strings[1]
  );
}

enum { MAP, RUNTIME };

static const payload_row payload_rows[] = {
  {MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE, SCENARIO_CAMERA, MAP,
   .check = check_camera_change},
  {MLN_EVENT_KIND_MAP_CAMERA_IS_CHANGING, SCENARIO_RENDER, MAP,
   .check = check_camera_motion},
  {MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE, SCENARIO_CAMERA, MAP,
   .check = check_camera_change},
  {MLN_EVENT_KIND_MAP_CAMERA_NOTCH, SCENARIO_NOTCH, MAP,
   .check = check_camera_notch},
  {MLN_EVENT_KIND_MAP_CAMERA_MOTION_CHANGED, SCENARIO_CAMERA, MAP,
   .check = check_camera_motion},
  {MLN_EVENT_KIND_MAP_STYLE_LOADED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_LOADING_STARTED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_LOADING_FINISHED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_LOADING_FAILED, SCENARIO_STILL_IMAGE_FAILURE, MAP,
   .message = MESSAGE_TEXT, .check = check_loading_failed},
  {MLN_EVENT_KIND_MAP_IDLE, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_RENDER_ERROR, SCENARIO_UNREACHABLE, MAP,
   .message = MESSAGE_TEXT,
   .unreachable_reason =
     "MapLibre reports a render error only when a frame throws, and a render "
     "session only when it loses its target, which no valid style or target "
     "provokes"},
  {MLN_EVENT_KIND_MAP_RENDER_FRAME_STARTED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_RENDER_FRAME_FINISHED, SCENARIO_RENDER, MAP,
   .check = check_render_frame},
  {MLN_EVENT_KIND_MAP_RENDER_MAP_STARTED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_RENDER_MAP_FINISHED, SCENARIO_RENDER, MAP},
  {MLN_EVENT_KIND_MAP_STYLE_IMAGE_MISSING, SCENARIO_RENDER, MAP,
   .check = check_style_image},
  {MLN_EVENT_KIND_MAP_TILE_ACTION, SCENARIO_RENDER, MAP,
   .check = check_tile_action},
  {MLN_EVENT_KIND_MAP_SOURCE_CHANGED, SCENARIO_SOURCE_DESCRIPTION, MAP,
   .check = check_source_changed},
  {MLN_EVENT_KIND_OFFLINE_REGION_STATUS_CHANGED, SCENARIO_OFFLINE, RUNTIME,
   .check = check_offline_status},
  {MLN_EVENT_KIND_OFFLINE_REGION_RESPONSE_ERROR, SCENARIO_OFFLINE, RUNTIME,
   .message = MESSAGE_TEXT, .expected_message = denied_message,
   .check = check_offline_response_error},
  {MLN_EVENT_KIND_MAP_GLYPHS_REQUESTED, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .check = check_glyphs},
  {MLN_EVENT_KIND_MAP_GLYPHS_LOADED, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .check = check_glyphs},
  {MLN_EVENT_KIND_MAP_GLYPHS_ERROR, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .message = MESSAGE_TEXT, .expected_message = unrouted_message,
   .check = check_glyphs},
  {MLN_EVENT_KIND_MAP_SPRITE_REQUESTED, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .check = check_sprite},
  {MLN_EVENT_KIND_MAP_SPRITE_LOADED, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .check = check_sprite},
  {MLN_EVENT_KIND_MAP_SPRITE_ERROR, SCENARIO_SPRITES_AND_GLYPHS, MAP,
   .message = MESSAGE_TEXT, .expected_message = unrouted_message,
   .check = check_sprite},
};

static const size_t payload_row_count =
  sizeof(payload_rows) / sizeof(*payload_rows);

static void check_event_against_row(
  const payload_row* row, const recorded_event* record,
  const scenario_context* context
) {
  const mln_view_runtime_event* event = &record->event;
  if (row->message == MESSAGE_NONE) {
    TEST_ASSERT_EQUAL_UINT32(0, event->message.size);
  } else {
    TEST_ASSERT_GREATER_THAN_UINT32(0, event->message.size);
    if (row->expected_message != NULL) {
      TEST_ASSERT_EQUAL_STRING(row->expected_message, record->message);
    }
  }
  if (row->check != NULL) {
    row->check(record, context);
  }
}

// Checks every drained event of each row the scenario produces, and fails a
// row whose type the scenario never queued.
static void check_scenario_rows(
  scenario which, const event_log* log, const scenario_context* context
) {
  for (size_t row_index = 0; row_index < payload_row_count; row_index += 1) {
    const payload_row* row = &payload_rows[row_index];
    if (row->scenario != which) {
      continue;
    }
    const uint64_t source =
      row->source_type == MAP ? context->map : context->runtime;
    size_t matched = 0;
    for (size_t index = 0; index < log->count; index += 1) {
      const recorded_event* record = &log->events[index];
      if (
        record->event.payload.kind != row->type ||
        record->event.source != source
      ) {
        continue;
      }
      check_event_against_row(row, record, context);
      matched += 1;
    }
    char label[64];
    snprintf(label, sizeof(label), "event type %u never arrived", row->type);
    TEST_ASSERT_GREATER_THAN_size_t_MESSAGE(0, matched, label);
  }
}

static void every_event_type_has_one_payload_row(void) {
  size_t types = 0;
  for (uint32_t type = 0; type < 64; type += 1) {
    if ((MLN_EVENT_MASK_ALL & (UINT64_C(1) << type)) == 0) {
      continue;
    }
    types += 1;
    size_t rows = 0;
    for (size_t index = 0; index < payload_row_count; index += 1) {
      if (payload_rows[index].type + 1 != type) {
        continue;
      }
      rows += 1;
      TEST_ASSERT_EQUAL(
        payload_rows[index].scenario == SCENARIO_UNREACHABLE,
        payload_rows[index].unreachable_reason != NULL
      );
    }
    TEST_ASSERT_EQUAL_size_t(1, rows);
  }
  TEST_ASSERT_EQUAL_size_t(types, payload_row_count);
}

static void submit_camera(
  mln_map map, uint32_t mode, double zoom, bool animated, double duration_ms
) {
  mln_msg_camera_update update = {0};
  update.mode = mode;
  update.camera.zoom.present = true;
  update.camera.zoom.value = zoom;
  update.animation.duration_ms.present = animated;
  update.animation.duration_ms.value = duration_ms;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

// Reports the index of the event of `type` from `source` after `start`, or the
// log's count when there is none.
static size_t log_next(
  const event_log* log, size_t start, uint32_t type, uint64_t source
) {
  for (size_t index = start; index < log->count; index += 1) {
    if (
      log->events[index].event.payload.kind == type &&
      log->events[index].event.source == source
    ) {
      return index;
    }
  }
  return log->count;
}

static void a_zoom_delta_reports_a_map_notch_without_a_tick(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const mln_msg_axis_notch notch = {.spacing = 1, .offset = 0.5, .kind = 7};
  const mln_msg_map_settings options = {
    .notches = {true, {.zoom = {&notch, 1}}}
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));
  const mln_msg_handle_gesture delta = {
    .input = {
      .kind = MLN_GESTURE_INPUT_DELTA, .data.delta_value.motion.zoom = 1
    }
  };
  mln_view_gesture_result result;
  MLN_TEST_OK(
    mln_rpc_handle_gesture(&client, recognizer, delta, &result, NULL)
  );
  TEST_ASSERT_TRUE(result.handled);
  TEST_ASSERT_EQUAL_size_t(0, result.events.count);
  mln_rpc_close(&client);
  MLN_TEST_OK(mln_test_map_fence(map));
  const scenario_context context = {.runtime = runtime, .map = map};
  log_reset(&scenario_log);
  log_drain(runtime, &scenario_log);
  check_scenario_rows(SCENARIO_NOTCH, &scenario_log, &context);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void camera_events_carry_their_change_mode(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const scenario_context context = {.runtime = runtime, .map = map};
  mln_test_drain_all(runtime);
  event_log* log = &scenario_log;
  log_reset(log);

  submit_camera(map, MLN_CAMERA_MODE_JUMP, 2.0, 0, 0.0);
  log_drain(runtime, log);
  const recorded_event* jump_will =
    log_find(log, MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE, map);
  TEST_ASSERT_NOT_NULL(jump_will);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_CHANGE_MODE_IMMEDIATE,
    jump_will->event.payload.data.map_camera_will_change_value.mode
  );
  TEST_ASSERT_FALSE(jump_will->event.payload.data.map_camera_will_change_value
                      .gesture_in_progress);
  TEST_ASSERT_FALSE(jump_will->event.payload.data.map_camera_will_change_value
                      .transition_in_progress);
  const recorded_event* jump_did =
    log_find(log, MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE, map);
  TEST_ASSERT_NOT_NULL(jump_did);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_CHANGE_MODE_IMMEDIATE,
    jump_did->event.payload.data.map_camera_did_change_value.mode
  );
  TEST_ASSERT_FALSE(
    jump_did->event.payload.data.map_camera_did_change_value.gesture_in_progress
  );
  TEST_ASSERT_FALSE(jump_did->event.payload.data.map_camera_did_change_value
                      .transition_in_progress);

  const size_t ease_start = log->count;
  submit_camera(map, MLN_CAMERA_MODE_EASE, 6.0, true, 60000.0);
  log_drain(runtime, log);
  const size_t ease_will =
    log_next(log, ease_start, MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE, map);
  TEST_ASSERT_LESS_THAN_size_t(log->count, ease_will);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_CHANGE_MODE_ANIMATED,
    log->events[ease_will].event.payload.data.map_camera_will_change_value.mode
  );
  TEST_ASSERT_FALSE(
    log->events[ease_will]
      .event.payload.data.map_camera_will_change_value.gesture_in_progress
  );
  TEST_ASSERT_TRUE(
    log->events[ease_will]
      .event.payload.data.map_camera_will_change_value.transition_in_progress
  );
  const size_t ease_motion_start =
    log_next(log, ease_will, MLN_EVENT_KIND_MAP_CAMERA_MOTION_CHANGED, map);
  TEST_ASSERT_LESS_THAN_size_t(log->count, ease_motion_start);
  TEST_ASSERT_FALSE(
    log->events[ease_motion_start]
      .event.payload.data.map_camera_motion_changed_value.gesture_in_progress
  );
  TEST_ASSERT_TRUE(
    log->events[ease_motion_start]
      .event.payload.data.map_camera_motion_changed_value.transition_in_progress
  );
  // Stopping the animation ends it with an animated change.
  MLN_TEST_RPC_OK(mln_rpc_cancel_camera_transitions(
    &rpc.client, map, (mln_msg_option_u64){0}, rpc.mailbox, 1, NULL
  ));
  log_drain(runtime, log);
  const size_t ease_did =
    log_next(log, ease_will, MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE, map);
  TEST_ASSERT_LESS_THAN_size_t(log->count, ease_did);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_CHANGE_MODE_ANIMATED,
    log->events[ease_did].event.payload.data.map_camera_did_change_value.mode
  );
  TEST_ASSERT_FALSE(
    log->events[ease_did]
      .event.payload.data.map_camera_did_change_value.gesture_in_progress
  );
  TEST_ASSERT_FALSE(
    log->events[ease_did]
      .event.payload.data.map_camera_did_change_value.transition_in_progress
  );
  const size_t ease_motion_end =
    log_next(log, ease_did, MLN_EVENT_KIND_MAP_CAMERA_MOTION_CHANGED, map);
  TEST_ASSERT_LESS_THAN_size_t(log->count, ease_motion_end);
  TEST_ASSERT_FALSE(
    log->events[ease_motion_end]
      .event.payload.data.map_camera_motion_changed_value.gesture_in_progress
  );
  TEST_ASSERT_FALSE(
    log->events[ease_motion_end]
      .event.payload.data.map_camera_motion_changed_value.transition_in_progress
  );

  check_scenario_rows(SCENARIO_CAMERA, log, &context);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Drains the runtime's events too when `log` is set.
static void render_one_frame(
  const mln_test_render_fixture* fixture, mln_runtime runtime, event_log* log
) {
  mln_msg_frame_demand demand = {0};
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  mln_test_frame_batch* frames = mln_test_render_wait_for_results(fixture);
  mln_test_free_frames(frames);
  if (log != NULL) {
    log_drain(runtime, log);
  }
}

static void render_until_logged(
  const mln_test_render_fixture* fixture, mln_runtime runtime, event_log* log,
  uint32_t type, uint64_t source
) {
  const mln_test_deadline deadline = mln_test_deadline_default();
  mln_test_watchdog_note("rendering until an event type arrives");
  while (!log_contains(log, type, source)) {
    TEST_ASSERT_FALSE_MESSAGE(
      mln_test_deadline_passed(deadline), "the awaited event never arrived"
    );
    render_one_frame(fixture, runtime, log);
  }
  mln_test_watchdog_note(NULL);
}

static void rendering_a_style_to_idle_reports_its_lifecycle(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const scenario_context context = {.runtime = runtime, .map = map};
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_drain_all(runtime);
  event_log* log = &scenario_log;
  log_reset(log);

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(render_style_json), rpc.mailbox, 1,
    NULL
  ));
  render_until_logged(&fixture, runtime, log, MLN_EVENT_KIND_MAP_IDLE, map);

  submit_camera(map, MLN_CAMERA_MODE_EASE, 4.0, true, 60000.0);
  render_until_logged(
    &fixture, runtime, log, MLN_EVENT_KIND_MAP_CAMERA_IS_CHANGING, map
  );
  submit_camera(map, MLN_CAMERA_MODE_JUMP, 4.0, 0, 0.0);
  log_drain(runtime, log);

  int64_t frame_count = -1;
  for (size_t index = 0; index < log->count; index += 1) {
    const mln_view_runtime_event* event = &log->events[index].event;
    if (event->payload.kind == MLN_EVENT_KIND_MAP_RENDER_FRAME_FINISHED) {
      TEST_ASSERT_GREATER_THAN_INT64(
        frame_count,
        event->payload.data.map_render_frame_finished_value.stats.frame_count
      );
      frame_count =
        event->payload.data.map_render_frame_finished_value.stats.frame_count;
    }
  }
  TEST_ASSERT_GREATER_THAN_INT64(0, frame_count);
  check_scenario_rows(SCENARIO_RENDER, log, &context);

  // The style names no sprite, which MapLibre reports as one empty sprite.
  const recorded_event* sprite =
    log_find(log, MLN_EVENT_KIND_MAP_SPRITE_LOADED, map);
  TEST_ASSERT_NOT_NULL(sprite);
  TEST_ASSERT_EQUAL_STRING("", sprite->strings[0]);
  TEST_ASSERT_EQUAL_STRING("", sprite->strings[1]);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_map create_static_map(mln_runtime runtime, uint64_t event_mask) {
  mln_msg_create_map options = mln_test_map_options();
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  options.initial_extent.width = 64;
  options.initial_extent.height = 64;
  options.event_mask.present = true;
  options.event_mask.value = event_mask;
  return mln_test_create_map_with_options(runtime, &options);
}

static mln_status render_still_image(
  mln_test_render_fixture* fixture, mln_map map, char* out_diagnostic,
  size_t diagnostic_capacity
) {
  mln_test_rpc still = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_request_still_image(&still.client, map, still.mailbox, 1, NULL)
  );
  const mln_status status =
    mln_test_render_pending_still_image(fixture, &still);
  if (out_diagnostic != NULL) {
    snprintf(
      out_diagnostic, diagnostic_capacity, "%.*s",
      (int)still.reply.diagnostic.size,
      still.reply.diagnostic.size ? (const char*)still.reply.diagnostic.data
                                  : ""
    );
  }
  mln_test_rpc_close(&still);
  return status;
}

// Answers every request with a not-found error, so every resource the library
// asks for fails without reaching the network.
static void deny_every_request(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  const mln_msg_resource_request* request = mln_test_resource(notice, &handle);
  if (!request) return;
  (void)user_data;
  (void)request;
  const mln_test_response response = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
    .metadata.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_NOT_FOUND,
    .metadata.outcome.data.fail_value.message =
      mln_buffer_view_from_cstr(denied_message),
  };
  mln_test_request_answer(handle, &response);
}

static bool offline_events_logged(void* context) {
  scenario_context* scenario = context;
  log_drain_quietly(scenario->runtime, &scenario_log);
  return scenario_log.drain_failed || scenario_log.overflowed ||
         (log_contains(
            &scenario_log, MLN_EVENT_KIND_OFFLINE_REGION_RESPONSE_ERROR,
            scenario->runtime
          ) &&
          log_contains(
            &scenario_log, MLN_EVENT_KIND_OFFLINE_REGION_STATUS_CHANGED,
            scenario->runtime
          ));
}

static void failed_loads_report_their_text(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_serve(runtime, &host, deny_every_request, NULL);
  mln_map map = create_static_map(runtime, MLN_EVENT_MASK_ALL);
  const scenario_context context = {.runtime = runtime, .map = map};
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_drain_all(runtime);
  event_log* log = &scenario_log;
  log_reset(log);

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "",
    mln_rpc_set_style_json(
      &rpc.client, map, MLN_BUFFER_LITERAL("{"), rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(remote_source_style_json), rpc.mailbox,
    1, NULL
  ));
  char still_diagnostic[MLN_DIAGNOSTIC_MESSAGE_CAPACITY] = "";
  MLN_TEST_STATUS(
    MLN_STATUS_NATIVE_ERROR,
    render_still_image(
      &fixture, map, still_diagnostic, sizeof(still_diagnostic)
    )
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(still_diagnostic, denied_message), still_diagnostic
  );
  // The failed style command queued its loading-failed event before completing.
  log_drain(runtime, log);
  check_scenario_rows(SCENARIO_STILL_IMAGE_FAILURE, log, &context);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
}

static const char unparsable_style_url[] = "test://styles/unparsable.json";
static const char empty_style_url[] = "test://styles/empty.json";
static const char missing_style_url[] = "test://styles/missing.json";

static const mln_test_provided_resource failing_style_resources[] = {
  {.url = unparsable_style_url,
   .response =
     {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)"{",
       .body.size = 1,
     }},
  {.url = empty_style_url,
   .response = {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NO_CONTENT}},
};

// Loads `url`, which fails, and checks the kind that its loading-failed event
// names.
static void expect_style_url_failure(
  mln_runtime runtime, mln_map map, const char* url, uint32_t expected
) {
  log_reset(&scenario_log);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NATIVE_ERROR, "",
    mln_rpc_set_style_url(
      &rpc.client, map, mln_buffer_view_from_cstr(url), rpc.mailbox, 1, NULL
    )
  );
  log_drain(runtime, &scenario_log);
  const recorded_event* failed =
    log_find(&scenario_log, MLN_EVENT_KIND_MAP_LOADING_FAILED, map);
  TEST_ASSERT_NOT_NULL_MESSAGE(failed, url);
  TEST_ASSERT_EQUAL_UINT32_MESSAGE(
    expected, failed->event.payload.data.map_loading_failed_value, url
  );
  TEST_ASSERT_GREATER_THAN_UINT32(0, failed->event.message.size);
}

// A style that doesn't parse reports a parse error whether it came as JSON or
// from a URL. A style request that fails, or whose first response has no
// content, reports a load error.
static void a_failed_style_load_names_its_kind(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider* provider = mln_test_provider_create(
    failing_style_resources,
    sizeof(failing_style_resources) / sizeof(*failing_style_resources)
  );
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);
  mln_test_drain_all(runtime);

  expect_style_url_failure(
    runtime, map, unparsable_style_url, MLN_MAP_LOAD_ERROR_STYLE_PARSE
  );
  expect_style_url_failure(
    runtime, map, empty_style_url, MLN_MAP_LOAD_ERROR_STYLE_LOAD
  );
  expect_style_url_failure(
    runtime, map, missing_style_url, MLN_MAP_LOAD_ERROR_STYLE_LOAD
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// The render style, plus the source that only a TileJSON describes, so one
// render reports a missing image, tile actions, and a source change.
static const char id_style_json[] =
  "{\"version\":8,\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
  "\"coordinates\":[0,0]},\"properties\":{}}},"
  "\"described\":{\"type\":\"vector\",\"url\":\"test://tiles.json\"}},"
  "\"layers\":[{\"id\":\"dot\",\"type\":\"circle\",\"source\":\"points\"},"
  "{\"id\":\"icon\",\"type\":\"symbol\",\"source\":\"points\","
  "\"layout\":{\"icon-image\":\"missing-icon\"}}]}";

// What a callback-mode handler found, while the payload's views were lent.
typedef struct lent_ids {
  atomic_bool image_id;
  atomic_bool tile_source_id;
  atomic_bool changed_source_id;
} lent_ids;

static bool view_equals(mln_buffer_view view, const char* text) {
  return view.size == strlen(text) &&
         (view.size == 0 || memcmp(view.data, text, view.size) == 0);
}

static void find_lent_ids(
  const mln_view_runtime_event* event, void* user_data
) {
  lent_ids* found = user_data;
  switch (event->payload.kind) {
    case MLN_EVENT_KIND_MAP_STYLE_IMAGE_MISSING:
      if (
        view_equals(
          event->payload.data.map_style_image_missing_value, missing_image_id
        )
      )
        mln_test_flag_set(&found->image_id);
      break;
    case MLN_EVENT_KIND_MAP_TILE_ACTION:
      if (
        view_equals(
          event->payload.data.map_tile_action_value.source_id, geojson_source_id
        )
      )
        mln_test_flag_set(&found->tile_source_id);
      break;
    case MLN_EVENT_KIND_MAP_SOURCE_CHANGED:
      if (
        view_equals(
          event->payload.data.map_source_changed_value, tilejson_source_id
        )
      )
        mln_test_flag_set(&found->changed_source_id);
      break;
    default:
      break;
  }
}

static bool every_lent_id_found(const lent_ids* found) {
  return atomic_load(&found->image_id) && atomic_load(&found->tile_source_id) &&
         atomic_load(&found->changed_source_id);
}

static void the_mailbox_preserves_ids_in_event_payloads(void) {
  mln_runtime runtime = mln_test_create_runtime();
  static const mln_test_provided_resource resources[] = {
    {.url = tilejson_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)tilejson,
       .body.size = sizeof(tilejson) - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_test_provider_install(runtime, provider);
  static lent_ids found;
  atomic_store(&found.image_id, false);
  atomic_store(&found.tile_source_id, false);
  atomic_store(&found.changed_source_id, false);
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(id_style_json), rpc.mailbox, 1, NULL
  ));
  const mln_test_deadline deadline = mln_test_deadline_default();
  mln_test_watchdog_note("rendering until every payload ID arrives");
  while (!every_lent_id_found(&found)) {
    TEST_ASSERT_FALSE_MESSAGE(
      mln_test_deadline_passed(deadline), "a payload ID never arrived"
    );
    render_one_frame(&fixture, runtime, NULL);
    MLN_TEST_OK(mln_test_dispatch_events(runtime, find_lent_ids, &found));
  }
  mln_test_watchdog_note(NULL);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void an_observed_offline_download_reports_status_and_errors(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_host host;
  mln_test_serve(runtime, &host, deny_every_request, NULL);

  const mln_msg_region_definition definition = {
    .style_url = mln_buffer_view_from_cstr(offline_style_url),
    .min_zoom = 0.0,
    .max_zoom = 1.0,
    .pixel_ratio = 1.0F,
    .shape.kind = MLN_REGION_SHAPE_TILE_PYRAMID,
    .shape.data.tile_pyramid_value = {
      .southwest = {.latitude = 1.0, .longitude = 2.0},
      .northeast = {.latitude = 3.0, .longitude = 4.0},
    },
  };
  mln_test_rpc create = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_create_offline_region(
    &create.client, runtime, (mln_msg_create_region){.definition = definition},
    create.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&create);
  MLN_TEST_OK(create.reply.status);
  mln_wire_reader reader = {
    create.reply.message.data, create.reply.message.size
  };
  mln_msg_region info;
  TEST_ASSERT_TRUE(mln_wire_read_region(&reader, &info));
  mln_test_rpc_close(&create);
  scenario_context context = {.runtime = runtime, .region_id = info.id};
  mln_test_drain_all(runtime);
  log_reset(&scenario_log);

  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = info.id,
      .observed_events = {true, MLN_EVENT_MASK_ALL_RUNTIME_EVENTS}
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = info.id, .download_state = {true, MLN_DOWNLOAD_STATE_ACTIVE}
    },
    rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_await(
    offline_events_logged, &context, mln_test_deadline_default(),
    "offline status and response error events"
  ));
  log_drain(runtime, &scenario_log);
  MLN_TEST_RPC_OK(mln_rpc_update_offline_region(
    &rpc.client, runtime,
    (mln_msg_region_update){
      .id = info.id, .download_state = {true, MLN_DOWNLOAD_STATE_INACTIVE}
    },
    rpc.mailbox, 1, NULL
  ));
  log_drain(runtime, &scenario_log);
  check_scenario_rows(SCENARIO_OFFLINE, &scenario_log, &context);

  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
}

static bool source_change_logged(void* context) {
  scenario_context* scenario = context;
  log_drain_quietly(scenario->runtime, &scenario_log);
  return scenario_log.drain_failed || scenario_log.overflowed ||
         log_contains(
           &scenario_log, MLN_EVENT_KIND_MAP_SOURCE_CHANGED, scenario->map
         );
}

static void a_source_reports_the_description_its_tilejson_brings(void) {
  mln_runtime runtime = mln_test_create_runtime();
  static const mln_test_provided_resource resources[] = {
    {.url = tilejson_url,
     .response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
       .body.data = (const uint8_t*)tilejson,
       .body.size = sizeof(tilejson) - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);
  scenario_context context = {.runtime = runtime, .map = map};
  mln_test_drain_all(runtime);
  log_reset(&scenario_log);

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(tilejson_style_json), rpc.mailbox, 1,
    NULL
  ));
  TEST_ASSERT_TRUE(mln_test_await(
    source_change_logged, &context, mln_test_deadline_default(),
    "a source change"
  ));
  check_scenario_rows(SCENARIO_SOURCE_DESCRIPTION, &scenario_log, &context);

  char json[512];
  TEST_ASSERT_TRUE(
    mln_test_style_read_source(map, tilejson_source_id, json, sizeof(json))
  );
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(json, "\"attribution\":\"Served tiles\""), json
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void sprites_and_glyphs_name_the_resource_they_report(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider* provider = mln_test_provider_create(
    sprite_and_glyph_resources,
    sizeof(sprite_and_glyph_resources) / sizeof(*sprite_and_glyph_resources)
  );
  mln_test_provider_install(runtime, provider);
  // Neither range has "A", which the system's fonts would then draw: their
  // glyph events would come at a time of their own, from a font face.
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 64;
  options.initial_extent.height = 64;
  options.system_fonts_enabled.present = true;
  options.system_fonts_enabled.value = false;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  const scenario_context context = {.runtime = runtime, .map = map};
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_drain_all(runtime);
  event_log* log = &scenario_log;
  log_reset(log);

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, MLN_BUFFER_LITERAL(resource_style_json), rpc.mailbox, 1,
    NULL
  ));
  static const uint32_t awaited[] = {
    MLN_EVENT_KIND_MAP_SPRITE_REQUESTED, MLN_EVENT_KIND_MAP_SPRITE_LOADED,
    MLN_EVENT_KIND_MAP_SPRITE_ERROR,     MLN_EVENT_KIND_MAP_GLYPHS_REQUESTED,
    MLN_EVENT_KIND_MAP_GLYPHS_LOADED,    MLN_EVENT_KIND_MAP_GLYPHS_ERROR,
  };
  for (size_t index = 0; index < sizeof(awaited) / sizeof(*awaited);
       index += 1) {
    render_until_logged(&fixture, runtime, log, awaited[index], map);
  }
  check_scenario_rows(SCENARIO_SPRITES_AND_GLYPHS, log, &context);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static bool sprite_error_logged(void* context) {
  scenario_context* scenario = context;
  log_drain_quietly(scenario->runtime, &scenario_log);
  return scenario_log.drain_failed || scenario_log.overflowed ||
         log_contains(
           &scenario_log, MLN_EVENT_KIND_MAP_SPRITE_ERROR, scenario->map
         );
}

static void a_failed_sprite_names_itself_to_a_failed_still_image(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider* provider = mln_test_provider_create(NULL, 0);
  mln_test_provider_install(runtime, provider);
  mln_map map = create_static_map(runtime, MLN_EVENT_MASK_MAP_SPRITE_ERROR);
  scenario_context context = {.runtime = runtime, .map = map};
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  log_reset(&scenario_log);

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map,
    MLN_BUFFER_LITERAL(
      "{\"version\":8,\"sprite\":\"test://sprites/bad\",\"sources\":{},"
      "\"layers\":[{\"id\":\"bg\",\"type\":\"background\"}]}"
    ),
    rpc.mailbox, 1, NULL
  ));
  char still_diagnostic[MLN_DIAGNOSTIC_MESSAGE_CAPACITY] = "";
  MLN_TEST_STATUS(
    MLN_STATUS_NATIVE_ERROR,
    render_still_image(
      &fixture, map, still_diagnostic, sizeof(still_diagnostic)
    )
  );
  TEST_ASSERT_EQUAL_STRING(unrouted_message, still_diagnostic);
  // MapLibre fails the image before it reports the sprite's error.
  TEST_ASSERT_TRUE(mln_test_await(
    sprite_error_logged, &context, mln_test_deadline_default(), "a sprite error"
  ));
  log_drain(runtime, &scenario_log);
  const recorded_event* error =
    log_find(&scenario_log, MLN_EVENT_KIND_MAP_SPRITE_ERROR, map);
  TEST_ASSERT_NOT_NULL(error);
  TEST_ASSERT_EQUAL_STRING(still_diagnostic, error->message);
  TEST_ASSERT_EQUAL_STRING("default", error->strings[0]);
  TEST_ASSERT_EQUAL_STRING("test://sprites/bad", error->strings[1]);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// The still image's completion fences the check.
static void a_map_created_with_an_empty_mask_queues_nothing(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_static_map(runtime, MLN_EVENT_MASK_NONE);
  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, mln_test_background_style_json, rpc.mailbox, 1, NULL
  ));
  submit_camera(map, MLN_CAMERA_MODE_JUMP, 2.0, 0, 0.0);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(render_still_image(&fixture, map, NULL, 0));

  event_log* log = &scenario_log;
  log_reset(log);
  log_drain(runtime, log);
  TEST_ASSERT_EQUAL_size_t(0, log->count);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(every_event_type_has_one_payload_row);
  RUN_TEST(camera_events_carry_their_change_mode);
  RUN_TEST(a_zoom_delta_reports_a_map_notch_without_a_tick);
  RUN_TEST(rendering_a_style_to_idle_reports_its_lifecycle);
  RUN_TEST(failed_loads_report_their_text);
  RUN_TEST(a_failed_style_load_names_its_kind);
  RUN_TEST(the_mailbox_preserves_ids_in_event_payloads);
  RUN_TEST(an_observed_offline_download_reports_status_and_errors);
  RUN_TEST(a_source_reports_the_description_its_tilejson_brings);
  RUN_TEST(sprites_and_glyphs_name_the_resource_they_report);
  RUN_TEST(a_failed_sprite_names_itself_to_a_failed_still_image);
  RUN_TEST(a_map_created_with_an_empty_mask_queues_nothing);
}
