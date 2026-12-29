/**
 * @file maplibre_native_c/platform/apple.h
 * Integrate with Apple views.
 */

#ifndef MAPLIBRE_NATIVE_C_PLATFORM_APPLE_H
#define MAPLIBRE_NATIVE_C_PLATFORM_APPLE_H

#include "../base.h"

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Creates a pacer for the display showing the NSView on macOS or UIView on
 * iOS and tvOS. Call on the main thread with a view in a window. Zero for
 * maximum_frames_per_second lets the display choose its highest rate.
 *
 * Pass the handle to set_frame_pacing. Each map keeps its own reference.
 * Dispose of the handle after use. On iOS and tvOS create a new pacer if
 * the scene moves to another screen.
 */
MLN_BINDING("platforms=ios,macos,tvos")
MLN_API mln_status mln_apple_frame_pacer_create(
  void* view, uint32_t maximum_frames_per_second,
  mln_frame_pacer* out_pacer MLN_BINDING("direction=out"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_PLATFORM_APPLE_H
