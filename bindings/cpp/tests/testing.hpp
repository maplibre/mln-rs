// What the binding's tests share: events that a test waits on, completions
// that it awaits, a host's loop over a delivery queue, and maps to render.

#ifndef MLN_CPP_TESTS_TESTING_HPP
#define MLN_CPP_TESTS_TESTING_HPP

#include <array>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <memory>
#include <mutex>
#include <optional>
#include <string_view>
#include <utility>

#include <doctest/doctest.h>
#include <maplibre_native.hpp>

namespace testing {

/// Ends the test as skipped, for a capability that the machine lacks: CTest
/// reads the line as a skip.
#define MLN_SKIP(reason)                             \
  do {                                               \
    std::printf("mln-test-skipped: %s\n", (reason)); \
    std::fflush(stdout);                             \
    return;                                          \
  } while (false)

/// How long a test waits for the library before it fails.
inline constexpr std::chrono::seconds patience{60};

/// An event that any thread sets and a test waits for.
class Event {
 public:
  void set() {
    {
      const std::scoped_lock lock(mutex_);
      set_ = true;
    }
    changed_.notify_all();
  }

  /// Waits until the event is set, then resets it.
  void wait() {
    std::unique_lock lock(mutex_);
    REQUIRE(changed_.wait_for(lock, patience, [this] { return set_; }));
    set_ = false;
  }

 private:
  std::mutex mutex_;
  std::condition_variable changed_;
  bool set_ = false;
};

/// The result of a completion, which runs on a library thread, that a test
/// waits for.
template <class T>
class Awaited {
 public:
  Awaited() = default;
  Awaited(const Awaited&) = delete;
  Awaited& operator=(const Awaited&) = delete;
  Awaited(Awaited&&) = delete;
  Awaited& operator=(Awaited&&) = delete;
  ~Awaited() = default;

  /// A completion that stores its result here.
  mln::Completion<T> completion() {
    return [state = state_](mln::Result<T> result) {
      {
        const std::scoped_lock lock(state->mutex);
        state->result.emplace(std::move(result));
      }
      state->done.notify_all();
    };
  }

  /// Waits for the result.
  mln::Result<T> wait() {
    std::unique_lock lock(state_->mutex);
    REQUIRE(state_->done.wait_for(lock, patience, [this] {
      return state_->result.has_value();
    }));
    return std::move(state_->result).value();
  }

 private:
  // Shared with the completion, which a failed call can destroy after the
  // test returns.
  struct State {
    std::mutex mutex;
    std::condition_variable done;
    std::optional<mln::Result<T>> result;
  };
  std::shared_ptr<State> state_ = std::make_shared<State>();
};

/// A host's loop: a delivery queue whose wake sets an event, which the loop
/// waits for before it dispatches the queue.
class Loop {
 public:
  Loop() : queue_([this] { wake(); }) {}

  [[nodiscard]] const mln::DeliveryQueue& queue() const { return queue_; }

  /// Dispatches the queue after each wake until `done` holds.
  template <class Done>
  void run_until(Done done) {
    while (!done()) {
      woken_.wait();
      queue_.dispatch();
    }
  }

  [[nodiscard]] int wakes() const {
    const std::scoped_lock lock(mutex_);
    return wakes_;
  }

 private:
  void wake() {
    {
      const std::scoped_lock lock(mutex_);
      ++wakes_;
    }
    woken_.set();
  }

  mutable std::mutex mutex_;
  int wakes_ = 0;
  Event woken_;
  mln::DeliveryQueue queue_;
};

/// A map's style: a red background.
inline constexpr std::string_view red_style =
  R"({"version":8,"sources":{},"layers":[)"
  R"({"id":"bg","type":"background","paint":{"background-color":"red"}}]})";

/// A map's style: a red background with the western hemisphere filled blue,
/// from inline GeoJSON, so that the map loads nothing over the network.
inline constexpr std::string_view west_blue_style =
  R"({"version":8,"sources":{"west":{"type":"geojson","data":{"type":"Polygon",)"
  R"("coordinates":[[[-180,-85],[0,-85],[0,85],[-180,85],[-180,-85]]]}}},)"
  R"("layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},)"
  R"({"id":"west","type":"fill","source":"west",)"
  R"("paint":{"fill-color":"blue","fill-antialias":false}}]})";

/// A map of `style`, 64 by 32 logical pixels, in `mode`.
inline mln::Map styled_map(
  const mln::Runtime& runtime, std::string_view style,
  mln::MapMode mode = mln::MapMode::continuous
) {
  Awaited<void> created;
  mln::Map map = runtime.create_map(
    {.initial_extent = {.width = 64, .height = 32, .scale_factor = 1},
     .map_mode = mode},
    created.completion()
  );
  created.wait().value();
  Awaited<mln::MapUpdate> styled;
  map.set_style_json(style, styled.completion());
  styled.wait().value();
  return map;
}

/// The 64 by 32 offscreen target of the maps above.
inline mln::RenderTarget offscreen() {
  return mln::RenderTarget::Offscreen{
    {.logical_size = {.width = 64, .height = 32}}
  };
}

/// Wakes that set an event, which a test waits for. The wakes share the
/// event, so a session that ends after the test can still call them.
class Wakes {
 public:
  [[nodiscard]] mln::Wake wake() const {
    return [event = event_] { event->set(); };
  }

  void wait() const { event_->wait(); }

 private:
  std::shared_ptr<Event> event_ = std::make_shared<Event>();
};

/// A pixel's premultiplied red, green, blue and alpha.
using Pixel = std::array<std::uint8_t, 4>;

/// The pixel of `image` at `x` and `y`.
inline Pixel pixel_at(
  const mln::PremultipliedRgba8Image& image, std::uint32_t x, std::uint32_t y
) {
  const std::size_t at = (std::size_t{y} * image.stride) + (std::size_t{x} * 4);
  REQUIRE(at + 4 <= image.pixels.size());
  return {
    image.pixels[at], image.pixels[at + 1], image.pixels[at + 2],
    image.pixels[at + 3]
  };
}

inline constexpr Pixel red{255, 0, 0, 255};
inline constexpr Pixel blue{0, 0, 255, 255};

/// The texture of `session`, read back.
inline mln::PremultipliedRgba8Image read_texture(
  const mln::RenderSession& session
) {
  Awaited<mln::PremultipliedRgba8Image> read;
  session.read_texture(read.completion());
  return read.wait().value();
}

/// The still image of `map`, a static map of 64 by 32 logical pixels, which
/// a session renders offscreen on a library thread, without a device.
inline mln::PremultipliedRgba8Image render_still(const mln::Map& map) {
  Awaited<void> attached;
  const mln::RenderSession session = map.attach(
    offscreen(), nullptr, {.driver = mln::RenderDriverKind::core_worker},
    attached.completion()
  );
  attached.wait().value();
  // The image waits for the map's sources' tiles, which the library's
  // threads make while this one waits.
  Awaited<void> still;
  map.request_still_image(still.completion());
  still.wait().value();
  return read_texture(session);
}

}  // namespace testing

#endif  // MLN_CPP_TESTS_TESTING_HPP
