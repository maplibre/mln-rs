// The TurboModule's installation (install.h).

#include <cstdint>
#include <functional>
#include <mutex>
#include <unordered_map>
#include <utility>

#include "install.h"

#include "node_api_jsi.h"
#include "surfaces.h"

namespace jsi = facebook::jsi;

namespace mln::react_native {

namespace {

/// React Native as the environment's host: its CallInvoker runs the tasks,
/// and its runtime the microtasks after each.
class Host final : public napi::Host {
 public:
  explicit Host(std::shared_ptr<facebook::react::CallInvoker> invoker)
      : invoker_(std::move(invoker)) {}

  void post(std::function<void()> task) override {
    invoker_->invokeAsync([task = std::move(task)](jsi::Runtime&) { task(); });
  }

  void uncaught(jsi::Runtime& runtime, const jsi::Value& error) override {
    // Thrown again in a task of its own, which React Native reports as it
    // reports any uncaught error.
    auto thrown = std::make_shared<jsi::Value>(runtime, error);
    invoker_->invokeAsync([thrown](jsi::Runtime& runtime) {
      throw jsi::JSError(runtime, jsi::Value(runtime, *thrown));
    });
  }

 private:
  std::shared_ptr<facebook::react::CallInvoker> invoker_;
};

/// An environment that a module instance installed, in its runtime.
struct Installed {
  jsi::Runtime* runtime;
  std::unique_ptr<napi::Env> env;
};

std::mutex mutex;
/// The environment of each module instance, by its owner key, while its
/// runtime is live. A reload makes a new instance in a new runtime, whose
/// installation may come before the old instance's cleanup.
std::unordered_map<std::uintptr_t, Installed> environments;

}  // namespace

void install(
  jsi::Runtime& runtime,
  const std::shared_ptr<facebook::react::CallInvoker>& invoker,
  std::uintptr_t owner
) {
  auto env =
    std::make_unique<napi::Env>(runtime, std::make_shared<Host>(invoker));
  runtime.global().setProperty(runtime, "__mlnNative", env->load());
  surfaces::install(runtime, owner);
  Installed previous{nullptr, nullptr};
  {
    std::scoped_lock lock(mutex);
    auto& slot = environments[owner];
    previous = std::move(slot);
    slot = Installed{&runtime, std::move(env)};
  }
  if (previous.env) {
    // An instance that installs again ends its earlier environment. Only
    // one in this runtime may call into it: another runtime's may be gone,
    // or busy on its own thread.
    previous.env->teardown(previous.runtime == &runtime);
  }
}

void cleanup(std::uintptr_t owner) {
  surfaces::releaseAll(owner);
  std::unique_ptr<napi::Env> env;
  {
    std::scoped_lock lock(mutex);
    auto installed = environments.find(owner);
    if (installed == environments.end()) {
      return;
    }
    env = std::move(installed->second.env);
    environments.erase(installed);
  }
  if (env) {
    env->teardown();
  }
}

}  // namespace mln::react_native
