/**
 * @file maplibre_native_c/base.h
 * Statuses, diagnostics, handles, and other types that every header uses.
 *
 * Threads:
 * Any thread can call any function, and several threads can call at once,
 * unless the function's `Threads:` section says otherwise. A callback runs on
 * a thread of the library's unless its registration names a delivery queue.
 *
 * Returns:
 * Besides the statuses that its comment lists, every function that returns an
 * mln_status can fail with these, which no comment repeats:
 * - MLN_STATUS_INVALID_ARGUMENT when a handle is null, or isn't one that the
 *   library made for its type; when a pointer that the function needs is
 *   null; when a struct's `size` is smaller than its first version's; when a
 *   `fields` member or a set of flags has a bit that the library doesn't know,
 *   or an enum a value that it doesn't know; when an out handle doesn't hold
 *   MLN_HANDLE_NULL; or when text isn't UTF-8 or holds a NUL.
 * - MLN_STATUS_INVALID_STATE when a handle was released or disposed, or a
 *   delivery queue was released; when a function other than the ones that
 *   take it after a release names a handle whose release is pending; or when
 *   a callback calls a function that the library can't run from inside it.
 * - MLN_STATUS_WRONG_THREAD when the function's comment binds its handle to
 *   another thread.
 */

#ifndef MAPLIBRE_NATIVE_C_BASE_H
#define MAPLIBRE_NATIVE_C_BASE_H

#ifndef __cplusplus
#include <stdbool.h>
#endif

#include <stddef.h>
#include <stdint.h>

#include "binding.h"

#ifdef _WIN32
#if defined(MLN_STATIC)
#define MLN_API
#elif defined(MLN_BUILDING_C)
#define MLN_API __declspec(dllexport)
#else
#define MLN_API __declspec(dllimport)
#endif
#else
#define MLN_API __attribute__((visibility("default")))
#endif

#ifdef __cplusplus
#define MLN_NOEXCEPT noexcept
#else
#define MLN_NOEXCEPT
#endif

#ifdef __cplusplus
extern "C" {
#endif

/** The result of a call or of asynchronous work. */
typedef enum mln_status : int32_t {
  MLN_STATUS_OK = 0,
  /** An argument is invalid, such as malformed JSON or a value out of range. */
  MLN_STATUS_INVALID_ARGUMENT = -1,
  /**
   * The call doesn't fit the current state, such as removing a source that a
   * layer still uses.
   */
  MLN_STATUS_INVALID_STATE = -2,
  /** The call came from a thread that can't make it. */
  MLN_STATUS_WRONG_THREAD = -3,
  /** The platform, the build, or the render target lacks the feature. */
  MLN_STATUS_UNSUPPORTED = -4,
  /**
   * The library or the platform hit an error, such as a failed graphics driver
   * call.
   */
  MLN_STATUS_NATIVE_ERROR = -5,
  /**
   * The work stopped before it finished, such as when its handle was
   * released.
   */
  MLN_STATUS_CANCELLED = -6,
  /** Another call is still using the same object. */
  MLN_STATUS_BUSY = -7,
  /** The render target can't be drawn to anymore. */
  MLN_STATUS_TARGET_LOST = -8,
  /** Nothing has the given ID. */
  MLN_STATUS_NOT_FOUND = -10,
  /** Something already has the given ID. */
  MLN_STATUS_ALREADY_EXISTS = -11,
} mln_status;

/** The size of a diagnostic message in bytes, with its terminator. */
#define MLN_DIAGNOSTIC_MESSAGE_CAPACITY 4096u

/**
 * A message that explains why a call failed.
 *
 * Lifetimes:
 * A function writes a NUL-terminated message, or an empty one when it
 * succeeds. Pass null as `out_diagnostic` to skip the message.
 */
typedef struct mln_diagnostic {
  uint32_t size;
  char message[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
} mln_diagnostic;

/** The handle that names no object. */
#define MLN_HANDLE_NULL ((uint64_t)0)

/** A runtime owns maps and the network and cache settings that they share. */
typedef uint64_t mln_runtime MLN_BINDING(
  "kind=handle;release=mln_runtime_release;"
  "dispose=mln_runtime_dispose"
);
/** A map, with its style and camera. */
typedef uint64_t mln_map MLN_BINDING(
  "kind=handle;release=mln_map_release;parent=mln_runtime;"
  "dispose=mln_map_dispose"
);
/** A gesture recognizer that moves a map's camera. */
typedef uint64_t mln_gesture_recognizer MLN_BINDING(
  "kind=handle;release=mln_gesture_recognizer_release;"
  "dispose=mln_gesture_recognizer_release"
);
/** A parsed style expression. */
typedef uint64_t mln_style_expression MLN_BINDING(
  "kind=handle;release=mln_style_expression_release;"
  "dispose=mln_style_expression_release"
);
/** A GPU, and the queue that render sessions on it share. */
typedef uint64_t mln_gpu_device MLN_BINDING(
  "kind=handle;release=mln_gpu_device_release;"
  "dispose=mln_gpu_device_release"
);
/** A camera view for converting between screen points and coordinates. */
typedef uint64_t mln_map_projection MLN_BINDING(
  "kind=handle;release=mln_map_projection_release;"
  "dispose=mln_map_projection_release"
);
/** A resource load that a resource provider answers. */
typedef uint64_t mln_resource_request MLN_BINDING(
  "kind=handle;release=mln_resource_request_release;"
  "dispose=mln_resource_request_release"
);
/** A render session draws a map into a surface or a texture. */
typedef uint64_t mln_render_session MLN_BINDING(
  "kind=handle;release=mln_render_session_release;parent=mln_map;"
  "abandon=mln_render_session_abandon;dispose=mln_render_session_dispose"
);
/** A rendered frame that the caller holds to read or show. */
typedef uint64_t mln_acquired_frame MLN_BINDING(
  "kind=handle;release=mln_acquired_frame_release;parent=mln_render_session;"
  "discard=mln_acquired_frame_discard;"
  "view_begin=mln_acquired_frame_view_begin;"
  "view_end=mln_acquired_frame_view_end"
);
/** A view that keeps an acquired frame's texture and sync objects in place. */
typedef uint64_t mln_acquired_frame_view MLN_BINDING(
  "kind=handle;release=mln_acquired_frame_view_end;"
  "parent=mln_acquired_frame;dispose=mln_acquired_frame_view_end"
);
/** A queue that holds callback calls until the caller dispatches them. */
typedef uint64_t mln_delivery_queue MLN_BINDING(
  "kind=handle;release=mln_delivery_queue_release;"
  "dispose=mln_delivery_queue_release"
);
/** A builder that collects style and rendering registrations for a registry. */
typedef uint64_t mln_registry_builder MLN_BINDING(
  "kind=handle;release=mln_registry_builder_release;"
  "dispose=mln_registry_builder_release"
);
/**
 * An immutable registry of layer types, source types, expression functions,
 * and projections.
 */
typedef uint64_t mln_registry MLN_BINDING(
  "kind=handle;release=mln_registry_release;"
  "dispose=mln_registry_release"
);
/** A tile fetch request that a plugin source answers. */
typedef uint64_t mln_tile_request MLN_BINDING(
  "kind=handle;release=mln_tile_request_release;"
  "dispose=mln_tile_request_release"
);

/**
 * A range of bytes, such as UTF-8 text.
 *
 * Text that you pass can't contain a NUL. A function rejects it with
 * MLN_STATUS_INVALID_ARGUMENT.
 *
 * Lifetimes:
 * `data` can be null when `size` is 0. Text ends at `size` and needs no NUL
 * terminator.
 */
typedef struct mln_buffer_view {
  const void* data;
  size_t size MLN_BINDING("kind=count");
} mln_buffer_view;

/**
 * Frees the `user_data` of a callback registration.
 *
 * Lifetimes:
 * The library calls it once, after the last call to the registration's
 * callback. When the function that takes the registration fails, the library
 * never calls it, and the caller still owns `user_data`.
 */
typedef void (*mln_user_data_release)(void* user_data);

/** The API epoch of these headers. */
#define MLN_C_VERSION 0u

/**
 * Returns the API epoch of the library.
 *
 * Headers and a library with different epochs aren't compatible. Compare the
 * result with MLN_C_VERSION.
 */
MLN_API uint32_t mln_c_version(void) MLN_NOEXCEPT;

// Helpers for C callers. Each binding has its own, so the generator skips
// these.
#ifndef MLN_BINDGEN

/**
 * Makes a buffer view of a NUL-terminated string, without the terminator.
 *
 * A null `text` gives an empty view.
 */
static inline mln_buffer_view mln_buffer_view_from_cstr(const char* text) {
  // Counts instead of calling strlen() so the headers stay freestanding.
  size_t size = 0;
  if (text != NULL) {
    while (text[size] != '\0') {
      size++;
    }
  }
  const mln_buffer_view view = {text, size};
  return view;
}

/**
 * Points at item `index` of an array whose items are `stride` bytes apart.
 *
 * Use it to read arrays whose item size the library reports, such as a
 * completion's `value`, because a newer library can return larger items.
 */
#define MLN_STRIDED_AT(type, items, stride, index) \
  ((const type*)((const unsigned char*)(items) +   \
                 ((size_t)(index) * (size_t)(stride))))

#endif  // MLN_BINDGEN

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_BASE_H
