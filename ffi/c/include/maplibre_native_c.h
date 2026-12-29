/**
 * @file maplibre_native_c.h
 * mln-rs's C API. Every declaration follows the
 * [API
 * guidelines](https://github.com/maplibre/mln-rs/blob/main/ffi/c/README.md#api-guidelines).
 */

#ifndef MAPLIBRE_NATIVE_C_H
#define MAPLIBRE_NATIVE_C_H

#include "maplibre_native_c/base.h"              // IWYU pragma: export
#include "maplibre_native_c/delivery.h"          // IWYU pragma: export
#include "maplibre_native_c/gpu_device.h"        // IWYU pragma: export
#include "maplibre_native_c/platform/android.h"  // IWYU pragma: export
#include "maplibre_native_c/platform/apple.h"    // IWYU pragma: export
#include "maplibre_native_c/registry.h"          // IWYU pragma: export
#include "maplibre_native_c/render_target.h"     // IWYU pragma: export
#include "maplibre_native_c/rpc.h"               // IWYU pragma: export
#include "maplibre_native_c/style.h"             // IWYU pragma: export
#include "maplibre_native_c/texture.h"           // IWYU pragma: export
#include "maplibre_native_c/wake.h"              // IWYU pragma: export
#include "maplibre_native_c/web.h"               // IWYU pragma: export

#endif  // MAPLIBRE_NATIVE_C_H
