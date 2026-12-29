#ifndef MLN_NATIVE_TESTS_WAIT_H
#define MLN_NATIVE_TESTS_WAIT_H

// The waits the native suites use. Every wait blocks on a signal and gives up
// at a deadline, so a case never decides pass or fail by how long it slept.
//
// The signal is the pulse: one process-wide counter that every setter in these
// helpers bumps, along with the wakes and completions the fixtures install. A
// waiter re-checks its condition on each pulse. It also re-checks every few
// milliseconds, which covers state the library publishes without a wake.

#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "maplibre_native_c.h"

#ifdef __cplusplus
extern "C" {
#endif

// A point in time a wait gives up at. The default is 10 s times the timeout
// scale, the budget of any single wait.
typedef struct mln_test_deadline {
  uint64_t expires_at_milliseconds;
} mln_test_deadline;

mln_test_deadline mln_test_deadline_default(void);
// `milliseconds` times the timeout scale from now.
mln_test_deadline mln_test_deadline_after(uint64_t milliseconds);
bool mln_test_deadline_passed(mln_test_deadline deadline);

// Wakes every waiter so it re-checks its condition. Safe to call from any
// thread, including inside library callbacks and wakes.
void mln_test_pulse(void);
// An mln_wake whose callback pulses, for options a fixture fills in.
mln_wake mln_test_pulse_wake(void);

// Blocks until `ready(context)` holds or the deadline passes, and reports
// whether it held. `what` names the condition for the hang watchdog.
bool mln_test_await(
  bool (*ready)(void* context), void* context, mln_test_deadline deadline,
  const char* what
);

// mln_test_await() for a wait that a browser host's event loop would run
// through, such as a WebGPU buffer map. The suite runs natively, where this is
// mln_test_await().
bool mln_test_await_on_event_loop(
  bool (*ready)(void* context), void* context, mln_test_deadline deadline,
  const char* what
);

void mln_test_flag_set(atomic_bool* flag);
// Waits for the flag within the default deadline.
bool mln_test_wait_for_flag(const atomic_bool* flag);
bool mln_test_wait_for_flag_until(
  const atomic_bool* flag, mln_test_deadline deadline
);

// Waits until `counter` reaches at least `target`. The thread that counts must
// pulse, or the wait falls back to re-checking.
bool mln_test_wait_for_count(const atomic_int* counter, int target);

// Parks whichever thread enters it until the test releases it: a runtime
// worker inside a completion, a MapLibre thread inside a provider callback. A
// parked thread gives up at the default deadline, so a failing case cannot
// strand it.
typedef struct mln_test_gate {
  atomic_bool entered;
  atomic_bool released;
} mln_test_gate;

void mln_test_gate_init(mln_test_gate* gate);
// Called on the thread to park.
void mln_test_gate_park(mln_test_gate* gate);
bool mln_test_gate_wait_entered(mln_test_gate* gate);
void mln_test_gate_release(mln_test_gate* gate);
#ifdef __cplusplus
}
#endif

#endif
