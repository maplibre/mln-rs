// Standalone style expressions, which parse and evaluate without a map.

#include <math.h>

#include "support/test_support.h"

static mln_status parse(
  const char* json, const mln_msg_expression_type* expected,
  uint64_t* expression
) {
  mln_rpc_client client = {0};
  mln_msg_create_expression input = {.json = mln_json_cstr(json)};
  if (expected) {
    input.expected.present = true;
    input.expected.value = *expected;
  }
  mln_status status =
    mln_rpc_create_expression(&client, input, expression, MLN_TEST_DIAGNOSTIC);
  mln_rpc_close(&client);
  return status;
}

static mln_style_expression create_typed(
  const char* json, const mln_msg_expression_type* expected
) {
  mln_style_expression expression = MLN_HANDLE_NULL;
  MLN_TEST_OK(parse(json, expected, &expression));
  return expression;
}

static mln_style_expression create(const char* json) {
  return create_typed(json, NULL);
}

static mln_status create_status(
  const char* json, const mln_msg_expression_type* expected
) {
  mln_style_expression expression = MLN_HANDLE_NULL;
  mln_status status = parse(json, expected, &expression);
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, expression);
  return status;
}

static void expect_result(
  mln_style_expression expression, const mln_msg_expression_inputs* inputs,
  const char* expected
) {
  mln_rpc_client client = {0};
  mln_buffer_view result;
  const mln_msg_expression_inputs empty = {0};
  MLN_TEST_OK(mln_rpc_evaluate_expression(
    &client, expression, inputs ? *inputs : empty, &result, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_EQUAL_size_t(strlen(expected), result.size);
  TEST_ASSERT_EQUAL_MEMORY(expected, result.data, result.size);
  mln_rpc_close(&client);
}

static void expect_evaluates(
  const char* json, const mln_msg_expression_inputs* inputs,
  const char* expected
) {
  const mln_style_expression expression = create(json);
  expect_result(expression, inputs, expected);
  mln_handle_dispose(expression, NULL);
}

static mln_status evaluate_status(
  mln_style_expression expression, const mln_msg_expression_inputs* inputs
) {
  mln_rpc_client client = {0};
  mln_buffer_view result;
  const mln_msg_expression_inputs empty = {0};
  mln_status status = mln_rpc_evaluate_expression(
    &client, expression, inputs ? *inputs : empty, &result, MLN_TEST_DIAGNOSTIC
  );
  mln_rpc_close(&client);
  return status;
}

static mln_msg_expression_inputs feature_inputs(const char* feature) {
  mln_msg_expression_inputs inputs = {
    .feature = {true, mln_json_cstr(feature)}
  };
  return inputs;
}

// An image serializes as an object whose member order the C API leaves open.
static void expect_image(
  const mln_msg_expression_inputs* inputs, const char* id,
  const char* availability
) {
  char json[128];
  snprintf(json, sizeof(json), "[\"image\", \"%s\"]", id);
  const mln_style_expression expression = create(json);
  mln_rpc_client client = {0};
  mln_buffer_view result;
  MLN_TEST_OK(mln_rpc_evaluate_expression(
    &client, expression, *inputs, &result, MLN_TEST_DIAGNOSTIC
  ));
  const size_t length = result.size;
  TEST_ASSERT_LESS_THAN_size_t(sizeof(json), length);
  memcpy(json, result.data, length);
  json[length] = 0;
  mln_rpc_close(&client);
  mln_handle_dispose(expression, NULL);
  char name[64];
  snprintf(name, sizeof(name), "\"name\":\"%s\"", id);
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(json, name), json);
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(json, availability), json);
  TEST_ASSERT_EQUAL_size_t(strlen(name) + strlen(availability) + 3, length);
}

static void each_input_reaches_the_expression_that_reads_it(void) {
  mln_msg_expression_inputs inputs = {0};
  inputs.zoom = (mln_msg_option_f64){true, 5.0};
  expect_evaluates(
    "[\"interpolate\", [\"linear\"], [\"zoom\"], 0, 0, 10, 100]", &inputs,
    "50.0"
  );

  inputs = (mln_msg_expression_inputs){0};
  inputs.color_ramp_parameter = (mln_msg_option_f64){true, 0.25};
  expect_evaluates("[\"heatmap-density\"]", &inputs, "0.25");
  expect_evaluates("[\"line-progress\"]", &inputs, "0.25");
  expect_evaluates("[\"elevation\"]", &inputs, "0.25");

  inputs = feature_inputs(
    "{\"type\":\"Feature\",\"id\":7,\"geometry\":{\"type\":\"Point\","
    "\"coordinates\":[1,2]},\"properties\":{\"name\":\"park\"}}"
  );
  expect_evaluates("[\"get\", \"name\"]", &inputs, "\"park\"");
  expect_evaluates("[\"id\"]", &inputs, "7.0");
  expect_evaluates("[\"geometry-type\"]", &inputs, "\"Point\"");

  static const char state[] = "{\"hover\":true}";
  inputs = (mln_msg_expression_inputs){0};
  inputs.feature_state =
    (mln_msg_option_json_input){true, MLN_JSON_LITERAL(state)};
  expect_evaluates("[\"feature-state\", \"hover\"]", &inputs, "true");

  static const char global[] = "{\"theme\":\"dark\"}";
  inputs = (mln_msg_expression_inputs){0};
  inputs.global_state =
    (mln_msg_option_json_input){true, MLN_JSON_LITERAL(global)};
  expect_evaluates("[\"global-state\", \"theme\"]", &inputs, "\"dark\"");

  const mln_buffer_view images[] = {MLN_BUFFER_LITERAL("monument-15")};
  inputs = (mln_msg_expression_inputs){0};
  inputs.available_images.data = images;
  inputs.available_images.count = 1;
  expect_image(&inputs, "monument-15", "\"available\":true");
  expect_image(&inputs, "missing", "\"available\":false");
}

// The within expression places the feature in the tile that the inputs name,
// as the style-spec fixture within/point-within-polygon does.
static void within_reads_the_canonical_tile(void) {
  const mln_style_expression expression = create(
    "[\"within\", {\"type\": \"Polygon\", \"coordinates\": "
    "[[[0, 0], [0, 5], [5, 5], [5, 0], [0, 0]]]}]"
  );
  mln_msg_expression_inputs inside = feature_inputs(
    "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
    "\"coordinates\":[2,2]},\"properties\":{}}"
  );
  inside.canonical_tile_id.present = true;
  inside.canonical_tile_id.value =
    (mln_msg_wire_canonical_tile_id){.z = 3, .x = 3, .y = 3};
  expect_result(expression, &inside, "true");

  mln_msg_expression_inputs outside = feature_inputs(
    "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
    "\"coordinates\":[6,6]},\"properties\":{}}"
  );
  outside.canonical_tile_id = inside.canonical_tile_id;
  expect_result(expression, &outside, "false");
  mln_handle_dispose(expression, NULL);
}

static void values_serialize_as_style_json(void) {
  expect_evaluates(
    "[\"to-color\", \"red\"]", NULL, "[\"rgba\",255.0,0.0,0.0,1.0]"
  );
  expect_evaluates(
    "[\"format\", \"a\", {\"font-scale\": 2}]", NULL,
    "[\"format\",\"a\",{\"font-scale\":2.0}]"
  );
  // JSON has no NaN or infinity, so they become null, as JSON.stringify()
  // writes them.
  expect_evaluates("[\"/\", 0, 0]", NULL, "null");
  expect_evaluates("[\"literal\", [1, 2]]", NULL, "[1.0,2.0]");
  expect_evaluates(
    "[\"literal\", {\"a\": [1, true]}]", NULL, "{\"a\":[1.0,true]}"
  );
  expect_evaluates("\"text\"", NULL, "\"text\"");
  expect_evaluates("[\"-\", [\"ln\", 0]]", NULL, "null");
}

static void an_expected_type_coerces_strings_and_asserts_the_rest(void) {
  mln_msg_expression_type options = {.kind = MLN_EXPRESSION_KIND_STRING};
  mln_style_expression expression = create_typed("[\"get\", \"n\"]", &options);
  mln_msg_expression_inputs inputs = feature_inputs(
    "{\"type\":\"Feature\",\"geometry\":null,\"properties\":{\"n\":5}}"
  );
  expect_result(expression, &inputs, "\"5\"");
  mln_handle_dispose(expression, NULL);

  options.kind = MLN_EXPRESSION_KIND_NUMBER;
  expression = create_typed("[\"get\", \"name\"]", &options);
  inputs = feature_inputs(
    "{\"type\":\"Feature\",\"geometry\":null,\"properties\":"
    "{\"name\":\"park\"}}"
  );
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "expression: "));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "number"));
  mln_handle_dispose(expression, NULL);

  // A color type converts a string literal, as a color layer property does.
  options.kind = MLN_EXPRESSION_KIND_COLOR;
  expect_result(
    expression = create_typed("\"#00ff00\"", &options), NULL,
    "[\"rgba\",0.0,255.0,0.0,1.0]"
  );
  mln_handle_dispose(expression, NULL);

  options = (mln_msg_expression_type){
    .kind = MLN_EXPRESSION_KIND_NUMBER, .array = true, .count = 2
  };
  expression = create_typed("[\"literal\", [1, 2]]", &options);
  expect_result(expression, NULL, "[1.0,2.0]");
  mln_handle_dispose(expression, NULL);
  MLN_TEST_INVALID(create_status("[\"literal\", [1, 2, 3]]", &options));
  MLN_TEST_INVALID(create_status("[\"literal\", [\"a\", \"b\"]]", &options));
}

static void parse_errors_name_their_location(void) {
  MLN_TEST_INVALID(create_status("[\"no-such-operator\"]", NULL));
  TEST_ASSERT_EQUAL_STRING(
    "expression: [0]: Unknown expression \"no-such-operator\". If you wanted "
    "a literal array, use [\"literal\", [...]].",
    mln_test_last_error()
  );
  MLN_TEST_INVALID(create_status("[\"+\", 1, \"a\"]", NULL));
  MLN_TEST_INVALID(create_status("{\"a\": 1}", NULL));
  MLN_TEST_INVALID(create_status("[", NULL));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "not valid JSON"));

  // A collator has no JSON form.
  MLN_TEST_INVALID(create_status("[\"collator\", {}]", NULL));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "collator"));
}

static void creation_rejects_invalid_arguments(void) {
  MLN_TEST_INVALID(create_status("", NULL));
  mln_msg_expression_type options = {.kind = 99};
  MLN_TEST_INVALID(create_status("1", &options));
  options =
    (mln_msg_expression_type){.kind = MLN_EXPRESSION_KIND_NUMBER, .count = 2};
  MLN_TEST_INVALID(create_status("1", &options));

  mln_rpc_client client = {0};
  const mln_msg_create_expression input = {.json = MLN_JSON_LITERAL("1")};
  MLN_TEST_INVALID(
    mln_rpc_create_expression(&client, input, NULL, MLN_TEST_DIAGNOSTIC)
  );
  // A truncated optional expected type must fail before creating a handle.
  const uint8_t bytes[] = {1, '1', 1};
  const mln_buffer_view request = {bytes, sizeof(bytes)}, empty = {0};
  MLN_TEST_INVALID(mln_call_sync(
    MLN_OP_CREATE_EXPRESSION, 0, request, empty, &client.reply, NULL
  ));
  TEST_ASSERT_EQUAL_size_t(0, client.reply.message.length);
  mln_rpc_close(&client);
}

static void info_reports_zoom_and_feature_dependence(void) {
  mln_rpc_client client = {0};
  const struct {
    const char* json;
    bool feature_constant;
    bool zoom_constant;
  } cases[] = {
    {"1", true, true},
    {"[\"get\", \"x\"]", false, true},
    {"[\"feature-state\", \"x\"]", false, true},
    {"[\"interpolate\", [\"linear\"], [\"zoom\"], 0, 0, 1, 1]", true, false},
    {"[\"step\", [\"zoom\"], [\"get\", \"x\"], 5, 1]", false, false},
  };
  for (size_t index = 0; index < sizeof(cases) / sizeof(cases[0]); ++index) {
    const mln_style_expression expression = create(cases[index].json);
    mln_msg_expression_info info;
    MLN_TEST_OK(mln_rpc_expression_info(&client, expression, &info, NULL));
    TEST_ASSERT_EQUAL_MESSAGE(
      cases[index].feature_constant, info.is_feature_constant, cases[index].json
    );
    TEST_ASSERT_EQUAL_MESSAGE(
      cases[index].zoom_constant, info.is_zoom_constant, cases[index].json
    );
    mln_handle_dispose(expression, NULL);
  }

  mln_rpc_close(&client);
}

static void a_client_can_reuse_its_reply_across_different_results(void) {
  char text[8192];
  memset(text, 'a', sizeof(text));
  text[0] = text[sizeof(text) - 2] = '"';
  text[sizeof(text) - 1] = 0;
  mln_rpc_client client = {0};
  const mln_style_expression expression = create(text);
  mln_msg_expression_inputs inputs = {0};
  mln_buffer_view result;
  MLN_TEST_OK(
    mln_rpc_evaluate_expression(&client, expression, inputs, &result, NULL)
  );
  TEST_ASSERT_EQUAL_size_t(sizeof(text) - 1, result.size);
  TEST_ASSERT_EQUAL_MEMORY(text, result.data, result.size);
  mln_msg_expression_info info;
  MLN_TEST_OK(mln_rpc_expression_info(&client, expression, &info, NULL));
  TEST_ASSERT_TRUE(info.is_feature_constant);
  mln_rpc_close(&client);
  mln_rpc_close(&client);
  mln_handle_dispose(expression, NULL);
}

static void absent_inputs_fail_the_expressions_that_need_them(void) {
  mln_msg_expression_inputs empty = {0};
  empty.feature.value = MLN_JSON_LITERAL("{}");
  const mln_msg_expression_inputs* const absent[] = {NULL, &empty};
  const char* readers[] = {
    "[\"step\", [\"zoom\"], 0, 1, 1]",
    "[\"heatmap-density\"]",
    "[\"get\", \"x\"]",
  };
  for (size_t input = 0; input < sizeof(absent) / sizeof(absent[0]); ++input) {
    for (size_t index = 0; index < sizeof(readers) / sizeof(readers[0]);
         ++index) {
      const mln_style_expression expression = create(readers[index]);
      TEST_ASSERT_EQUAL_INT_MESSAGE(
        MLN_STATUS_INVALID_ARGUMENT, evaluate_status(expression, absent[input]),
        readers[index]
      );
      TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "unavailable"));
      mln_handle_dispose(expression, NULL);
    }

    expect_evaluates("[\"feature-state\", \"x\"]", absent[input], "null");
    expect_evaluates("[\"global-state\", \"x\"]", absent[input], "null");
  }
}

static void evaluation_rejects_invalid_inputs(void) {
  const mln_style_expression expression = create("1");
  mln_msg_expression_inputs inputs = {0};
  inputs.zoom = (mln_msg_option_f64){true, NAN};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "must be finite"));
  inputs =
    (mln_msg_expression_inputs){.color_ramp_parameter = {true, INFINITY}};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "must be finite"));
  inputs = (mln_msg_expression_inputs){
    .camera = {.present = true, .value.center.longitude = INFINITY}
  };
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));

  inputs = feature_inputs("{\"type\":\"Point\",\"coordinates\":[0,0]}");
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  inputs = feature_inputs("{");
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));

  static const char array[] = "[1]";
  inputs = (mln_msg_expression_inputs){0};
  inputs.feature_state =
    (mln_msg_option_json_input){true, MLN_JSON_LITERAL(array)};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  TEST_ASSERT_NOT_NULL(
    strstr(mln_test_last_error(), "feature_state must contain a JSON object")
  );
  inputs = (mln_msg_expression_inputs){0};
  inputs.global_state =
    (mln_msg_option_json_input){true, MLN_JSON_LITERAL(array)};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  inputs = (mln_msg_expression_inputs){0};
  inputs.global_state =
    (mln_msg_option_json_input){true, mln_json_text((mln_buffer_view){.data = NULL, .size = 2})};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));

  inputs = (mln_msg_expression_inputs){0};
  inputs.canonical_tile_id.present = true;
  inputs.canonical_tile_id.value =
    (mln_msg_wire_canonical_tile_id){.z = 1, .x = 2, .y = 0};
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));

  inputs = (mln_msg_expression_inputs){0};
  inputs.available_images.count = 1;
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));
  const mln_buffer_view empty_id = {.data = NULL, .size = 0};
  inputs.available_images.data = &empty_id;
  MLN_TEST_INVALID(evaluate_status(expression, &inputs));

  mln_handle_dispose(expression, NULL);
}

static void a_released_expression_is_stale(void) {
  const mln_style_expression expression = create("1");
  mln_handle_dispose(expression, NULL);
  mln_handle_dispose(expression, NULL);
  mln_handle_dispose(MLN_HANDLE_NULL, NULL);

  MLN_TEST_INVALID_STATE(evaluate_status(expression, NULL));
  mln_msg_expression_info info;
  mln_rpc_client client = {0};
  MLN_TEST_INVALID_STATE(
    mln_rpc_expression_info(&client, expression, &info, NULL)
  );
  mln_rpc_close(&client);
  MLN_TEST_INVALID(evaluate_status(MLN_HANDLE_NULL, NULL));
}

typedef struct {
  mln_style_expression expression;
  mln_status status;
  char json[32];
} expression_thread_probe;

static void evaluate_on_foreign_thread(void* argument) {
  expression_thread_probe* probe = argument;
  mln_rpc_client client = {0};
  mln_buffer_view result;
  const mln_msg_expression_inputs inputs = {0};
  probe->status = mln_rpc_evaluate_expression(
    &client, probe->expression, inputs, &result, NULL
  );
  if (probe->status == MLN_STATUS_OK && result.size < sizeof(probe->json)) {
    memcpy(probe->json, result.data, result.size);
    probe->json[result.size] = 0;
  }
  mln_rpc_close(&client);
  mln_handle_dispose(probe->expression, NULL);
}

static void an_expression_evaluates_and_releases_on_another_thread(void) {
  expression_thread_probe probe = {
    .expression = create("[\"concat\", \"a\", \"b\"]"),
    .status = MLN_STATUS_INVALID_STATE,
  };
  mln_test_thread* thread =
    mln_test_thread_start(evaluate_on_foreign_thread, &probe);
  mln_test_thread_join(thread);
  MLN_TEST_OK(probe.status);
  TEST_ASSERT_EQUAL_STRING("\"ab\"", probe.json);
  MLN_TEST_INVALID_STATE(evaluate_status(probe.expression, NULL));
}

static void wire_json_expressions_evaluate_and_reject_bad_wire_bytes(void) {
  // ["+", 20, 22] in mln_wire::json format.
  static const uint8_t add_wire[] = {0x06, 0x03, 0x05, 0x01, '+',
                                     0x02, 20,   0x02, 22};
  mln_rpc_client client = {0};
  mln_style_expression expression = MLN_HANDLE_NULL;
  const mln_msg_create_expression input = {
    .json = mln_json_wire((mln_buffer_view){add_wire, sizeof(add_wire)}),
  };
  MLN_TEST_OK(mln_rpc_create_expression(
    &client, input, &expression, MLN_TEST_DIAGNOSTIC
  ));
  mln_buffer_view result = {0};
  const mln_msg_expression_inputs inputs = {0};
  MLN_TEST_OK(mln_rpc_evaluate_expression(
    &client, expression, inputs, &result, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_EQUAL_UINT(4, result.size);
  TEST_ASSERT_EQUAL_MEMORY("42.0", result.data, 4);
  mln_handle_dispose(expression, NULL);

  static const uint8_t bad_wire[] = {0xff};
  mln_style_expression rejected = MLN_HANDLE_NULL;
  const mln_msg_create_expression bad_input = {
    .json = mln_json_wire((mln_buffer_view){bad_wire, sizeof(bad_wire)}),
  };
  MLN_TEST_INVALID(mln_rpc_create_expression(
    &client, bad_input, &rejected, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, rejected);
  mln_rpc_close(&client);
}

MLN_TEST_GROUP {
  RUN_TEST(each_input_reaches_the_expression_that_reads_it);
  RUN_TEST(within_reads_the_canonical_tile);
  RUN_TEST(values_serialize_as_style_json);
  RUN_TEST(an_expected_type_coerces_strings_and_asserts_the_rest);
  RUN_TEST(parse_errors_name_their_location);
  RUN_TEST(creation_rejects_invalid_arguments);
  RUN_TEST(info_reports_zoom_and_feature_dependence);
  RUN_TEST(a_client_can_reuse_its_reply_across_different_results);
  RUN_TEST(absent_inputs_fail_the_expressions_that_need_them);
  RUN_TEST(evaluation_rejects_invalid_inputs);
  RUN_TEST(a_released_expression_is_stale);
  RUN_TEST(an_expression_evaluates_and_releases_on_another_thread);
  RUN_TEST(wire_json_expressions_evaluate_and_reject_bad_wire_bytes);
}
