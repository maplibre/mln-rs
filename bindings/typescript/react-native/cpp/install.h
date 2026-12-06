// The TurboModule's work, which its iOS and Android halves share: it
// installs the binding's native module in React Native's runtime, and tears
// it down before React Native destroys the runtime.

#ifndef MLN_REACT_NATIVE_INSTALL_H
#define MLN_REACT_NATIVE_INSTALL_H

#include <cstdint>
#include <memory>

#include <ReactCommon/CallInvoker.h>
#include <jsi/jsi.h>

namespace mln::react_native {

/// Loads mln_js into `runtime`, over Node-API on JSI, as
/// `globalThis.__mlnNative`, with `invoker` running the work that the
/// library's threads hand back on the JavaScript thread, as the environment
/// of `owner`, a key unique to the module instance, and installs the surface
/// registry's functions (surfaces.h). Runs on the JavaScript thread, as React
/// Native loads the module.
void install(
  facebook::jsi::Runtime& runtime,
  const std::shared_ptr<facebook::react::CallInvoker>& invoker,
  std::uintptr_t owner
);

/// Tears down the environment that `owner` installed, if any, while its
/// runtime is live, as React Native invalidates the module instance on its
/// JavaScript thread before it destroys the runtime, such as on a reload.
/// The library's objects end, and it calls no callback after, and the
/// surfaces that the environment holds are released. Other instances'
/// environments stay.
void cleanup(std::uintptr_t owner);

}  // namespace mln::react_native

#endif
