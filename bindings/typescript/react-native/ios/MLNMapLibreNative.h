// The TurboModule on iOS: it installs the binding as JavaScript first loads
// it, and tears it down as React Native invalidates it, both on the
// JavaScript thread.

#import <Foundation/Foundation.h>

@interface MLNMapLibreNative : NSObject
@end
