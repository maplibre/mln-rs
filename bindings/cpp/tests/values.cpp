// Values: the conversions between the binding's types and the C API's, and
// the calls that pass them.

#include <array>
#include <string>
#include <vector>

#include "testing.hpp"

TEST_CASE("the library has the headers' epoch") { mln::check_version(); }

TEST_CASE("a style expression parses, reports what it reads and evaluates") {
  const mln::StyleExpression expression(R"(["*", ["zoom"], 2])");
  const mln::StyleExpressionInfo info = expression.get_info();
  CHECK(info.is_feature_constant);
  CHECK_FALSE(info.is_zoom_constant);
  CHECK(expression.evaluate({.zoom = 3}) == "6.0");
}

TEST_CASE("an options field sets its bit only when it holds a value") {
  const mln::StyleExpressionType number{
    .kind = mln::StyleExpressionTypeKind::number,
    .item_kind = mln::StyleExpressionTypeKind::value,
    .item_count = 0,
  };
  CHECK_THROWS_AS(
    mln::StyleExpression(R"("text")", {.expected_type = number}), mln::Error
  );
  const mln::StyleExpression unchecked(R"("text")", {.expected_type = {}});
  CHECK(unchecked.evaluate() == R"("text")");
}

TEST_CASE("an options list sets its bit only when it holds a list") {
  mln::Arena arena;
  CHECK(mln::GestureAxisOptions{}.to_c(arena).fields == 0);
  const mln::GestureAxisOptions options{
    .notches =
      std::vector<mln::GestureNotch>{{.spacing = 90, .offset = 0, .kind = 3}},
  };
  const mln_gesture_axis_options raw = options.to_c(arena);
  CHECK(raw.fields == MLN_GESTURE_AXIS_OPTION_NOTCHES);
  REQUIRE(raw.notch_count == 1);
  CHECK(raw.notches[0].kind == 3);
}

TEST_CASE(
  "a fixed list of unions converts each item, and fails on a kind it doesn't "
  "know"
) {
  mln_gesture_result raw{};
  raw.size = sizeof(raw);
  raw.event_count = 2;
  raw.events[0].kind = MLN_GESTURE_EVENT_KIND_TAP;
  raw.events[0].data.tap.id = 3;
  raw.events[0].data.tap.position = {.x = 1, .y = 2};
  raw.events[1].kind = MLN_GESTURE_EVENT_KIND_NOTCH;
  raw.events[1].data.notch.axis = MLN_GESTURE_AXIS_BEARING;
  raw.events[1].data.notch.kind = 7;
  raw.events[1].data.notch.value = 90;
  const mln::GestureResult result = mln::GestureResult::from_c(raw);
  REQUIRE(result.events.size() == 2);
  const auto* tap = result.events[0].get_if<mln::GestureEvent::Tap>();
  REQUIRE(tap != nullptr);
  CHECK(tap->value.id == 3);
  CHECK(tap->value.position.y == 2);
  const auto* notch = result.events[1].get_if<mln::GestureEvent::Notch>();
  REQUIRE(notch != nullptr);
  CHECK(notch->value.axis == mln::GestureAxis::bearing);
  CHECK(result.events[1].kind() == mln::GestureEvent::Kind::notch);

  raw.events[1].kind = static_cast<mln_gesture_event_kind>(99);
  try {
    static_cast<void>(mln::GestureResult::from_c(raw));
    FAIL("an unknown kind decoded");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::failed);
  }
}

TEST_CASE("a union's alternative converts to its C kind and payload") {
  const mln::PluginTileResponse response =
    mln::PluginTileResponse::Error{{.message = "offline", .retrying = true}};
  CHECK(response.kind() == mln::PluginTileResponse::Kind::error);
  const mln_plugin_tile_response raw = response.to_c();
  CHECK(raw.kind == MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR);
  const mln_buffer_view message = raw.data.error.message;
  CHECK(
    std::string_view(static_cast<const char*>(message.data), message.size) ==
    "offline"
  );
  CHECK(raw.data.error.retrying);
  CHECK(response == mln::PluginTileResponse::Error{{"offline", true}});
  CHECK(response != mln::PluginTileResponse::Missing{});
}

TEST_CASE("inputs pass their text, JSON and lists") {
  const mln::StyleExpression image(R"(["image", "marker"])");
  CHECK(image.evaluate().find(R"("available":false)") != std::string::npos);
  const std::string available =
    image.evaluate({.available_images = {"pin", "marker"}});
  CHECK(available.find(R"("available":true)") != std::string::npos);

  const mln::StyleExpression get(R"(["get", "name"])");
  const std::string feature =
    R"({"type": "Feature", "properties": {"name": "Zürich"}, "geometry": null})";
  CHECK(get.evaluate({.feature = feature}) == R"("Zürich")");
}

TEST_CASE("returned text longer than the first buffer arrives whole") {
  const std::string quoted = '"' + std::string(1000, 'a') + '"';
  const mln::StyleExpression expression(quoted);
  CHECK(expression.evaluate() == quoted);
}

TEST_CASE("flags hold a bit for each value from the offset") {
  CHECK(mln::LogSeverities::default_.bits() == 0b0110);
  CHECK(mln::LogSeverities::all.bits() == 0b1110);
  // `none`, below the offset, has no bit; `io_surface` takes the first.
  CHECK(
    (mln::GpuExportKind::io_surface | mln::GpuExportKind::dma_buf).bits() ==
    0b11
  );
  CHECK(mln::GpuExportKinds(mln::GpuExportKind::none).empty());
  mln::LogSeverities severities = mln::LogSeverity::error;
  severities |= mln::LogSeverity::warning;
  CHECK(severities.contains(mln::LogSeverity::error));
  CHECK_FALSE(severities.contains(mln::LogSeverity::info));
  CHECK((severities - mln::LogSeverity::error) == mln::LogSeverity::warning);
}

TEST_CASE("a render target becomes its C kind and payload, with its lists") {
  mln::Arena arena;
  const mln::LogicalSize size{.width = 256, .height = 128};

  const mln_render_target offscreen =
    mln::RenderTarget(
      mln::RenderTarget::Offscreen{{.logical_size = size}}
    ).to_c(arena);
  CHECK(offscreen.kind == MLN_RENDER_TARGET_KIND_OFFSCREEN);
  CHECK(offscreen.data.offscreen.logical_size.height == 128);

  using Handle = mln::VulkanNonDispatchableHandle;
  const mln::RenderTarget vulkan = mln::RenderTarget::VulkanBorrowedTextures{{
    .logical_size = size,
    .physical_width = 512,
    .physical_height = 256,
    .textures =
      {{.image = Handle{1}, .image_view = Handle{2}},
       {.image = Handle{3}, .image_view = Handle{4}}},
    .format = 37,
    .final_layout = 2,
    .owner = mln::VulkanImageOwner::external,
  }};
  const mln_render_target raw = vulkan.to_c(arena);
  CHECK(raw.kind == MLN_RENDER_TARGET_KIND_VULKAN_BORROWED_TEXTURES);
  const mln_vulkan_borrowed_textures_target& textures =
    raw.data.vulkan_borrowed_textures;
  REQUIRE(textures.texture_count == 2);
  CHECK(textures.textures[1].image_view == 4);
  CHECK(textures.depth_texture_count == 0);
  CHECK(textures.owner == MLN_VULKAN_IMAGE_OWNER_EXTERNAL);

  const mln::RenderTarget ring = mln::RenderTarget::ExportedRing{{
    .logical_size = size,
    .texture_count = mln::texture_ring_max_depth,
    .export_kinds = mln::GpuExportKind::dma_buf,
    .dma_buf_formats = {{.fourcc = 0x34324241, .modifier = 0}},
  }};
  const mln_render_target raw_ring = ring.to_c(arena);
  CHECK(raw_ring.data.exported_ring.texture_count == 8);
  CHECK(raw_ring.data.exported_ring.export_kinds == 0b10);
  CHECK(raw_ring.data.exported_ring.dma_buf_formats[0].fourcc == 0x34324241);
}

TEST_CASE("records compare and copy as values") {
  const mln::LatLng zurich{.latitude = 47.37, .longitude = 8.54};
  mln::LatLng copy = zurich;
  CHECK(copy == zurich);
  copy.longitude = 0;
  CHECK(copy != zurich);
  CHECK(mln::LatLng::from_c(zurich.to_c()) == zurich);

  const mln::ProjectedMeters meters = mln::projection::project_lat_lng(zurich);
  const mln::LatLng back = mln::projection::unproject_meters(meters);
  CHECK(back.latitude == doctest::Approx(zurich.latitude));
  CHECK(back.longitude == doctest::Approx(zurich.longitude));
}
