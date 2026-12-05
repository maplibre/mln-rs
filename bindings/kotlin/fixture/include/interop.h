#ifndef MLN_KOTLIN_FIXTURE_H
#define MLN_KOTLIN_FIXTURE_H

/*
 * The declarations that jextract and cinterop bind for binding-gen's fixture
 * binding: the headers of its fixture surface, in place of the C library's.
 */
#include "fixture.h"

/*
 * The finalizer tokens of binding_support.h, whose header includes the C
 * library's own, which the fixture's replace.
 */
void* mln_binding_owner_token_create(uint64_t handle);
void mln_binding_owner_token_destroy(void* token);
void mln_binding_owner_finalize(void* token);

#endif
