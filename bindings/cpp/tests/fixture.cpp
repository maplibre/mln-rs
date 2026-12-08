// tools/binding-gen's fixture binding, which the build compiles against the
// fixture's headers: every shape of the model that the fixture holds and the
// C API's surface doesn't yet compiles before the C API relies on it. Its
// tests convert values without calling the library, whose fixture exports
// run in tools/binding-gen/fixture's tests.

#include <cstdint>
#include <string>
#include <vector>

#include <doctest/doctest.h>
#include <maplibre_native.hpp>

TEST_CASE("a callback that takes a list of records reads each") {
  std::size_t length = 0;
  const mln::RuntimeEventCallback callback =
    [&](mln::Strided<mln::RuntimeEvent> events) {
      for (const mln::RuntimeEvent& event : events) {
        length += event.message.size();
      }
    };
  std::vector<mln_runtime_event> raw(2);
  raw[0].message = {"ab", 2};
  raw[1].message = {"cde", 3};
  callback(
    mln::Strided<mln::RuntimeEvent>(
      raw.data(), sizeof(mln_runtime_event), raw.size()
    )
  );
  CHECK(length == 5);
}

TEST_CASE("a union of a kind that the binding doesn't know fails to decode") {
  mln_surface raw{};
  raw.kind = static_cast<mln_surface_kind>(99);
  try {
    static_cast<void>(mln::Surface::from_c(raw));
    FAIL("an unknown kind decoded");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::failed);
  }
  raw.kind = MLN_SURFACE_KIND_ANCHORED;
  raw.data.anchored.latitude = 1;
  const mln::Surface surface = mln::Surface::from_c(raw);
  REQUIRE(surface.get_if<mln::Surface::Anchored>() != nullptr);
  CHECK(surface.get_if<mln::Surface::Anchored>()->value.latitude == 1);
  CHECK(mln::Surface::from_c(surface.to_c()) == surface);
}

TEST_CASE("a record's list of sized records reads each item at its stride") {
  // A newer library's larger items.
  struct Wide {
    mln_region item;
    std::uint64_t extra;
  };
  std::vector<Wide> items(2);
  items[1].item.id = 2;
  items[1].item.name = {"two", 3};
  mln_region_batch raw{};
  raw.regions = &items[0].item;
  raw.region_count = items.size();
  raw.region_size = sizeof(Wide);
  const mln::RegionBatch batch = mln::RegionBatch::from_c(raw);
  REQUIRE(batch.regions.size() == 2);
  CHECK(batch.regions[1].id == 2);
  CHECK(batch.regions[1].name == "two");
}

TEST_CASE("a platform object's none is null or 0 in C") {
  int object = 0;
  const mln::NativeWindow window{.window = &object};
  const mln_native_window raw = window.to_c();
  CHECK(raw.display == nullptr);
  CHECK(raw.texture == 0);
  CHECK(raw.canvas == 0);
  const mln::NativeWindow back = mln::NativeWindow::from_c(raw);
  CHECK(back.display == nullptr);
  CHECK_FALSE(back.texture.has_value());
  CHECK_FALSE(back.canvas.has_value());

  const mln::NativeWindow full{
    .window = &object,
    .display = &object,
    .texture = 7,
    .canvas = mln::WebObject{9},
  };
  CHECK(mln::NativeWindow::from_c(full.to_c()) == full);
}

TEST_CASE("a fixed list holds up to its capacity and converts each item") {
  const mln::ZoomLevels levels{.levels = {1, 2, 3}};
  const mln_zoom_levels raw = levels.to_c();
  CHECK(raw.level_count == 3);
  CHECK(raw.levels[2] == 3);
  CHECK(mln::ZoomLevels::from_c(raw) == levels);
}

TEST_CASE("an options field of a list sets its bit only when it holds one") {
  const mln::PaddingOptions none{};
  CHECK(none.to_c().fields == 0);
  const mln::PaddingOptions zooms{.zooms = std::vector<double>{1, 2}};
  // The list is lent to the C value, which lives no longer than the options.
  const mln_padding_options raw = zooms.to_c();
  CHECK(raw.zoom_count == 2);
  CHECK(raw.zooms[1] == 2);
}
