#ifndef MLN_NATIVE_TESTS_CAMERA_H
#define MLN_NATIVE_TESTS_CAMERA_H

// Camera helpers: a probe that records the completion of one camera command,
// which is the end of the change that the command starts.

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

#include "maplibre_native_c.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct mln_test_transition_end mln_test_transition_end;

// Runs inside the completion callback, on the runtime worker, before the
// probe records the call. `end` is null when the command failed.
typedef void (*mln_test_transition_end_hook)(
  mln_test_transition_end* probe, const mln_camera_transition_end* end
);

// Pulses on each call and on the release. The probe must outlive the release.
struct mln_test_transition_end {
  atomic_int calls;
  atomic_int releases;
  // Set when the release ran before any call.
  atomic_bool released_first;
  // The completion's status.
  _Atomic uint32_t status;
  _Atomic uint32_t outcome;
  _Atomic uint64_t generation;
  _Atomic uint32_t end_size;
  mln_test_transition_end_hook hook;
  void* context;
};

void mln_test_transition_end_init(mln_test_transition_end* probe);
mln_completion mln_test_transition_end_completion(
  mln_test_transition_end* probe
);
// Waits within the default deadline until the completion ran and released
// once, and reports whether it did.
bool mln_test_wait_transition_end(mln_test_transition_end* probe);

#ifdef __cplusplus
}
#endif

#endif
