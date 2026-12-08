// The TurboModule's JNI half on Android (MapLibreNativeModule.kt), and the
// surface view's (MapLibreSurfaceView.kt).

#include <cstdint>
#include <memory>

#include <ReactCommon/BindingsInstallerHolder.h>
#include <android/native_window.h>
#include <android/native_window_jni.h>
#include <fbjni/fbjni.h>

#include "install.h"
#include "surfaces.h"

namespace jni = facebook::jni;
namespace jsi = facebook::jsi;
using facebook::react::BindingsInstallerHolder;
using facebook::react::CallInvoker;

namespace {

/// A SurfaceView's window. A render session takes its own reference to the
/// window as it attaches, and this one keeps the window until then.
class WindowSurface final : public mln::react_native::Surface {
 public:
  explicit WindowSurface(ANativeWindow* window) : window_(window) {}
  WindowSurface(const WindowSurface&) = delete;
  WindowSurface& operator=(const WindowSurface&) = delete;
  ~WindowSurface() override { ANativeWindow_release(window_); }

  jsi::Object describe(jsi::Runtime& runtime) override {
    auto target = jsi::Object(runtime);
    target.setProperty(runtime, "kind", "android-window");
    target.setProperty(
      runtime, "window",
      jsi::BigInt::fromUint64(
        runtime,
        static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(window_))
      )
    );
    return target;
  }

 private:
  ANativeWindow* window_;
};

}  // namespace

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM* vm, void*) {
  return jni::initialize(vm, [] {});
}

extern "C" JNIEXPORT jobject JNICALL
Java_org_maplibre_mlnjs_MapLibreNativeModule_nativeBindingsInstaller(
  JNIEnv*, jclass, jlong owner
) {
  try {
    return BindingsInstallerHolder::newObjectCxxArgs(
             [owner](
               jsi::Runtime& runtime,
               const std::shared_ptr<CallInvoker>& invoker
             ) {
               mln::react_native::install(
                 runtime, invoker, static_cast<std::uintptr_t>(owner)
               );
             }
    ).release();
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
    return nullptr;
  }
}

extern "C" JNIEXPORT void JNICALL
Java_org_maplibre_mlnjs_MapLibreNativeModule_nativeCleanup(
  JNIEnv*, jclass, jlong owner
) {
  try {
    mln::react_native::cleanup(static_cast<std::uintptr_t>(owner));
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
  }
}

extern "C" JNIEXPORT jint JNICALL
Java_org_maplibre_mlnjs_MapLibreSurfaceView_nativeAdd(
  JNIEnv* env, jclass, jobject surface
) {
  try {
    auto* window = ANativeWindow_fromSurface(env, surface);
    if (window == nullptr) {
      return 0;
    }
    return mln::react_native::surfaces::add(
      std::make_shared<WindowSurface>(window)
    );
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
    return 0;
  }
}

extern "C" JNIEXPORT void JNICALL
Java_org_maplibre_mlnjs_MapLibreSurfaceView_nativeWithdraw(
  JNIEnv*, jclass, jint surface
) {
  try {
    mln::react_native::surfaces::withdraw(surface);
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
  }
}
