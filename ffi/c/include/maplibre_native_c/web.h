/**
 * @file maplibre_native_c/web.h
 * JavaScript objects that a browser app lends the library.
 *
 * In a browser, each WebAssembly instance runs on one thread with its own
 * memory. An app that links the library into its own module from source puts
 * the JavaScript objects that it lends the library in the instance's object
 * table from its Rust code, and the table's handles are `mln_web_object`s.
 */

#ifndef MAPLIBRE_NATIVE_C_WEB_H
#define MAPLIBRE_NATIVE_C_WEB_H

#include <stdint.h>

#include "base.h"

#ifdef __cplusplus
extern "C" {
#endif

/**
 * A handle to a JavaScript object in this module instance's object table.
 *
 * `0` names no object. Only Rust code creates handles: the app's Rust
 * code that links the library into its module puts its objects in the
 * instance's object table with `mln_ffi_runtime::web::insert`, and can hand
 * the handles to C code in the same module, which releases them with
 * mln_web_object_release().
 *
 * Lifetimes:
 * Valid only in the instance that created it. Functions that take a handle
 * retain their own reference before returning, so you may release the handle
 * right after the call. Handles given by the library stay valid until their
 * owner is released or the callback returns; don't release them.
 */
typedef uint32_t mln_web_object;

/**
 * Releases a handle that the app created.
 *
 * Releasing `0` or an unknown handle does nothing.
 */
MLN_API void mln_web_object_release(mln_web_object object) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_WEB_H
