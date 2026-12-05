#ifndef MLN_GO_CAPI_H
#define MLN_GO_CAPI_H

// The fixture binding's C API: the headers of tools/binding-gen's fixture
// surface, in place of the C library's.
#include "fixture.h"

// The finalizer tokens of binding_support.h, which the C library exports
// for this repository's bindings but doesn't install.
void* mln_binding_owner_token_create(uint64_t handle);
void mln_binding_owner_token_destroy(void* token);
void mln_binding_owner_finalize(void* token);

#endif
