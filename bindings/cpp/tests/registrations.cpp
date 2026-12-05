// Registrations: a host's callbacks that the library calls until it drops
// them, in a delivery queue's dispatch or on its own threads, and the
// synchronous callbacks that answer the library or that rules stand in for.

#include <array>
#include <atomic>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <memory>
#include <mutex>
#include <random>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

#include "testing.hpp"

#ifndef _WIN32
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>
#endif

namespace {

/// Logs every message on the thread that logs it, so that a callback has it
/// by the time the call that logs it returns, and leaves no callback behind.
struct SynchronousLogs {
  SynchronousLogs() { mln::logging::set_async_severity_mask({}); }
  SynchronousLogs(const SynchronousLogs&) = delete;
  SynchronousLogs& operator=(const SynchronousLogs&) = delete;
  SynchronousLogs(SynchronousLogs&&) = delete;
  SynchronousLogs& operator=(SynchronousLogs&&) = delete;
  ~SynchronousLogs() {
    mln::logging::clear_callback();
    mln::logging::set_async_severity_mask(mln::LogSeverities::default_);
  }
};

/// A log message as the callback received it.
struct Message {
  mln::LogSeverity severity;
  mln::LogEvent event;
  std::optional<std::int64_t> code;
  std::string text;
};

/// What a log handler saw. The callback holds `alive` until the library
/// destroys it.
struct Logs {
  std::vector<Message> messages;
  std::shared_ptr<int> alive = std::make_shared<int>();

  [[nodiscard]] bool destroyed() const { return alive.use_count() == 1; }

  mln::LogHandler handler(const mln::DeliveryQueue* queue) {
    return {
      .callback =
        [this, token = alive](
          mln::LogSeverity severity, mln::LogEvent event,
          std::optional<std::int64_t> code, std::string_view text
        ) { messages.push_back({severity, event, code, std::string(text)}); },
      .queue = queue,
    };
  }
};

/// A cache database file that isn't a database, which a runtime that opens
/// it logs about, as an error and a warning, before it starts an empty one.
std::string corrupt_cache() {
  const auto dir = std::filesystem::temp_directory_path() /
                   ("mln-cpp-test-" + std::to_string(std::random_device()()));
  std::filesystem::create_directories(dir);
  const auto path = dir / "cache.db";
  std::ofstream file(path, std::ios::binary);
  for (int i = 0; i < 100; ++i) file << "not a database";
  return path.string();
}

/// Opens the cache database at `path`, and waits until the runtime has.
void open_cache(const std::string& path) {
  const mln::Runtime runtime({.cache_path = path});
  testing::Awaited<void> packed;
  runtime.run_cache_database_operation(
    mln::CacheDatabaseOperation::pack, packed.completion()
  );
  packed.wait().value();
}

}  // namespace

TEST_CASE("a registration's calls arrive in order in its queue's dispatch") {
  const SynchronousLogs synchronous;
  testing::Loop loop;
  Logs logs;
  mln::logging::set_callback(logs.handler(&loop.queue()));
  open_cache(corrupt_cache());
  mln::logging::clear_callback();
  CHECK(logs.messages.empty());
  loop.run_until([&] { return logs.destroyed(); });

  std::vector<Message> database;
  for (const Message& message : logs.messages) {
    if (message.event == mln::LogEvent::database) database.push_back(message);
  }
  REQUIRE(database.size() == 2);
  CHECK(database[0].severity == mln::LogSeverity::error);
  CHECK(database[1].severity == mln::LogSeverity::warning);
  CHECK(database[0].text.find("file is not a database") != std::string::npos);
  // A database error's code is SQLite's: SQLITE_NOTADB.
  CHECK(database[0].code == 26);
}

TEST_CASE("replacing and clearing a handler destroys each once, in its queue") {
  const testing::Loop loop;
  Logs first;
  Logs second;
  mln::logging::set_callback(first.handler(&loop.queue()));
  mln::logging::set_callback(second.handler(&loop.queue()));
  mln::logging::clear_callback();
  mln::logging::clear_callback();
  CHECK_FALSE(first.destroyed());
  CHECK_FALSE(second.destroyed());
  loop.queue().dispatch();
  CHECK(first.destroyed());
  CHECK(second.destroyed());
}

TEST_CASE("a queue's release drops the calls that wait in it") {
  const SynchronousLogs synchronous;
  Logs logs;
  {
    const mln::DeliveryQueue queue;
    mln::logging::set_callback(logs.handler(&queue));
    open_cache(corrupt_cache());
    mln::logging::clear_callback();
  }
  CHECK(logs.messages.empty());
  CHECK(logs.destroyed());
}

TEST_CASE("a handler on a released queue fails, and is dropped") {
  mln_delivery_queue handle{};
  {
    const mln::DeliveryQueue queue;
    handle = queue.handle();
  }
  // A queue that names the released handle, which it gives up again rather
  // than release it twice.
  mln::DeliveryQueue stale(mln::adopt, handle);
  Logs logs;
  try {
    mln::logging::set_callback(logs.handler(&stale));
    FAIL("the handler was set");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::invalid_state);
  }
  CHECK(logs.destroyed());
  CHECK(logs.messages.empty());
  static_cast<void>(std::move(stale).into_handle());
}

TEST_CASE("a registration in the options of a refused call is dropped once") {
  int locks = 0;
  const auto alive = std::make_shared<int>();
  const std::vector<std::uint8_t> short_uuid(7);
  try {
    static_cast<void>(mln::GpuDevice::create({
      .adapter_uuid = short_uuid,
      .queue_lock =
        mln::QueueLock{.callback = [&locks, alive](bool /*locked*/) {
          ++locks;
        }},
    }));
    FAIL("the device was created");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::invalid_argument);
  }
  CHECK(alive.use_count() == 1);
  CHECK(locks == 0);
}

TEST_CASE("a log callback receives the library's arguments as C++ values") {
  Logs logs;
  mln::LogHandler handler = logs.handler(nullptr);
  handler.platform_severities = mln::LogSeverity::error;
  // The C registration, called as the library calls it.
  std::optional<mln_log_handler> raw;
  {
    mln::Arena arena;
    raw = handler.to_c(arena);
    arena.commit();
  }
  handler = {};
  CHECK(raw->platform_severities == 0b1000);
  const std::string_view text = "tile parsed";
  const std::int64_t code = 17;
  raw->callback(
    raw->user_data, MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_PARSE_TILE, &code,
    {text.data(), text.size()}
  );
  // A null code is none, and a value that this binding doesn't name still
  // arrives.
  raw->callback(
    raw->user_data, MLN_LOG_SEVERITY_ERROR, static_cast<mln_log_event>(99),
    nullptr, {nullptr, 0}
  );
  REQUIRE(logs.messages.size() == 2);
  CHECK(logs.messages[0].severity == mln::LogSeverity::warning);
  CHECK(logs.messages[0].event == mln::LogEvent::parse_tile);
  CHECK(logs.messages[0].code == 17);
  CHECK(logs.messages[0].text == text);
  CHECK(logs.messages[1].severity == mln::LogSeverity::error);
  CHECK(static_cast<std::uint32_t>(logs.messages[1].event) == 99);
  CHECK_FALSE(logs.messages[1].code);
  CHECK(logs.messages[1].text.empty());
  CHECK_FALSE(logs.destroyed());
  raw->release_user_data(raw->user_data);
  CHECK(logs.destroyed());
}

#ifdef _WIN32

TEST_CASE("a synchronous callback answers the library with its result") {
  MLN_SKIP("the tests' HTTP server serves POSIX sockets only");
}

#else

namespace {

/// An HTTP server on the loopback interface that answers each request with
/// an empty style, and records the requests' targets.
class Server {
 public:
  Server() : listener_(socket(AF_INET, SOCK_STREAM, 0)) {
    REQUIRE(listener_ >= 0);
    sockaddr_in address{};
    address.sin_family = AF_INET;
    REQUIRE(inet_pton(AF_INET, "127.0.0.1", &address.sin_addr) == 1);
    auto* const generic = reinterpret_cast<sockaddr*>(&address);
    REQUIRE(bind(listener_, generic, sizeof(address)) == 0);
    REQUIRE(listen(listener_, 16) == 0);
    socklen_t length = sizeof(address);
    REQUIRE(getsockname(listener_, generic, &length) == 0);
    // The port, in network byte order.
    std::array<unsigned char, 2> port{};
    std::memcpy(port.data(), &address.sin_port, port.size());
    port_ = std::to_string((port[0] * 256) + port[1]);
    thread_ = std::thread([this] { serve(); });
  }

  Server(const Server&) = delete;
  Server& operator=(const Server&) = delete;
  Server(Server&&) = delete;
  Server& operator=(Server&&) = delete;

  ~Server() {
    stopping_ = true;
    // A connection wakes the accept, which then sees the stop.
    const int waker = socket(AF_INET, SOCK_STREAM, 0);
    sockaddr_in address{};
    address.sin_family = AF_INET;
    inet_pton(AF_INET, "127.0.0.1", &address.sin_addr);
    address.sin_port = port_network_order();
    CHECK(
      connect(waker, reinterpret_cast<sockaddr*>(&address), sizeof(address)) ==
      0
    );
    thread_.join();
    close(waker);
    close(listener_);
  }

  [[nodiscard]] std::string url(std::string_view path) const {
    return "http://127.0.0.1:" + port_ + std::string(path);
  }

  /// The targets of the requests so far.
  [[nodiscard]] std::vector<std::string> targets() const {
    const std::scoped_lock lock(mutex_);
    return targets_;
  }

 private:
  [[nodiscard]] in_port_t port_network_order() const {
    const int port = std::stoi(port_);
    const std::array<unsigned char, 2> bytes{
      static_cast<unsigned char>(port / 256),
      static_cast<unsigned char>(port % 256)
    };
    in_port_t value = 0;
    std::memcpy(&value, bytes.data(), bytes.size());
    return value;
  }

  void serve() {
    while (true) {
      const int client = accept(listener_, nullptr, nullptr);
      if (client < 0 || stopping_) {
        if (client >= 0) close(client);
        return;
      }
      std::string request;
      std::array<char, 4096> buffer{};
      while (request.find("\r\n\r\n") == std::string::npos) {
        const ssize_t read = recv(client, buffer.data(), buffer.size(), 0);
        if (read <= 0) break;
        request.append(buffer.data(), static_cast<std::size_t>(read));
      }
      const std::size_t start = request.find(' ') + 1;
      {
        const std::scoped_lock lock(mutex_);
        targets_.push_back(
          request.substr(start, request.find(' ', start) - start)
        );
      }
      const std::string_view body = R"({"version":8,"sources":{},"layers":[]})";
      const std::string response =
        "HTTP/1.1 200 OK\r\nContent-Type: "
        "application/json\r\nContent-Length: " +
        std::to_string(body.size()) + "\r\nConnection: close\r\n\r\n" +
        std::string(body);
      send(client, response.data(), response.size(), 0);
      close(client);
    }
  }

  int listener_ = -1;
  std::string port_;
  std::atomic<bool> stopping_ = false;
  mutable std::mutex mutex_;
  std::vector<std::string> targets_;
  std::thread thread_;
};

/// The targets that the server receives for the style that a map loads from
/// its `/style.json`, through the runtime's resource transform.
std::vector<std::string> style_targets(
  const mln::ResourceTransform& transform
) {
  const Server server;
  const mln::Runtime runtime;
  runtime.set_resource_transform(transform);
  testing::Awaited<void> created;
  const mln::Map map = runtime.create_map(
    {.initial_extent = {.width = 64, .height = 32, .scale_factor = 1}},
    created.completion()
  );
  created.wait().value();
  testing::Awaited<mln::MapUpdate> styled;
  map.set_style_url(server.url("/style.json"), styled.completion());
  styled.wait().value();
  return server.targets();
}

}  // namespace

TEST_CASE("a synchronous callback answers the library with its result") {
  CHECK(
    style_targets({
      .callback = [](mln::ResourceKind kind, std::string_view url)
        -> std::optional<std::string> {
        if (kind != mln::ResourceKind::style) return std::nullopt;
        return std::string(url) + "?key=abc";
      },
    }) == std::vector<std::string>{"/style.json?key=abc"}
  );
  // None keeps the URL.
  CHECK(
    style_targets({
      .callback = [](mln::ResourceKind, std::string_view)
        -> std::optional<std::string> { return std::nullopt; },
    }) == std::vector<std::string>{"/style.json"}
  );
}

TEST_CASE(
  "an exception from a synchronous callback leaves the default answer"
) {
  CHECK(
    style_targets({
      .callback =
        [](mln::ResourceKind, std::string_view) -> std::optional<std::string> {
        throw std::runtime_error("the host failed");
      },
    }) == std::vector<std::string>{"/style.json"}
  );
}

TEST_CASE("rules stand in for a registration's callback") {
  CHECK(
    style_targets({
      .rules = {{
        .kinds = mln::ResourceKind::style,
        .flags = mln::UrlMatchFlags::glob,
        .url = "http://127.0.0.1:**/style.json",
        .parameters = {{.name = "key", .value = "abc"}},
      }},
    }) == std::vector<std::string>{"/style.json?key=abc"}
  );
}

#endif
