// The TurboModule's JNI half on Android (MapLibreNativeModule.kt).

#include <memory>

#include <ReactCommon/BindingsInstallerHolder.h>
#include <fbjni/fbjni.h>

#include "install.h"

namespace jni = facebook::jni;
namespace jsi = facebook::jsi;
using facebook::react::BindingsInstallerHolder;
using facebook::react::CallInvoker;

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM* vm, void*) {
  return jni::initialize(vm, [] {});
}

extern "C" JNIEXPORT jobject JNICALL
Java_org_maplibre_mlnjs_MapLibreNativeModule_nativeBindingsInstaller(
  JNIEnv*, jclass
) {
  try {
    return BindingsInstallerHolder::newObjectCxxArgs(
             [](
               jsi::Runtime& runtime,
               const std::shared_ptr<CallInvoker>& invoker
             ) { mln::react_native::install(runtime, invoker); }
    ).release();
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
    return nullptr;
  }
}

extern "C" JNIEXPORT void JNICALL
Java_org_maplibre_mlnjs_MapLibreNativeModule_nativeCleanup(JNIEnv*, jclass) {
  try {
    mln::react_native::cleanup();
  } catch (...) {
    jni::translatePendingCppExceptionToJavaException();
  }
}
