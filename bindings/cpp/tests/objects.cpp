// Objects: each owns its C handle, moves but doesn't copy, and tears the
// handle down once.

#include <thread>
#include <type_traits>
#include <utility>

#include "testing.hpp"

static_assert(!std::is_copy_constructible_v<mln::Runtime>);
static_assert(!std::is_copy_assignable_v<mln::Runtime>);
static_assert(std::is_nothrow_move_constructible_v<mln::Runtime>);
static_assert(std::is_nothrow_move_assignable_v<mln::Runtime>);
// An object that only the library makes has no public constructor but the
// one that adopts a handle.
static_assert(!std::is_default_constructible_v<mln::Map>);
static_assert(std::is_constructible_v<mln::Map, mln::Adopt, mln_map>);

TEST_CASE("an object is its handle, which a move takes along") {
  mln::Runtime runtime;
  const mln_runtime handle = runtime.handle();
  CHECK(handle != mln_runtime{});
  mln::Runtime moved = std::move(runtime);
  CHECK(moved.handle() == handle);

  mln::Runtime other;
  CHECK(other.handle() != handle);
  other = std::move(moved);
  CHECK(other.handle() == handle);
}

TEST_CASE("a handle given up and adopted again stays live") {
  mln::Runtime runtime;
  const mln_runtime handle = std::move(runtime).into_handle();
  const mln::Runtime adopted(mln::adopt, handle);
  const mln::Map map =
    testing::styled_map(adopted, testing::red_style, mln::MapMode::static_);
  CHECK(map.get_snapshot().view.extent.width == 64);
}

TEST_CASE("an object held in a value borrows the handle") {
  const mln::RegistryBuilder builder;
  builder.register_builtins();
  const mln::Registry registry = builder.build();
  const mln::RuntimeOptions options{.registry = registry};
  CHECK((*options.registry)->handle() == registry.handle());
  // The options don't own the registry, so a copy names it too.
  mln::RuntimeOptions copy = options;
  copy.user_agent = "test";
  CHECK(copy.registry == options.registry);
  const mln::Runtime runtime(copy);
}

TEST_CASE("a release tears an object down in order, then completes") {
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(runtime, testing::red_style);
  testing::Awaited<void> map_released;
  map.release(map_released.completion());
  map_released.wait().value();
  testing::Awaited<void> runtime_released;
  runtime.release(runtime_released.completion());
  runtime_released.wait().value();
  // The handles are gone, which the destructors' disposes find, and do
  // nothing.
}

TEST_CASE("a dispose after any teardown does nothing") {
  SUBCASE("after a release") {
    const mln::Runtime runtime;
    testing::Awaited<void> released;
    runtime.release(released.completion());
    released.wait().value();
    runtime.dispose();
    runtime.dispose();
  }
  SUBCASE("after a dispose") {
    const mln::Runtime runtime;
    runtime.dispose();
    runtime.dispose();
  }
}

TEST_CASE("a release without a callback drops its result") {
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(runtime, testing::red_style);
  map.release({});
  // The runtime's release completes after its map's.
  testing::Awaited<void> runtime_released;
  runtime.release(runtime_released.completion());
  runtime_released.wait().value();
}

TEST_CASE("a second release fails, and drops its completion uncalled") {
  const mln::Runtime runtime;
  testing::Awaited<void> released;
  runtime.release(released.completion());
  released.wait().value();

  bool called = false;
  CHECK_THROWS_AS(
    runtime.release([&](const mln::Result<void>&) { called = true; }),
    mln::Error
  );
  CHECK_FALSE(called);
}

TEST_CASE("destroying a map or runtime on any thread returns") {
  mln::Runtime runtime;
  mln::Map map = testing::styled_map(runtime, testing::red_style);
  std::thread([moved = std::move(map)] {}).join();
  std::thread([moved = std::move(runtime)] {}).join();
}
