// The C API that the package binds, which every file of the package
// includes, the generated ones and the handwritten runtime alike.

#ifndef MLN_GO_CAPI_H
#define MLN_GO_CAPI_H

#include "maplibre_native_c.h"
// The finalizer tokens of binding_support.h, which the C library exports
// for this repository's bindings but doesn't install.
void* mln_binding_owner_token_create(uint64_t handle);
void mln_binding_owner_token_destroy(void* token);
void mln_binding_owner_finalize(void* token);

#endif
