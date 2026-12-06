// The surface registry (surfaces.h).

#include <mutex>
#include <optional>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include "surfaces.h"

namespace jsi = facebook::jsi;

namespace mln::react_native::surfaces {

namespace {

struct Entry {
  std::shared_ptr<Surface> surface;
  /// The environment that acquired the surface, while JavaScript holds it.
  std::optional<std::uintptr_t> holder;
  bool withdrawn = false;
};

std::mutex mutex;
std::unordered_map<std::int32_t, Entry> entries;
std::int32_t lastId = 0;

/// Takes the surface of an entry that both sides are done with, which the
/// caller frees outside the lock: each caller declares what it takes before
/// its lock, so that it outlives the lock.
std::shared_ptr<Surface> takeIfDone(std::int32_t id) {
  auto it = entries.find(id);
  if (it == entries.end() || it->second.holder || !it->second.withdrawn) {
    return nullptr;
  }
  auto surface = std::move(it->second.surface);
  entries.erase(it);
  return surface;
}

std::int32_t surfaceId(
  jsi::Runtime& runtime, const jsi::Value* args, std::size_t count,
  const char* function
) {
  if (count < 1 || !args[0].isNumber()) {
    throw jsi::JSError(runtime, std::string(function) + " takes a surface ID");
  }
  return static_cast<std::int32_t>(args[0].getNumber());
}

}  // namespace

std::int32_t add(std::shared_ptr<Surface> surface) {
  std::scoped_lock lock(mutex);
  auto id = ++lastId;
  entries.emplace(id, Entry{.surface = std::move(surface)});
  return id;
}

void withdraw(std::int32_t id) {
  std::shared_ptr<Surface> done;
  std::scoped_lock lock(mutex);
  auto it = entries.find(id);
  if (it == entries.end()) {
    return;
  }
  it->second.withdrawn = true;
  done = takeIfDone(id);
}

void install(jsi::Runtime& runtime, std::uintptr_t owner) {
  auto acquire = [owner](
                   jsi::Runtime& runtime, const jsi::Value&,
                   const jsi::Value* args, std::size_t count
                 ) -> jsi::Value {
    auto id = surfaceId(runtime, args, count, "acquire");
    std::shared_ptr<Surface> surface;
    {
      std::scoped_lock lock(mutex);
      auto it = entries.find(id);
      // The view may have withdrawn the surface before JavaScript heard of
      // it.
      if (it == entries.end() || it->second.withdrawn) {
        return jsi::Value::undefined();
      }
      it->second.holder = owner;
      surface = it->second.surface;
    }
    return surface->describe(runtime);
  };
  auto release = [](
                   jsi::Runtime& runtime, const jsi::Value&,
                   const jsi::Value* args, std::size_t count
                 ) -> jsi::Value {
    auto id = surfaceId(runtime, args, count, "release");
    std::shared_ptr<Surface> done;
    std::scoped_lock lock(mutex);
    auto it = entries.find(id);
    if (it != entries.end()) {
      it->second.holder.reset();
      done = takeIfDone(id);
    }
    return jsi::Value::undefined();
  };
  auto object = jsi::Object(runtime);
  object.setProperty(
    runtime, "acquire",
    jsi::Function::createFromHostFunction(
      runtime, jsi::PropNameID::forAscii(runtime, "acquire"), 1,
      std::move(acquire)
    )
  );
  object.setProperty(
    runtime, "release",
    jsi::Function::createFromHostFunction(
      runtime, jsi::PropNameID::forAscii(runtime, "release"), 1,
      std::move(release)
    )
  );
  runtime.global().setProperty(runtime, "__mlnSurfaces", object);
}

void releaseAll(std::uintptr_t owner) {
  std::vector<std::shared_ptr<Surface>> done;
  std::scoped_lock lock(mutex);
  for (auto it = entries.begin(); it != entries.end();) {
    auto& entry = it->second;
    if (entry.holder == owner) {
      entry.holder.reset();
    }
    if (!entry.holder && entry.withdrawn) {
      done.push_back(std::move(entry.surface));
      it = entries.erase(it);
    } else {
      ++it;
    }
  }
}

}  // namespace mln::react_native::surfaces
