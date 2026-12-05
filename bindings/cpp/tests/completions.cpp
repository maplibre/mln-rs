// Completions: the result of asynchronous work, which runs in a delivery
// queue's dispatch or on a library thread, once, and is then destroyed.

#include <filesystem>
#include <memory>
#include <random>
#include <string>
#include <thread>

#include "testing.hpp"

namespace {

/// What a completion saw. The completion holds `alive` until the library
/// destroys it.
struct Outcome {
  int completions = 0;
  std::optional<mln::Errc> error;
  std::thread::id thread;
  std::shared_ptr<int> alive = std::make_shared<int>();

  [[nodiscard]] bool destroyed() const { return alive.use_count() == 1; }

  mln::Completion<void> completion(const testing::Loop& loop) {
    return {loop.queue(), callback()};
  }

  mln::Completion<void> completion() { return callback(); }

 private:
  std::function<void(mln::Result<void>)> callback() {
    return [this, token = alive](const mln::Result<void>& result) {
      ++completions;
      thread = std::this_thread::get_id();
      if (const mln::Error* failure = result.error()) error = failure->errc();
    };
  }
};

/// A path for a cache database in a new directory.
std::string cache_path() {
  const auto dir = std::filesystem::temp_directory_path() /
                   ("mln-cpp-test-" + std::to_string(std::random_device()()));
  std::filesystem::create_directories(dir);
  return (dir / "cache.db").string();
}

}  // namespace

TEST_CASE("a completion runs in its queue's dispatch, then is destroyed") {
  testing::Loop loop;
  const mln::Runtime runtime({.cache_path = cache_path()});
  Outcome packed;
  runtime.run_cache_database_operation(
    mln::CacheDatabaseOperation::pack, packed.completion(loop)
  );
  loop.run_until([&] { return packed.destroyed(); });
  CHECK(packed.completions == 1);
  CHECK_FALSE(packed.error);
  CHECK(packed.thread == std::this_thread::get_id());

  Outcome released;
  runtime.release(released.completion(loop));
  loop.run_until([&] { return released.destroyed(); });
  CHECK(released.completions == 1);
  CHECK_FALSE(released.error);
  CHECK(loop.wakes() > 0);

  // The runtime is gone, so a second release fails, and destroys its
  // completion before it returns, without calling it.
  Outcome again;
  CHECK_THROWS_AS(runtime.release(again.completion(loop)), mln::Error);
  CHECK(again.completions == 0);
  CHECK(again.destroyed());
}

TEST_CASE("a completion without a queue runs on a library thread") {
  const mln::Runtime runtime;
  testing::Event done;
  std::thread::id thread;
  runtime.release([&](const mln::Result<void>& result) {
    CHECK(result.has_value());
    thread = std::this_thread::get_id();
    done.set();
  });
  done.wait();
  CHECK(thread != std::this_thread::get_id());
}

TEST_CASE("a command without a completion runs without reporting") {
  const mln::Runtime runtime;
  const mln::Map map =
    testing::styled_map(runtime, testing::red_style, mln::MapMode::static_);
  map.set_style_layer_property("bg", "visibility", R"("none")");
  testing::Awaited<std::optional<std::string>> visibility;
  map.get_style_layer_property("bg", "visibility", visibility.completion());
  CHECK(visibility.wait().value() == R"("none")");
}

TEST_CASE("a completion's value arrives as its C++ value") {
  const mln::Runtime runtime;
  const mln::Map map =
    testing::styled_map(runtime, testing::red_style, mln::MapMode::static_);

  testing::Awaited<std::vector<mln::StyleLayerInfo>> layers;
  map.list_style_layers(layers.completion());
  const std::vector<mln::StyleLayerInfo> listed = layers.wait().value();
  REQUIRE(listed.size() == 1);
  CHECK(listed[0].id == "bg");

  testing::Awaited<std::optional<mln::StyleLayerInfo>> missing;
  map.get_style_layer("no-such-layer", missing.completion());
  CHECK_FALSE(missing.wait().value().has_value());

  testing::Awaited<std::string> url;
  map.get_style_url(url.completion());
  CHECK(url.wait().value().empty());
}

TEST_CASE(
  "a completion receives a value or an error as the library reports it"
) {
  // The C completions, called as the library calls them.
  mln::Arena arena;
  std::optional<mln::StyleExpressionInfo> info;
  const mln_completion info_completion =
    mln::Completion<mln::StyleExpressionInfo>(
      [&](const mln::Result<mln::StyleExpressionInfo>& outcome) {
        if (outcome) info = *outcome;
      }
    ).to_c(arena);
  mln_style_expression_info raw_info{};
  raw_info.size = sizeof(raw_info);
  raw_info.is_zoom_constant = true;
  mln_completion_result result{};
  result.size = sizeof(result);
  result.status = MLN_STATUS_OK;
  result.value = &raw_info;
  result.value_size = sizeof(raw_info);
  result.value_count = 1;
  info_completion.callback(info_completion.user_data, &result);
  REQUIRE(info);
  CHECK(info.value().is_zoom_constant);
  CHECK_FALSE(info.value().is_feature_constant);

  std::optional<mln::Errc> error;
  std::string message;
  const mln_completion size_completion =
    mln::Completion<std::uint64_t>(
      [&](const mln::Result<std::uint64_t>& outcome) {
        REQUIRE(outcome.error() != nullptr);
        error = outcome.error()->errc();
        message = outcome.error()->message();
      }
    ).to_c(arena);
  const std::string_view failure = "the runtime was released";
  result = {};
  result.size = sizeof(result);
  result.status = MLN_STATUS_CANCELLED;
  result.diagnostic = {failure.data(), failure.size()};
  size_completion.callback(size_completion.user_data, &result);
  CHECK(error == mln::Errc::cancelled);
  CHECK(message == failure);

  // A result without the value that the work promises fails.
  bool failed = false;
  const mln_completion empty =
    mln::Completion<std::uint64_t>(
      [&](const mln::Result<std::uint64_t>& outcome) {
        failed = outcome.error() != nullptr &&
                 outcome.error()->errc() == mln::Errc::failed;
      }
    ).to_c(arena);
  result = {};
  result.size = sizeof(result);
  result.status = MLN_STATUS_OK;
  empty.callback(empty.user_data, &result);
  CHECK(failed);
  // The arena that wasn't committed destroys the callbacks, as a failed call
  // does.
}
