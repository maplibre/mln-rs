// The TurboModule's installation (install.h).

#include <functional>
#include <mutex>
#include <utility>

#include "install.h"

#include "node_api_jsi.h"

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

std::mutex mutex;
/// The environment of the app's runtime, while it's live.
std::unique_ptr<napi::Env> environment;

}  // namespace

void install(
  jsi::Runtime& runtime,
  const std::shared_ptr<facebook::react::CallInvoker>& invoker
) {
  std::scoped_lock lock(mutex);
  auto env =
    std::make_unique<napi::Env>(runtime, std::make_shared<Host>(invoker));
  runtime.global().setProperty(runtime, "__mlnNative", env->load());
  environment = std::move(env);
}

void cleanup() {
  std::scoped_lock lock(mutex);
  if (environment) {
    environment->teardown();
    environment.reset();
  }
}

}  // namespace mln::react_native
