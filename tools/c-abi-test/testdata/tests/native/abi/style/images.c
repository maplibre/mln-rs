// Runtime style images: the metadata, pixels, and stretch intervals a query
// returns for the image a host set.

#include "support/style.h"
#include "support/test_support.h"

static void style_images_copy_their_metadata_pixels_and_stretches(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  uint8_t padded[] = {
    255, 0, 0, 255, 0,   255, 0,   255, 9,   9,
    9,   9, 0, 0,   255, 255, 128, 128, 128, 255,
  };
  const uint8_t packed[] = {
    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 128, 128, 128, 255,
  };
  mln_msg_set_style_image image = {
    .frame = {MLN_BUFFER_LITERAL("marker"), 2, 2, 12},
    .options = {
      .pixel_ratio = {true, 2.0f},
      .sdf = true,
      .keep_unused = true,
      .content = {true, {0.0f, 0.0f, 2.0f, 1.0f}},
      .text_fit_width = {true, MLN_IMAGE_TEXT_FIT_PROPORTIONAL},
      .text_fit_height = {true, MLN_IMAGE_TEXT_FIT_STRETCH_ONLY},
    },
  };
  mln_test_rpc batch = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_style_image(
    &batch.client, map, image, (mln_buffer_view){padded, sizeof(padded)},
    batch.mailbox, 1, NULL
  ));
  memset(padded, 0, sizeof(padded));
  mln_test_rpc_wait(&batch);
  mln_test_rpc_expect(&batch, MLN_STATUS_OK, "");
  mln_view_option_style_image_info result =
    mln_test_style_image(&batch, map, "marker");
  TEST_ASSERT_TRUE(result.present);
  TEST_ASSERT_EQUAL_UINT32(2, result.value.width);
  TEST_ASSERT_EQUAL_UINT32(2, result.value.height);
  TEST_ASSERT_FALSE(result.value.dynamic);
  TEST_ASSERT_EQUAL_size_t(sizeof(packed), batch.payload.size);
  TEST_ASSERT_EQUAL_MEMORY(packed, batch.payload.data, sizeof(packed));
  const mln_view_image_options* info = &result.value.options;
  TEST_ASSERT_TRUE(info->pixel_ratio.present);
  TEST_ASSERT_EQUAL_FLOAT(2.0f, info->pixel_ratio.value);
  TEST_ASSERT_TRUE(info->sdf);
  TEST_ASSERT_TRUE(info->keep_unused);
  TEST_ASSERT_TRUE(info->content.present);
  TEST_ASSERT_EQUAL_MEMORY(
    &image.options.content.value, &info->content.value,
    sizeof(info->content.value)
  );
  TEST_ASSERT_TRUE(info->text_fit_width.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_IMAGE_TEXT_FIT_PROPORTIONAL, info->text_fit_width.value
  );
  TEST_ASSERT_TRUE(info->text_fit_height.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_IMAGE_TEXT_FIT_STRETCH_ONLY, info->text_fit_height.value
  );
  TEST_ASSERT_EQUAL_size_t(0, info->stretch_x.count);
  TEST_ASSERT_EQUAL_size_t(0, info->stretch_y.count);

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "",
    mln_rpc_set_style_json(
      &rpc.client, map, MLN_BUFFER_LITERAL("{\"version\":8"), rpc.mailbox, 1,
      NULL
    )
  );
  result = mln_test_style_image(&batch, map, "marker");
  TEST_ASSERT_TRUE(result.present);
  TEST_ASSERT_TRUE(info->keep_unused);

  image.frame.stride = 8;
  image.options = (mln_msg_image_options){0};
  const mln_buffer_view pixels = {packed, sizeof(packed)};
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, image, pixels, rpc.mailbox, 1, NULL
  ));
  result = mln_test_style_image(&batch, map, "marker");
  TEST_ASSERT_TRUE(result.present);
  TEST_ASSERT_EQUAL_MEMORY(packed, batch.payload.data, sizeof(packed));
  TEST_ASSERT_EQUAL_FLOAT(1.0f, info->pixel_ratio.value);
  TEST_ASSERT_FALSE(info->sdf);
  TEST_ASSERT_FALSE(info->keep_unused);
  TEST_ASSERT_FALSE(info->content.present);
  TEST_ASSERT_FALSE(info->text_fit_width.present);
  TEST_ASSERT_FALSE(info->text_fit_height.present);

  image.options.text_fit_height.present = true;
  image.options.text_fit_height.value = MLN_IMAGE_TEXT_FIT_PROPORTIONAL;
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, image, pixels, rpc.mailbox, 1, NULL
  ));
  result = mln_test_style_image(&batch, map, "marker");
  TEST_ASSERT_FALSE(info->text_fit_width.present);
  TEST_ASSERT_TRUE(info->text_fit_height.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_IMAGE_TEXT_FIT_PROPORTIONAL, info->text_fit_height.value
  );

  const mln_msg_image_stretch x = {0.0f, 1.0f}, y = {0.5f, 2.0f};
  image.options =
    (mln_msg_image_options){.stretch_x = {&x, 1}, .stretch_y = {&y, 1}};
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, image, pixels, rpc.mailbox, 1, NULL
  ));
  result = mln_test_style_image(&batch, map, "marker");
  TEST_ASSERT_EQUAL_size_t(1, info->stretch_x.count);
  TEST_ASSERT_EQUAL_size_t(1, info->stretch_y.count);
  mln_msg_image_stretch actual;
  TEST_ASSERT_TRUE(
    mln_wire_read_image_stretch(&result.value.options.stretch_x.items, &actual)
  );
  TEST_ASSERT_EQUAL_MEMORY(&x, &actual, sizeof(x));
  TEST_ASSERT_TRUE(
    mln_wire_read_image_stretch(&result.value.options.stretch_y.items, &actual)
  );
  TEST_ASSERT_EQUAL_MEMORY(&y, &actual, sizeof(y));
  TEST_ASSERT_FALSE(mln_test_style_image(&batch, map, "missing").present);
  TEST_ASSERT_EQUAL_size_t(0, batch.payload.size);
  mln_test_rpc_close(&batch);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void style_image_inputs_are_validated_at_submission(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  mln_test_rpc rpc = mln_test_rpc_open();
  const uint8_t pixel[4] = {0};
  const mln_msg_image_stretch backwards = {2.0f, 1.0f};
  const mln_msg_set_style_image image = {
    .frame = {MLN_BUFFER_LITERAL("invalid-stretch"), 1, 1, 4},
    .options = {.stretch_x = {&backwards, 1}},
  };
  MLN_TEST_INVALID(mln_rpc_set_style_image(
    &rpc.client, map, image, (mln_buffer_view){pixel, 3}, rpc.mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "byte_length"));
  MLN_TEST_INVALID(mln_rpc_set_style_image(
    &rpc.client, map, image, (mln_buffer_view){pixel, 4}, rpc.mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(
    strstr(mln_test_last_error(), "intervals must have a positive width")
  );
  mln_test_rpc_close(&rpc);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void dynamic_frames_leave_the_registered_metadata_and_no_pixels(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  const mln_buffer_view id = MLN_BUFFER_LITERAL("animated");
  const mln_msg_dynamic_style_image image = {
    .id = id,
    .width = 2,
    .height = 1,
    .options = {.pixel_ratio = {true, 2.0f}, .sdf = true},
  };
  MLN_TEST_RPC_OK(mln_rpc_set_dynamic_style_image(
    &rpc.client, map, image, rpc.mailbox, 1, NULL
  ));
  const uint8_t pixels[] = {1, 2, 3, 4, 5, 6, 7, 8};
  const mln_msg_image_frame frame = {id, 2, 1, 8};
  MLN_TEST_RPC_OK(mln_rpc_update_style_image(
    &rpc.client, map, frame, (mln_buffer_view){pixels, sizeof(pixels)},
    rpc.mailbox, 1, NULL
  ));
  mln_test_rpc batch = mln_test_rpc_open();
  const mln_view_option_style_image_info result =
    mln_test_style_image(&batch, map, "animated");
  TEST_ASSERT_TRUE(result.present);
  TEST_ASSERT_EQUAL_UINT32(2, result.value.width);
  TEST_ASSERT_EQUAL_UINT32(1, result.value.height);
  TEST_ASSERT_EQUAL_FLOAT(2.0f, result.value.options.pixel_ratio.value);
  TEST_ASSERT_TRUE(result.value.options.sdf);
  TEST_ASSERT_TRUE(result.value.dynamic);
  TEST_ASSERT_EQUAL_size_t(0, batch.payload.size);
  TEST_ASSERT_NULL(batch.payload.data);
  mln_test_rpc_close(&batch);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct release_probe {
  mln_gpu_image image;
  atomic_bool released;
} release_probe;

static void on_gpu_release(
  void* context, const mln_view_notice* notice, mln_buffer_view bulk
) {
  release_probe* probe = context;
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  TEST_ASSERT_EQUAL_UINT32(MLN_NOTICE_GPU_IMAGE_RELEASED, notice->kind);
  TEST_ASSERT_EQUAL_UINT64(probe->image, notice->data.gpu_image_released_value);
  TEST_ASSERT_FALSE(atomic_load(&probe->released));
  mln_test_flag_set(&probe->released);
}

static void dynamic_image_source_and_gpu_texture_publish(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);

  const mln_buffer_view src_id = MLN_BUFFER_LITERAL("overlay");
  const mln_buffer_view src_json = MLN_BUFFER_LITERAL(
    "{\"type\":\"image\",\"coordinates\":[[-180,85],[180,85],[180,-85],[-180,-"
    "85]]}"
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map, (mln_msg_add_source){src_id, mln_json_text(src_json)}, rpc.mailbox, 1,
    NULL
  ));

  const mln_buffer_view img_id = MLN_BUFFER_LITERAL("badge");
  const mln_msg_dynamic_style_image badge = {
    .id = img_id, .width = 2, .height = 2
  };
  MLN_TEST_RPC_OK(mln_rpc_set_dynamic_style_image(
    &rpc.client, map, badge, rpc.mailbox, 1, NULL
  ));

  mln_gpu_device device = MLN_HANDLE_NULL;
  if (mln_gpu_device_create(NULL, &device, NULL) == MLN_STATUS_OK) {
    mln_rpc_client client = {0};
    mln_gpu_texture tex = MLN_HANDLE_NULL;
    const mln_msg_create_gpu_texture options = {.width = 4, .height = 2};
    MLN_TEST_OK(
      mln_rpc_create_gpu_texture(&client, device, options, &tex, NULL)
    );
    TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, tex);

    const mln_gpu_image_frame gpu_frame = {
      .size = sizeof(mln_gpu_image_frame),
      .kind = MLN_GPU_IMAGE_FRAME_KIND_TEXTURE,
      .data = {.texture = {.texture = tex}},
    };
    release_probe probe = {0};
    atomic_init(&probe.released, false);
    MLN_TEST_OK(mln_gpu_image_import(&gpu_frame, &probe.image, NULL));
    const mln_msg_dynamic_image_region regions[] = {
      {
        .target =
          {.kind = MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE,
           .data.style_image_value = img_id},
        .width = 2,
        .height = 2,
      },
      {
        .target =
          {.kind = MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE,
           .data.image_source_value = src_id},
        .x = 2,
        .width = 2,
        .height = 2,
      },
    };
    const mln_msg_dynamic_images input = {
      .image = probe.image, .regions = {regions, 2}
    };
    mln_test_host host;
    mln_test_host_open(&host, on_gpu_release, &probe);
    // A rejected submission without a release destination leaves the image usable.
    TEST_ASSERT_EQUAL_INT(
      MLN_STATUS_INVALID_ARGUMENT,
      mln_rpc_update_dynamic_images(&client, map, input, 0, 0, NULL)
    );
    MLN_TEST_OK(
      mln_rpc_update_dynamic_images(&client, map, input, host.mailbox, 1, NULL)
    );
    mln_test_host_wait(&host);
    MLN_TEST_INVALID_STATE(
      mln_rpc_update_dynamic_images(&client, map, input, host.mailbox, 2, NULL)
    );
    mln_rpc_close(&client);
    TEST_ASSERT_FALSE(atomic_load(&probe.released));
    MLN_TEST_OK(mln_handle_dispose(tex, NULL));
    MLN_TEST_OK(mln_handle_dispose(device, NULL));

    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
    TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe.released));
    mln_test_host_close(&host);
    return;
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(dynamic_frames_leave_the_registered_metadata_and_no_pixels);
  RUN_TEST(dynamic_image_source_and_gpu_texture_publish);
  RUN_TEST(style_images_copy_their_metadata_pixels_and_stretches);
  RUN_TEST(style_image_inputs_are_validated_at_submission);
}
