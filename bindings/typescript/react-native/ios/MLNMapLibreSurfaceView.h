// The surface view on iOS: it lends its CAMetalLayer to JavaScript through
// the surface registry (cpp/surfaces.h) while it's in a window and the app is
// in the foreground, since iOS doesn't let an app in the background render.

#import <React/RCTViewComponentView.h>

@interface MLNMapLibreSurfaceView : RCTViewComponentView
@end
