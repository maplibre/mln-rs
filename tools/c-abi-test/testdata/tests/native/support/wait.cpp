#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <mutex>

#include "wait.h"

#include "harness.h"

namespace {

constexpr auto default_wait_milliseconds = std::uint64_t{10000};

// Readiness that emits no pulse relies on periodic rechecks.
constexpr auto recheck_interval = std::chrono::milliseconds{2};

struct Pulse {
  std::mutex mutex;
  std::condition_variable condition;
  std::uint64_t generation = 0;
};

auto pulse() -> Pulse& {
  // Leaked on purpose: library threads may pulse during process exit.
  static auto* instance = new Pulse{};
  return *instance;
}

auto remaining(mln_test_deadline deadline) -> std::chrono::milliseconds {
  const auto now = mln_test_now_milliseconds();
  return std::chrono::milliseconds{
    deadline.expires_at_milliseconds > now
      ? deadline.expires_at_milliseconds - now
      : 0
  };
}

void pulse_wake(void* user_data) noexcept {
  (void)user_data;
  mln_test_pulse();
}

auto flag_is_set(void* context) -> bool {
  return atomic_load(static_cast<const atomic_bool*>(context));
}

struct CountTarget {
  const atomic_int* counter;
  int target;
};

auto count_reached(void* context) -> bool {
  const auto* target = static_cast<const CountTarget*>(context);
  return atomic_load(target->counter) >= target->target;
}

}  // namespace

extern "C" auto mln_test_deadline_after(uint64_t milliseconds)
  -> mln_test_deadline {
  return mln_test_deadline{
    .expires_at_milliseconds =
      mln_test_now_milliseconds() + milliseconds * mln_test_timeout_scale(),
  };
}

extern "C" auto mln_test_deadline_default(void) -> mln_test_deadline {
  return mln_test_deadline_after(default_wait_milliseconds);
}

extern "C" auto mln_test_deadline_passed(mln_test_deadline deadline) -> bool {
  return mln_test_now_milliseconds() >= deadline.expires_at_milliseconds;
}

extern "C" void mln_test_pulse(void) {
  auto& state = pulse();
  {
    const auto lock = std::scoped_lock{state.mutex};
    state.generation += 1;
  }
  state.condition.notify_all();
}

extern "C" auto mln_test_pulse_wake(void) -> mln_wake {
  return mln_wake{
    .callback = pulse_wake,
    .user_data = nullptr,
    .release_user_data = nullptr,
  };
}

extern "C" auto mln_test_await(
  bool (*ready)(void* context), void* context, mln_test_deadline deadline,
  const char* what
) -> bool {
  mln_test_watchdog_note(what);
  auto& state = pulse();
  auto lock = std::unique_lock{state.mutex};
  for (;;) {
    const auto seen = state.generation;
    // The condition may call into the library, which may pulse, so it runs
    // without the pulse lock held.
    lock.unlock();
    const auto held = ready(context);
    lock.lock();
    if (held) {
      mln_test_watchdog_note(nullptr);
      return true;
    }
    const auto left = remaining(deadline);
    if (left.count() == 0) {
      mln_test_watchdog_note(nullptr);
      return false;
    }
    state.condition.wait_for(
      lock, std::min(left, std::chrono::milliseconds{recheck_interval}),
      [&state, seen] { return state.generation != seen; }
    );
  }
}

extern "C" auto mln_test_await_on_event_loop(
  bool (*ready)(void* context), void* context, mln_test_deadline deadline,
  const char* what
) -> bool {
  return mln_test_await(ready, context, deadline, what);
}

extern "C" void mln_test_flag_set(atomic_bool* flag) {
  atomic_store(flag, true);
  mln_test_pulse();
}

extern "C" auto mln_test_wait_for_flag_until(
  const atomic_bool* flag, mln_test_deadline deadline
) -> bool {
  return mln_test_await(
    flag_is_set, const_cast<atomic_bool*>(flag), deadline, "a flag"
  );
}

extern "C" auto mln_test_wait_for_flag(const atomic_bool* flag) -> bool {
  return mln_test_wait_for_flag_until(flag, mln_test_deadline_default());
}

extern "C" auto mln_test_wait_for_count(const atomic_int* counter, int target)
  -> bool {
  auto context = CountTarget{.counter = counter, .target = target};
  return mln_test_await(
    count_reached, &context, mln_test_deadline_default(), "a count"
  );
}

extern "C" void mln_test_gate_init(mln_test_gate* gate) {
  atomic_store(&gate->entered, false);
  atomic_store(&gate->released, false);
}

extern "C" void mln_test_gate_park(mln_test_gate* gate) {
  mln_test_flag_set(&gate->entered);
  (void)mln_test_wait_for_flag(&gate->released);
}

extern "C" auto mln_test_gate_wait_entered(mln_test_gate* gate) -> bool {
  return mln_test_await(
    flag_is_set, &gate->entered, mln_test_deadline_default(),
    "a thread to enter the gate"
  );
}

extern "C" void mln_test_gate_release(mln_test_gate* gate) {
  mln_test_flag_set(&gate->released);
}
