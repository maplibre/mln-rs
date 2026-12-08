// The TurboModule on iOS (MLNMapLibreNative.h).

#import <MapLibreNativeReactNativeSpec/MapLibreNativeReactNativeSpec.h>
#import <React/RCTBridgeModule.h>
#import <React/RCTInvalidating.h>
#import <ReactCommon/RCTTurboModuleWithJSIBindings.h>

#import "MLNMapLibreNative.h"

#include "install.h"

using namespace facebook;

@interface MLNMapLibreNative () <
  NativeMapLibreNativeSpec,
  RCTTurboModuleWithJSIBindings,
  RCTInvalidating>
@end

@implementation MLNMapLibreNative

RCT_EXPORT_MODULE(MapLibreNative)

// The key of this instance's environment: a reload's new instance installs
// its own, possibly before this one is invalidated.
- (std::uintptr_t)owner {
  return reinterpret_cast<std::uintptr_t>((__bridge void*)self);
}

// React Native invalidates a module on its method queue: the JavaScript
// thread's runs it before React Native destroys the runtime.
- (dispatch_queue_t)methodQueue {
  return RCTJSThread;
}

- (std::shared_ptr<react::TurboModule>)getTurboModule:
  (const react::ObjCTurboModule::InitParams&)params {
  return std::make_shared<react::NativeMapLibreNativeSpecJSI>(params);
}

- (void)
  installJSIBindingsWithRuntime:(jsi::Runtime&)runtime
                    callInvoker:
                      (const std::shared_ptr<react::CallInvoker>&)callInvoker {
  mln::react_native::install(runtime, callInvoker, [self owner]);
}

- (void)invalidate {
  mln::react_native::cleanup([self owner]);
}

@end
