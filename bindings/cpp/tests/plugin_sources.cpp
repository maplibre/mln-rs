// Plugin sources: source types whose tiles a host's callback fetches.

#include <atomic>
#include <memory>
#include <string>

#include "testing.hpp"

TEST_CASE("a source type's options reach the library") {
  const mln::RegistryBuilder builder;
  const mln::PluginSourceHandler handler{.callback = [](auto&&...) {}};
  // A buffer this wide overflows a 512 pixel tile's coordinates.
  try {
    builder.register_source_type(
      {.name = "test.cpp-source",
       .kind = mln::PluginSourceKindOptions::Geometry{{.buffer = 70000}}},
      handler
    );
    FAIL("the source type was registered");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::invalid_argument);
  }
  const mln::PluginSourceTypeOptions fits{
    .name = "test.cpp-source",
    .kind = mln::PluginSourceKindOptions::Geometry{{.buffer = 64}},
  };
  builder.register_source_type(fits, handler);
  try {
    builder.register_source_type(fits, handler);
    FAIL("the source type was registered twice");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::already_exists);
  }
}

TEST_CASE("a map draws the tiles that a plugin source's callback delivers") {
  // The callback runs on the library's threads, and the library destroys it
  // once the registry and the maps that use it are gone.
  const auto fetches = std::make_shared<std::atomic<int>>(0);
  const mln::RegistryBuilder builder;
  builder.register_builtins();
  builder.register_source_type(
    {.name = "test.cpp-source",
     .kind = mln::PluginSourceKindOptions::Geometry{}},
    {.callback = [fetches](
                   const mln::PluginTileFetchInfo& info,
                   mln::TileRequest request
                 ) {
      ++*fetches;
      CHECK(info.source_id == "west");
      // The western hemisphere, in every tile.
      std::move(request).deliver(
        mln::PluginTileResponse::GeoJson{{
          .json = R"({"type":"Polygon","coordinates":)"
                  R"([[[-180,-85],[0,-85],[0,85],[-180,85],[-180,-85]]]})",
        }}
      );
    }}
  );
  const mln::Registry registry = builder.build();
  const mln::Runtime runtime({.registry = registry});
  const mln::Map map = testing::styled_map(
    runtime,
    R"({"version":8,"sources":{"west":{"type":"test.cpp-source"}},)"
    R"("layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},)"
    R"({"id":"west","type":"fill","source":"west",)"
    R"("paint":{"fill-color":"blue","fill-antialias":false}}]})",
    mln::MapMode::static_
  );
  const mln::PremultipliedRgba8Image image = testing::render_still(map);
  CHECK(*fetches > 0);
  CHECK(testing::pixel_at(image, 16, 16) == testing::blue);
  CHECK(testing::pixel_at(image, 48, 16) == testing::red);
}
