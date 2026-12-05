/**
 * @file fixture.h
 * The headers that tools/binding-gen writes for its fixture surface, after
 * the handles of the fixture's objects that the C library's base.h lacks:
 * base.h declares every object's handle by hand.
 */

#ifndef MLN_BINDING_FIXTURE_H
#define MLN_BINDING_FIXTURE_H

#include <stdint.h>

#include "maplibre_native_c/base.h"

typedef uint64_t mln_cache_view;
typedef uint64_t mln_frame;
typedef uint64_t mln_host_work;
typedef uint64_t mln_request_question;

#include "maplibre_native_c/completion.h"
#include "maplibre_native_c/delivery.h"
#include "maplibre_native_c/logging.h"
#include "maplibre_native_c/runtime.h"
#include "maplibre_native_c/values.h"
#include "maplibre_native_c/wake.h"
#include "maplibre_native_c/web.h"

#endif
