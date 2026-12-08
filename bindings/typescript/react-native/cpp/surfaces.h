// The surfaces that MapLibreSurfaceView lends to JavaScript, which its iOS
// and Android halves share: a view adds its surface when the platform gives
// it one, and withdraws it when the platform takes it away. JavaScript
// acquires a surface by its ID, as a render target, and releases it once its
// render session no longer draws on it. The registry keeps each surface
// until both are done with it, so a surface outlives the session that draws
// on it.

#ifndef MLN_REACT_NATIVE_SURFACES_H
#define MLN_REACT_NATIVE_SURFACES_H

#include <cstdint>
#include <memory>

#include <jsi/jsi.h>

namespace mln::react_native {

/// A native surface that a view lends to JavaScript.
class Surface {
 public:
  virtual ~Surface() = default;

  /// The surface's render target, without its logical size: an object with
  /// the target's `kind` and its handle, such as `{ kind: "android-window",
  /// window }`. Runs on the JavaScript thread, each time JavaScript acquires
  /// the surface.
  virtual facebook::jsi::Object describe(facebook::jsi::Runtime& runtime) = 0;
};

namespace surfaces {

/// Adds a view's surface, and returns its ID, which the view reports to
/// JavaScript. Any thread.
std::int32_t add(std::shared_ptr<Surface> surface);

/// Withdraws a view's surface, which the registry frees once JavaScript
/// releases it, or now if JavaScript doesn't hold it. Any thread.
void withdraw(std::int32_t id);

/// Installs `globalThis.__mlnSurfaces` in `runtime`, with `acquire(id)` and
/// `release(id)`, for the environment of `owner` (install.h).
void install(facebook::jsi::Runtime& runtime, std::uintptr_t owner);

/// Releases every surface that the environment of `owner` holds, as its
/// runtime goes away.
void releaseAll(std::uintptr_t owner);

}  // namespace surfaces

}  // namespace mln::react_native

#endif
