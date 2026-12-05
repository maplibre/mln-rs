// A process that exits with the library's objects and callbacks live, in the
// way that its argument names, which CTest runs once for each way: the
// process must exit with status 0 rather than hang or crash.

#include <cstdio>
#include <filesystem>
#include <fstream>
#include <random>
#include <string>
#include <string_view>
#include <vector>

#include <maplibre_native.hpp>

namespace {

/// A cache database file that isn't a database, which a runtime that opens
/// it logs about.
std::string corrupt_cache() {
  const auto dir = std::filesystem::temp_directory_path() /
                   ("mln-cpp-exit-" + std::to_string(std::random_device()()));
  std::filesystem::create_directories(dir);
  const auto path = dir / "cache.db";
  std::ofstream file(path, std::ios::binary);
  for (int i = 0; i < 100; ++i) file << "not a database";
  return path.string();
}

/// Objects of static storage, which the process destroys as it exits.
// NOLINTBEGIN(cppcoreguidelines-avoid-non-const-global-variables)
std::vector<mln::Runtime> runtimes;
std::vector<mln::DeliveryQueue> queues;
// NOLINTEND(cppcoreguidelines-avoid-non-const-global-variables)

mln::LogHandler ignored_logs(const mln::DeliveryQueue* queue) {
  return {.callback = [](auto&&...) {}, .queue = queue};
}

}  // namespace

int main(int argc, char** argv) {
  const std::vector<std::string_view> args(argv, argv + argc);
  if (args.size() != 2) {
    std::fputs("usage: maplibre_native_cpp_exit <case>\n", stderr);
    return 2;
  }
  const std::string_view way = args[1];
  const std::string cache = corrupt_cache();
  if (way == "objects") {
    // Live objects of static storage, and a runtime whose handle nothing
    // owns.
    for (int i = 0; i < 8; ++i) runtimes.emplace_back(mln::RuntimeOptions{});
    static_cast<void>(mln::Runtime({.cache_path = cache}).into_handle());
  } else if (way == "queued-calls") {
    // Calls that wait in a queue that nobody dispatches.
    mln::logging::set_async_severity_mask({});
    queues.emplace_back();
    mln::logging::set_callback(ignored_logs(&queues.back()));
    runtimes.emplace_back(mln::RuntimeOptions{.cache_path = cache});
  } else if (way == "pending-completions") {
    // A completion in a queue that nobody dispatches, and one that the
    // library hasn't called yet.
    queues.emplace_back();
    runtimes.emplace_back(mln::RuntimeOptions{.cache_path = cache});
    runtimes.back().run_cache_database_operation(
      mln::CacheDatabaseOperation::pack,
      {queues.back(), [](const mln::Result<void>&) {}}
    );
    runtimes.back().run_cache_database_operation(
      mln::CacheDatabaseOperation::pack, [](const mln::Result<void>&) {}
    );
  } else if (way == "thread-logs") {
    // Logs from the library's threads as it exits.
    mln::logging::set_async_severity_mask(mln::LogSeverities::all);
    mln::logging::set_callback(ignored_logs(nullptr));
    for (int i = 0; i < 8; ++i) {
      mln::Runtime runtime({.cache_path = cache});
      runtime.dispose();
      runtimes.push_back(std::move(runtime));
    }
  } else {
    std::fprintf(
      stderr, "no case %.*s\n", static_cast<int>(way.size()), way.data()
    );
    return 2;
  }
  return 0;
}
