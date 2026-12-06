// The surface view on iOS (MLNMapLibreSurfaceView.h).

#include <cstdint>
#include <memory>

#import <QuartzCore/CAMetalLayer.h>
#import <UIKit/UIKit.h>
#import <react/renderer/components/MapLibreNativeReactNativeSpec/ComponentDescriptors.h>
#import <react/renderer/components/MapLibreNativeReactNativeSpec/EventEmitters.h>
#import <react/renderer/components/MapLibreNativeReactNativeSpec/Props.h>

#import "MLNMapLibreSurfaceView.h"

#include "surfaces.h"

using namespace facebook;
using namespace facebook::react;

namespace {

/// A view's layer, which the registry keeps until JavaScript releases it.
class MetalSurface final : public mln::react_native::Surface {
 public:
  explicit MetalSurface(CAMetalLayer* layer) : layer_(layer) {}

  jsi::Object describe(jsi::Runtime& runtime) override {
    auto target = jsi::Object(runtime);
    target.setProperty(runtime, "kind", "metal-layer");
    target.setProperty(
      runtime, "layer",
      jsi::BigInt::fromUint64(
        runtime, static_cast<std::uint64_t>(
                   reinterpret_cast<std::uintptr_t>((__bridge void*)layer_)
                 )
      )
    );
    return target;
  }

 private:
  CAMetalLayer* layer_;
};

}  // namespace

/// The view whose layer is the CAMetalLayer that the view lends.
@interface MLNMetalLayerView : UIView
@end

@implementation MLNMetalLayerView
+ (Class)layerClass {
  return [CAMetalLayer class];
}
@end

@implementation MLNMapLibreSurfaceView {
  MLNMetalLayerView* _layerView;
  /// The registry's ID of the lent layer, or 0.
  std::int32_t _surface;
  BOOL _background;
}

+ (ComponentDescriptorProvider)componentDescriptorProvider {
  return concreteComponentDescriptorProvider<
    MapLibreSurfaceViewComponentDescriptor>();
}

// A recycled view would lend a layer that a session of its last mount may
// still draw on.
+ (BOOL)shouldBeRecycled {
  return NO;
}

- (instancetype)initWithFrame:(CGRect)frame {
  if (self = [super initWithFrame:frame]) {
    static const auto defaultProps =
      std::make_shared<const MapLibreSurfaceViewProps>();
    _props = defaultProps;
    _layerView = [[MLNMetalLayerView alloc] initWithFrame:self.bounds];
    _layerView.autoresizingMask =
      UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    // A plain UIView takes one touch at a time, so touches go to this view,
    // which takes several, and a pinch reaches JavaScript.
    _layerView.userInteractionEnabled = NO;
    self.contentView = _layerView;
    _background = UIApplication.sharedApplication.applicationState ==
                  UIApplicationStateBackground;
    auto center = NSNotificationCenter.defaultCenter;
    [center addObserver:self
               selector:@selector(didEnterBackground)
                   name:UIApplicationDidEnterBackgroundNotification
                 object:nil];
    [center addObserver:self
               selector:@selector(willEnterForeground)
                   name:UIApplicationWillEnterForegroundNotification
                 object:nil];
  }
  return self;
}

- (void)dealloc {
  [NSNotificationCenter.defaultCenter removeObserver:self];
  [self withdraw];
}

// The view reports its layer through its event emitter, which Fabric may
// set after the view enters a window.
- (void)updateEventEmitter:(const EventEmitter::Shared&)eventEmitter {
  [super updateEventEmitter:eventEmitter];
  [self update];
}

- (void)didMoveToWindow {
  [super didMoveToWindow];
  [self update];
}

- (void)didEnterBackground {
  _background = YES;
  [self update];
}

- (void)willEnterForeground {
  _background = NO;
  [self update];
}

- (void)update {
  if (self.window != nil && !_background) {
    [self lend];
  } else {
    [self withdraw];
  }
}

- (void)lend {
  if (_surface != 0 || _eventEmitter == nullptr) {
    return;
  }
  auto* layer = (CAMetalLayer*)_layerView.layer;
  layer.contentsScale = self.window.screen.scale;
  _surface =
    mln::react_native::surfaces::add(std::make_shared<MetalSurface>(layer));
  std::static_pointer_cast<const MapLibreSurfaceViewEventEmitter>(_eventEmitter)
    ->onSurfaceAvailable({.surface = _surface});
}

- (void)withdraw {
  if (_surface == 0) {
    return;
  }
  auto surface = _surface;
  _surface = 0;
  mln::react_native::surfaces::withdraw(surface);
  if (_eventEmitter != nullptr) {
    std::static_pointer_cast<const MapLibreSurfaceViewEventEmitter>(
      _eventEmitter
    )
      ->onSurfaceLost({.surface = surface});
  }
}

@end
