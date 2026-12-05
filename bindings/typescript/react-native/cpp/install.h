// The TurboModule's work, which its iOS and Android halves share: it
// installs the binding's native module in React Native's runtime, and tears
// it down before React Native destroys the runtime.

#ifndef MLN_REACT_NATIVE_INSTALL_H
#define MLN_REACT_NATIVE_INSTALL_H

#include <memory>

#include <ReactCommon/CallInvoker.h>
#include <jsi/jsi.h>

namespace mln::react_native {

/// Loads mln_js into `runtime`, over Node-API on JSI, as
/// `globalThis.__mlnNative`, with `invoker` running the work that the
/// library's threads hand back on the JavaScript thread. Runs on the
/// JavaScript thread, as React Native loads the module.
void install(
  facebook::jsi::Runtime& runtime,
  const std::shared_ptr<facebook::react::CallInvoker>& invoker
);

/// Tears the module's environment down, while the runtime is live, as React
/// Native invalidates the module on the JavaScript thread before it destroys
/// the runtime, such as on a reload. The library's objects end, and it calls
/// no callback after.
void cleanup();

}  // namespace mln::react_native

#endif
