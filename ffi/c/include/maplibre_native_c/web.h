/**
 * @file maplibre_native_c/web.h
 * JavaScript object handles in shared graphics and plugin descriptors.
 */

#ifndef MAPLIBRE_NATIVE_C_WEB_H
#define MAPLIBRE_NATIVE_C_WEB_H

#include <stdint.h>

/**
 * A handle to a JavaScript object in this module instance's object table.
 *
 * `0` names no object. Create handles with `mlnWebObjectInsert(value)`.
 *
 * Lifetimes:
 * Valid only in the instance that created it. Functions that take a handle
 * retain their own reference before returning, so you may release the handle
 * right after the call. Handles given by the library stay valid until their
 * owner is released or the callback returns; don't release them.
 */
typedef uint32_t mln_web_object;

#endif  // MAPLIBRE_NATIVE_C_WEB_H
