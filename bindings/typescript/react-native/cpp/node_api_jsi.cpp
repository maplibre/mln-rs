// Node-API over JSI (node_api_jsi.h): exactly the functions that mln_js
// calls, for one runtime on its own thread.
//
// - A napi_value is a JSI value in the environment's handle scopes, a stack
//   whose values live until their scope closes: each call from JavaScript,
//   thread-safe function's call and finalizer opens one.
// - An exception that a function leaves pending is thrown into JavaScript as
//   the call returns.
// - A wrapped or tagged object holds a NativeState, whose destructor, which
//   the collector runs, queues its finalizer to run in a task of its own, as
//   Node defers finalizers.
// - A thread-safe function queues its calls, and runs each in a task that the
//   host posts to the runtime's thread.

#include <cstring>
#include <deque>
#include <exception>
#include <mutex>
#include <optional>
#include <string>
#include <unordered_set>
#include <utility>
#include <vector>

#include "node_api_jsi.h"

namespace jsi = facebook::jsi;

namespace {

/// A finalizer that waits to run.
struct Finalizer {
  napi_finalize callback;
  void* data;
  void* hint;
};

class Wrap;

/// What the environment shares with its objects' native states, which may
/// outlive it: its tagged and wrapped objects, the finalizers that the
/// collector queued, and whether the environment ended.
struct Shared {
  std::mutex mutex;
  bool closed = false;
  bool draining = false;
  std::unordered_set<const jsi::NativeState*> states;
  std::vector<Finalizer> finalizers;
};

/// A tagged or wrapped object's state.
class Wrap final : public jsi::NativeState {
 public:
  Wrap(
    napi_env env, std::shared_ptr<Shared> shared,
    std::shared_ptr<mln::napi::Host> host
  )
      : env(env), shared(std::move(shared)), host(std::move(host)) {}
  Wrap(const Wrap&) = delete;
  Wrap& operator=(const Wrap&) = delete;
  Wrap(Wrap&&) = delete;
  Wrap& operator=(Wrap&&) = delete;
  ~Wrap() override;

  napi_env env;
  std::shared_ptr<Shared> shared;
  std::shared_ptr<mln::napi::Host> host;
  bool tagged = false;
  napi_type_tag tag{};
  // Guarded by `shared->mutex` once the object is collectable.
  bool wrapped = false;
  void* data = nullptr;
  napi_finalize finalize = nullptr;
  void* hint = nullptr;
};

void drainFinalizers(napi_env env, const std::shared_ptr<Shared>& shared);

Wrap::~Wrap() {
  bool post = false;
  {
    std::scoped_lock lock(shared->mutex);
    shared->states.erase(this);
    if (shared->closed || !wrapped || finalize == nullptr) {
      return;
    }
    shared->finalizers.push_back({finalize, data, hint});
    post = !shared->draining;
    shared->draining = true;
  }
  if (post) {
    host->post([env = env, weak = std::weak_ptr<Shared>(shared)] {
      if (auto shared = weak.lock()) {
        drainFinalizers(env, shared);
      }
    });
  }
}

/// An array buffer's bytes, which the module writes before JavaScript reads
/// them.
class Bytes final : public jsi::MutableBuffer {
 public:
  explicit Bytes(size_t size) : bytes_(size) {}
  size_t size() const override { return bytes_.size(); }
  uint8_t* data() override { return bytes_.data(); }

 private:
  std::vector<uint8_t> bytes_;
};

/// Keeps `value` from being released, as a runtime that is being destroyed
/// can't release it.
template <typename T>
void leak(T&& value) {
  static_cast<void>(new T(std::forward<T>(value)));
}

constexpr const char* kTypedArrays[] = {
  "Int8Array",    "Uint8Array",    "Uint8ClampedArray", "Int16Array",
  "Uint16Array",  "Int32Array",    "Uint32Array",       "Float32Array",
  "Float64Array", "BigInt64Array", "BigUint64Array",
};

}  // namespace

struct napi_callback_info__ {
  const jsi::Value* self;
  const jsi::Value* args;
  size_t count;
  void* data;
};

struct napi_ref__ {
  std::optional<jsi::Value> strong;
  std::optional<jsi::WeakObject> weak;
};

struct napi_deferred__ {
  std::optional<jsi::Value> resolve;
  std::optional<jsi::Value> reject;
};

struct napi_threadsafe_function__ {
  napi_env env;
  /// The function itself, which a posted dispatch holds while it waits.
  std::weak_ptr<napi_threadsafe_function__> self;
  std::optional<jsi::Value> function;
  void* context;
  napi_threadsafe_function_call_js call;
  void* finalizeData;
  napi_finalize finalize;
  // Only the runtime's thread reads and writes these.
  bool referenced = true;
  bool finalized = false;
  // Any thread calls the function; the mutex guards these.
  std::mutex mutex;
  std::deque<void*> queue;
  size_t threads;
  bool closing = false;
  bool aborted = false;
  bool posted = false;
  bool finalizing = false;
};

struct napi_env__ {
  napi_env__(jsi::Runtime& runtime, std::shared_ptr<mln::napi::Host> host)
      : runtime(runtime), host(std::move(host)) {}

  jsi::Runtime& runtime;
  std::shared_ptr<mln::napi::Host> host;
  std::shared_ptr<Shared> shared = std::make_shared<Shared>();
  /// Whether the environment may call into the runtime: until teardown.
  bool live = true;
  /// The handle scopes' values, whose addresses stay as values are pushed
  /// and popped at the end.
  std::deque<jsi::Value> values;
  std::optional<jsi::Value> exception;
  void* instanceData = nullptr;
  napi_finalize instanceFinalize = nullptr;
  void* instanceHint = nullptr;
  std::vector<std::pair<napi_cleanup_hook, void*>> cleanupHooks;
  std::unordered_set<napi_ref> references;
  std::unordered_set<napi_deferred> deferreds;
  std::unordered_set<std::shared_ptr<napi_threadsafe_function__>> functions;

  napi_value push(jsi::Value value) {
    values.push_back(std::move(value));
    return reinterpret_cast<napi_value>(&values.back());
  }

  napi_value copy(const jsi::Value& value) {
    return push(jsi::Value(runtime, value));
  }

  /// Reports the exception that a callback left pending, which nothing else
  /// catches.
  void reportPending() {
    if (exception) {
      jsi::Value error = std::move(*exception);
      exception.reset();
      host->uncaught(runtime, error);
    }
  }
};

namespace {

jsi::Value& valueOf(napi_value value) {
  return *reinterpret_cast<jsi::Value*>(value);
}

/// A handle scope, for the length of a callback.
class Scope {
 public:
  explicit Scope(napi_env env) : env_(env), mark_(env->values.size()) {}
  Scope(const Scope&) = delete;
  Scope& operator=(const Scope&) = delete;
  Scope(Scope&&) = delete;
  Scope& operator=(Scope&&) = delete;
  ~Scope() { env_->values.resize(mark_); }

 private:
  napi_env env_;
  size_t mark_;
};

/// Runs `body`, a Node-API function's, as its status: an exception that it
/// throws is the environment's pending exception.
template <typename Body>
napi_status guard(napi_env env, Body&& body) {
  if (env == nullptr) {
    return napi_invalid_arg;
  }
  if (!env->live) {
    return napi_generic_failure;
  }
  try {
    return body(env->runtime);
  } catch (const jsi::JSError& error) {
    env->exception.emplace(env->runtime, error.value());
    return napi_pending_exception;
  } catch (const std::exception&) {
    return napi_generic_failure;
  }
}

/// Runs the finalizers that the collector queued, on the runtime's thread.
void drainFinalizers(napi_env env, const std::shared_ptr<Shared>& shared) {
  std::vector<Finalizer> finalizers;
  {
    std::scoped_lock lock(shared->mutex);
    if (shared->closed) {
      return;
    }
    finalizers.swap(shared->finalizers);
    shared->draining = false;
  }
  for (const Finalizer& finalizer : finalizers) {
    Scope scope(env);
    finalizer.callback(env, finalizer.data, finalizer.hint);
    env->reportPending();
  }
}

/// The state of `object` that this environment tagged or wrapped, if any;
/// `foreign` says whether it holds another's.
Wrap* stateOf(
  napi_env env, const jsi::Object& object, bool* foreign = nullptr
) {
  if (foreign != nullptr) {
    *foreign = false;
  }
  if (!object.hasNativeState(env->runtime)) {
    return nullptr;
  }
  std::shared_ptr<jsi::NativeState> state = object.getNativeState(env->runtime);
  std::scoped_lock lock(env->shared->mutex);
  if (env->shared->states.count(state.get()) == 0) {
    if (foreign != nullptr) {
      *foreign = true;
    }
    return nullptr;
  }
  return static_cast<Wrap*>(state.get());
}

/// The state of `object` to tag or wrap, made if it has none.
Wrap* ensureState(napi_env env, const jsi::Object& object) {
  bool foreign = false;
  Wrap* state = stateOf(env, object, &foreign);
  if (state != nullptr || foreign) {
    return state;
  }
  auto made = std::make_shared<Wrap>(env, env->shared, env->host);
  {
    std::scoped_lock lock(env->shared->mutex);
    env->shared->states.insert(made.get());
  }
  object.setNativeState(env->runtime, made);
  return made.get();
}

napi_status createError(
  napi_env env, const char* constructor, napi_value code, napi_value message,
  napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (message == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(message).isString()) {
      return napi_string_expected;
    }
    jsi::Object error = rt.global()
                          .getPropertyAsFunction(rt, constructor)
                          .callAsConstructor(rt, valueOf(message))
                          .getObject(rt);
    if (code != nullptr) {
      error.setProperty(rt, "code", valueOf(code));
    }
    *result = env->push(std::move(error));
    return napi_ok;
  });
}

/// Copies of `argv`'s values, as a call's arguments.
std::vector<jsi::Value> argumentsOf(
  jsi::Runtime& rt, size_t argc, const napi_value* argv
) {
  std::vector<jsi::Value> args;
  args.reserve(argc);
  for (size_t index = 0; index < argc; index++) {
    args.emplace_back(rt, valueOf(argv[index]));
  }
  return args;
}

jsi::PropNameID keyOf(jsi::Runtime& rt, const jsi::Value& key) {
  if (key.isString()) {
    return jsi::PropNameID::forString(rt, key.getString(rt));
  }
  if (key.isSymbol()) {
    return jsi::PropNameID::forSymbol(rt, key.getSymbol(rt));
  }
  return jsi::PropNameID::forString(rt, key.toString(rt));
}

jsi::PropNameID indexKey(jsi::Runtime& rt, uint32_t index) {
  return jsi::PropNameID::forAscii(rt, std::to_string(index));
}

/// Runs one of a thread-safe function's queued calls per task, so that the
/// runtime's microtasks run between them, and finalizes it once it closed
/// and its queue is empty.
void dispatch(const std::shared_ptr<napi_threadsafe_function__>& function);

/// Posts a dispatch of `function`, whose `posted` its caller set.
void post(napi_threadsafe_function function) {
  function->env->host->post([weak = function->self] {
    if (auto shared = weak.lock()) {
      dispatch(shared);
    }
  });
}

/// Hands back `queue`'s calls with no environment, which frees their data.
void drop(napi_threadsafe_function function, std::deque<void*>& queue) {
  for (void* data : queue) {
    function->call(nullptr, nullptr, function->context, data);
  }
  queue.clear();
}

/// Ends `function`, whose queue is empty: its finalizer runs, and the
/// environment forgets it.
void finalizeFunction(napi_env env, napi_threadsafe_function function) {
  if (function->finalized) {
    return;
  }
  function->finalized = true;
  {
    std::scoped_lock lock(function->mutex);
    function->closing = true;
    drop(function, function->queue);
  }
  if (function->finalize != nullptr) {
    function->finalize(
      env->live ? env : nullptr, function->finalizeData, function->context
    );
  }
  if (function->referenced) {
    function->referenced = false;
    env->host->release();
  }
  if (function->function) {
    if (!env->live) {
      leak(std::move(*function->function));
    }
    function->function.reset();
  }
}

void dispatch(const std::shared_ptr<napi_threadsafe_function__>& function) {
  napi_env env = function->env;
  if (function->finalized || !env->live) {
    return;
  }
  void* data = nullptr;
  bool finish = false;
  {
    std::scoped_lock lock(function->mutex);
    if (function->queue.empty()) {
      function->posted = false;
      if (!function->finalizing) {
        return;
      }
      finish = true;
    } else {
      data = function->queue.front();
      function->queue.pop_front();
    }
  }
  if (finish) {
    finalizeFunction(env, function.get());
    env->functions.erase(function);
    return;
  }
  {
    Scope scope(env);
    napi_value callback =
      function->function ? env->copy(*function->function) : nullptr;
    function->call(env, callback, function->context, data);
    env->reportPending();
  }
  post(function.get());
}

}  // namespace

extern "C" {

napi_status napi_create_function(
  napi_env env, const char* utf8name, size_t length, napi_callback cb,
  void* data, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (cb == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    std::string name;
    if (utf8name != nullptr) {
      name.assign(
        utf8name, length == NAPI_AUTO_LENGTH ? std::strlen(utf8name) : length
      );
    }
    auto function = jsi::Function::createFromHostFunction(
      rt, jsi::PropNameID::forUtf8(rt, name), 0,
      [env, cb, data](
        jsi::Runtime& runtime, const jsi::Value& self, const jsi::Value* args,
        size_t count
      ) -> jsi::Value {
        jsi::Value returned;
        {
          Scope scope(env);
          napi_callback_info__ info{&self, args, count, data};
          napi_value value = cb(env, &info);
          if (value != nullptr) {
            returned = jsi::Value(runtime, valueOf(value));
          }
        }
        if (env->exception) {
          jsi::Value error = std::move(*env->exception);
          env->exception.reset();
          throw jsi::JSError(runtime, std::move(error));
        }
        return returned;
      }
    );
    *result = env->push(std::move(function));
    return napi_ok;
  });
}

napi_status napi_set_instance_data(
  napi_env env, void* data, napi_finalize finalize_cb, void* finalize_hint
) {
  return guard(env, [&](jsi::Runtime&) {
    env->instanceData = data;
    env->instanceFinalize = finalize_cb;
    env->instanceHint = finalize_hint;
    return napi_ok;
  });
}

napi_status napi_get_instance_data(napi_env env, void** data) {
  return guard(env, [&](jsi::Runtime&) {
    if (data == nullptr) {
      return napi_invalid_arg;
    }
    *data = env->instanceData;
    return napi_ok;
  });
}

napi_status napi_add_env_cleanup_hook(
  napi_env env, napi_cleanup_hook fun, void* arg
) {
  return guard(env, [&](jsi::Runtime&) {
    if (fun == nullptr) {
      return napi_invalid_arg;
    }
    env->cleanupHooks.emplace_back(fun, arg);
    return napi_ok;
  });
}

napi_status napi_get_cb_info(
  napi_env env, napi_callback_info cbinfo, size_t* argc, napi_value* argv,
  napi_value* this_arg, void** data
) {
  return guard(env, [&](jsi::Runtime&) {
    if (cbinfo == nullptr) {
      return napi_invalid_arg;
    }
    if (argv != nullptr) {
      if (argc == nullptr) {
        return napi_invalid_arg;
      }
      for (size_t index = 0; index < *argc; index++) {
        argv[index] = index < cbinfo->count
                        ? env->copy(cbinfo->args[index])
                        : env->push(jsi::Value::undefined());
      }
    }
    if (argc != nullptr) {
      *argc = cbinfo->count;
    }
    if (this_arg != nullptr) {
      *this_arg = env->copy(*cbinfo->self);
    }
    if (data != nullptr) {
      *data = cbinfo->data;
    }
    return napi_ok;
  });
}

napi_status napi_get_global(napi_env env, napi_value* result) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(rt.global());
    return napi_ok;
  });
}

napi_status napi_open_handle_scope(napi_env env, napi_handle_scope* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    // The scope's mark, one past the size, so that no scope is null.
    *result = reinterpret_cast<napi_handle_scope>(env->values.size() + 1);
    return napi_ok;
  });
}

napi_status napi_close_handle_scope(napi_env env, napi_handle_scope scope) {
  return guard(env, [&](jsi::Runtime&) {
    auto mark = reinterpret_cast<size_t>(scope);
    if (mark == 0 || mark - 1 > env->values.size()) {
      return napi_handle_scope_mismatch;
    }
    env->values.resize(mark - 1);
    return napi_ok;
  });
}

napi_status napi_typeof(
  napi_env env, napi_value value, napi_valuetype* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    const jsi::Value& v = valueOf(value);
    if (v.isUndefined()) {
      *result = napi_undefined;
    } else if (v.isNull()) {
      *result = napi_null;
    } else if (v.isBool()) {
      *result = napi_boolean;
    } else if (v.isNumber()) {
      *result = napi_number;
    } else if (v.isString()) {
      *result = napi_string;
    } else if (v.isSymbol()) {
      *result = napi_symbol;
    } else if (v.isBigInt()) {
      *result = napi_bigint;
    } else if (v.getObject(rt).isFunction(rt)) {
      *result = napi_function;
    } else {
      *result = napi_object;
    }
    return napi_ok;
  });
}

napi_status napi_get_undefined(napi_env env, napi_value* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::Value::undefined());
    return napi_ok;
  });
}

napi_status napi_get_boolean(napi_env env, bool value, napi_value* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::Value(value));
    return napi_ok;
  });
}

napi_status napi_get_value_bool(napi_env env, napi_value value, bool* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isBool()) {
      return napi_boolean_expected;
    }
    *result = valueOf(value).getBool();
    return napi_ok;
  });
}

napi_status napi_create_double(napi_env env, double value, napi_value* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::Value(value));
    return napi_ok;
  });
}

napi_status napi_get_value_double(
  napi_env env, napi_value value, double* result
) {
  return guard(env, [&](jsi::Runtime&) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isNumber()) {
      return napi_number_expected;
    }
    *result = valueOf(value).getNumber();
    return napi_ok;
  });
}

napi_status napi_create_bigint_int64(
  napi_env env, int64_t value, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::BigInt::fromInt64(rt, value));
    return napi_ok;
  });
}

napi_status napi_create_bigint_uint64(
  napi_env env, uint64_t value, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::BigInt::fromUint64(rt, value));
    return napi_ok;
  });
}

napi_status napi_get_value_bigint_int64(
  napi_env env, napi_value value, int64_t* result, bool* lossless
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr || lossless == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isBigInt()) {
      return napi_bigint_expected;
    }
    jsi::BigInt bigint = valueOf(value).getBigInt(rt);
    *result = bigint.getInt64(rt);
    *lossless = bigint.isInt64(rt);
    return napi_ok;
  });
}

napi_status napi_get_value_bigint_uint64(
  napi_env env, napi_value value, uint64_t* result, bool* lossless
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr || lossless == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isBigInt()) {
      return napi_bigint_expected;
    }
    jsi::BigInt bigint = valueOf(value).getBigInt(rt);
    *result = bigint.getUint64(rt);
    *lossless = bigint.isUint64(rt);
    return napi_ok;
  });
}

napi_status napi_create_string_utf8(
  napi_env env, const char* str, size_t length, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr || (str == nullptr && length != 0)) {
      return napi_invalid_arg;
    }
    size_t size = length == NAPI_AUTO_LENGTH ? std::strlen(str) : length;
    *result = env->push(
      jsi::String::createFromUtf8(
        rt, reinterpret_cast<const uint8_t*>(str), size
      )
    );
    return napi_ok;
  });
}

napi_status napi_get_value_string_utf8(
  napi_env env, napi_value value, char* buf, size_t bufsize, size_t* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isString()) {
      return napi_string_expected;
    }
    std::string text = valueOf(value).getString(rt).utf8(rt);
    if (buf == nullptr) {
      if (result == nullptr) {
        return napi_invalid_arg;
      }
      *result = text.size();
      return napi_ok;
    }
    if (bufsize == 0) {
      if (result != nullptr) {
        *result = 0;
      }
      return napi_ok;
    }
    size_t copied = std::min(text.size(), bufsize - 1);
    // Don't end within a character.
    while (copied > 0 && copied < text.size() &&
           (static_cast<unsigned char>(text[copied]) & 0xC0U) == 0x80U) {
      copied--;
    }
    std::memcpy(buf, text.data(), copied);
    buf[copied] = '\0';
    if (result != nullptr) {
      *result = copied;
    }
    return napi_ok;
  });
}

napi_status napi_create_object(napi_env env, napi_value* result) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::Object(rt));
    return napi_ok;
  });
}

napi_status napi_get_property(
  napi_env env, napi_value object, napi_value key, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (object == nullptr || key == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(object).isObject()) {
      return napi_object_expected;
    }
    *result = env->push(
      valueOf(object).getObject(rt).getProperty(rt, keyOf(rt, valueOf(key)))
    );
    return napi_ok;
  });
}

napi_status napi_set_property(
  napi_env env, napi_value object, napi_value key, napi_value value
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (object == nullptr || key == nullptr || value == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(object).isObject()) {
      return napi_object_expected;
    }
    valueOf(object).getObject(rt).setProperty(
      rt, keyOf(rt, valueOf(key)), valueOf(value)
    );
    return napi_ok;
  });
}

napi_status napi_create_array_with_length(
  napi_env env, size_t length, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->push(jsi::Array(rt, length));
    return napi_ok;
  });
}

napi_status napi_is_array(napi_env env, napi_value value, bool* result) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    *result =
      valueOf(value).isObject() && valueOf(value).getObject(rt).isArray(rt);
    return napi_ok;
  });
}

napi_status napi_get_array_length(
  napi_env env, napi_value value, uint32_t* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (
      !valueOf(value).isObject() || !valueOf(value).getObject(rt).isArray(rt)
    ) {
      return napi_array_expected;
    }
    *result =
      static_cast<uint32_t>(valueOf(value).getObject(rt).getArray(rt).size(rt));
    return napi_ok;
  });
}

napi_status napi_get_element(
  napi_env env, napi_value object, uint32_t index, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (object == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(object).isObject()) {
      return napi_object_expected;
    }
    *result = env->push(
      valueOf(object).getObject(rt).getProperty(rt, indexKey(rt, index))
    );
    return napi_ok;
  });
}

napi_status napi_set_element(
  napi_env env, napi_value object, uint32_t index, napi_value value
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (object == nullptr || value == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(object).isObject()) {
      return napi_object_expected;
    }
    valueOf(object).getObject(rt).setProperty(
      rt, indexKey(rt, index), valueOf(value)
    );
    return napi_ok;
  });
}

napi_status napi_create_arraybuffer(
  napi_env env, size_t byte_length, void** data, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    auto bytes = std::make_shared<Bytes>(byte_length);
    if (data != nullptr) {
      *data = bytes->data();
    }
    *result = env->push(jsi::ArrayBuffer(rt, bytes));
    return napi_ok;
  });
}

napi_status napi_create_typedarray(
  napi_env env, napi_typedarray_type type, size_t length,
  napi_value arraybuffer, size_t byte_offset, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (
      arraybuffer == nullptr || result == nullptr ||
      static_cast<size_t>(type) >= std::size(kTypedArrays)
    ) {
      return napi_invalid_arg;
    }
    if (
      !valueOf(arraybuffer).isObject() ||
      !valueOf(arraybuffer).getObject(rt).isArrayBuffer(rt)
    ) {
      return napi_invalid_arg;
    }
    jsi::Function constructor =
      rt.global().getPropertyAsFunction(rt, kTypedArrays[type]);
    *result = env->push(constructor.callAsConstructor(
      rt, valueOf(arraybuffer), static_cast<double>(byte_offset),
      static_cast<double>(length)
    ));
    return napi_ok;
  });
}

napi_status napi_is_typedarray(napi_env env, napi_value value, bool* result) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    *result = false;
    if (!valueOf(value).isObject()) {
      return napi_ok;
    }
    jsi::Object global = rt.global();
    bool view = global.getPropertyAsObject(rt, "ArrayBuffer")
                  .getPropertyAsFunction(rt, "isView")
                  .call(rt, valueOf(value))
                  .getBool();
    *result = view && !valueOf(value).getObject(rt).instanceOf(
                        rt, global.getPropertyAsFunction(rt, "DataView")
                      );
    return napi_ok;
  });
}

napi_status napi_get_typedarray_info(
  napi_env env, napi_value typedarray, napi_typedarray_type* type,
  size_t* length, void** data, napi_value* arraybuffer, size_t* byte_offset
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (typedarray == nullptr || !valueOf(typedarray).isObject()) {
      return napi_invalid_arg;
    }
    jsi::Object array = valueOf(typedarray).getObject(rt);
    jsi::Object global = rt.global();
    size_t kind = 0;
    while (kind < std::size(kTypedArrays) &&
           !array.instanceOf(
             rt, global.getPropertyAsFunction(rt, kTypedArrays[kind])
           )) {
      kind++;
    }
    if (kind == std::size(kTypedArrays)) {
      return napi_invalid_arg;
    }
    auto offset =
      static_cast<size_t>(array.getProperty(rt, "byteOffset").getNumber());
    jsi::Object buffer = array.getPropertyAsObject(rt, "buffer");
    if (type != nullptr) {
      *type = static_cast<napi_typedarray_type>(kind);
    }
    if (length != nullptr) {
      *length =
        static_cast<size_t>(array.getProperty(rt, "length").getNumber());
    }
    if (data != nullptr) {
      jsi::ArrayBuffer bytes = buffer.getArrayBuffer(rt);
      *data = bytes.size(rt) == 0 ? nullptr : bytes.data(rt) + offset;
    }
    if (byte_offset != nullptr) {
      *byte_offset = offset;
    }
    if (arraybuffer != nullptr) {
      *arraybuffer = env->push(std::move(buffer));
    }
    return napi_ok;
  });
}

napi_status napi_call_function(
  napi_env env, napi_value recv, napi_value func, size_t argc,
  const napi_value* argv, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (func == nullptr || (argc > 0 && argv == nullptr)) {
      return napi_invalid_arg;
    }
    if (
      !valueOf(func).isObject() || !valueOf(func).getObject(rt).isFunction(rt)
    ) {
      return napi_function_expected;
    }
    jsi::Function function = valueOf(func).getObject(rt).getFunction(rt);
    std::vector<jsi::Value> args = argumentsOf(rt, argc, argv);
    jsi::Value returned =
      recv != nullptr && valueOf(recv).isObject()
        ? function.callWithThis(
            rt, valueOf(recv).getObject(rt),
            static_cast<const jsi::Value*>(args.data()), args.size()
          )
        : function.call(
            rt, static_cast<const jsi::Value*>(args.data()), args.size()
          );
    if (result != nullptr) {
      *result = env->push(std::move(returned));
    }
    return napi_ok;
  });
}

napi_status napi_new_instance(
  napi_env env, napi_value constructor, size_t argc, const napi_value* argv,
  napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (
      constructor == nullptr || result == nullptr ||
      (argc > 0 && argv == nullptr)
    ) {
      return napi_invalid_arg;
    }
    if (
      !valueOf(constructor).isObject() ||
      !valueOf(constructor).getObject(rt).isFunction(rt)
    ) {
      return napi_function_expected;
    }
    std::vector<jsi::Value> args = argumentsOf(rt, argc, argv);
    *result =
      env->push(valueOf(constructor)
                  .getObject(rt)
                  .getFunction(rt)
                  .callAsConstructor(
                    rt, static_cast<const jsi::Value*>(args.data()), args.size()
                  ));
    return napi_ok;
  });
}

napi_status napi_create_reference(
  napi_env env, napi_value value, uint32_t initial_refcount, napi_ref* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    auto* reference = new napi_ref__();
    if (initial_refcount == 0 && valueOf(value).isObject()) {
      reference->weak.emplace(rt, valueOf(value).getObject(rt));
    } else {
      reference->strong.emplace(rt, valueOf(value));
    }
    env->references.insert(reference);
    *result = reference;
    return napi_ok;
  });
}

napi_status napi_wrap(
  napi_env env, napi_value js_object, void* native_object,
  napi_finalize finalize_cb, void* finalize_hint, napi_ref* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (js_object == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(js_object).isObject()) {
      return napi_object_expected;
    }
    jsi::Object object = valueOf(js_object).getObject(rt);
    Wrap* state = ensureState(env, object);
    if (state == nullptr) {
      return napi_invalid_arg;
    }
    {
      std::scoped_lock lock(env->shared->mutex);
      if (state->wrapped) {
        return napi_invalid_arg;
      }
      state->wrapped = true;
      state->data = native_object;
      state->finalize = finalize_cb;
      state->hint = finalize_hint;
    }
    if (result != nullptr) {
      return napi_create_reference(env, js_object, 0, result);
    }
    return napi_ok;
  });
}

napi_status napi_unwrap(napi_env env, napi_value js_object, void** result) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (js_object == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(js_object).isObject()) {
      return napi_object_expected;
    }
    Wrap* state = stateOf(env, valueOf(js_object).getObject(rt));
    if (state == nullptr) {
      return napi_invalid_arg;
    }
    std::scoped_lock lock(env->shared->mutex);
    if (!state->wrapped) {
      return napi_invalid_arg;
    }
    *result = state->data;
    return napi_ok;
  });
}

napi_status napi_type_tag_object(
  napi_env env, napi_value value, const napi_type_tag* type_tag
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || type_tag == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isObject()) {
      return napi_object_expected;
    }
    Wrap* state = ensureState(env, valueOf(value).getObject(rt));
    if (state == nullptr || state->tagged) {
      return napi_invalid_arg;
    }
    state->tagged = true;
    state->tag = *type_tag;
    return napi_ok;
  });
}

napi_status napi_check_object_type_tag(
  napi_env env, napi_value value, const napi_type_tag* type_tag, bool* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (value == nullptr || type_tag == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (!valueOf(value).isObject()) {
      return napi_object_expected;
    }
    Wrap* state = stateOf(env, valueOf(value).getObject(rt));
    *result = state != nullptr && state->tagged &&
              state->tag.lower == type_tag->lower &&
              state->tag.upper == type_tag->upper;
    return napi_ok;
  });
}

napi_status napi_get_reference_value(
  napi_env env, napi_ref ref, napi_value* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (ref == nullptr || result == nullptr) {
      return napi_invalid_arg;
    }
    if (ref->strong) {
      *result = env->copy(*ref->strong);
    } else if (ref->weak) {
      jsi::Value value = ref->weak->lock(rt);
      *result = value.isUndefined() ? nullptr : env->push(std::move(value));
    } else {
      *result = nullptr;
    }
    return napi_ok;
  });
}

napi_status napi_delete_reference(napi_env env, napi_ref ref) {
  if (env == nullptr || ref == nullptr) {
    return napi_invalid_arg;
  }
  // The environment's teardown freed what it had.
  if (env->references.erase(ref) == 0) {
    return napi_invalid_arg;
  }
  if (!env->live) {
    if (ref->strong) {
      leak(std::move(*ref->strong));
    }
    if (ref->weak) {
      leak(std::move(*ref->weak));
    }
    ref->strong.reset();
    ref->weak.reset();
  }
  delete ref;
  return napi_ok;
}

napi_status napi_create_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
) {
  return createError(env, "Error", code, msg, result);
}

napi_status napi_create_type_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
) {
  return createError(env, "TypeError", code, msg, result);
}

napi_status napi_create_range_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
) {
  return createError(env, "RangeError", code, msg, result);
}

napi_status napi_throw(napi_env env, napi_value error) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (error == nullptr) {
      return napi_invalid_arg;
    }
    env->exception.emplace(rt, valueOf(error));
    return napi_ok;
  });
}

napi_status napi_is_exception_pending(napi_env env, bool* result) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    *result = env->exception.has_value();
    return napi_ok;
  });
}

napi_status napi_get_and_clear_last_exception(
  napi_env env, napi_value* result
) {
  return guard(env, [&](jsi::Runtime&) {
    if (result == nullptr) {
      return napi_invalid_arg;
    }
    if (!env->exception) {
      *result = env->push(jsi::Value::undefined());
      return napi_ok;
    }
    *result = env->push(std::move(*env->exception));
    env->exception.reset();
    return napi_ok;
  });
}

napi_status napi_create_promise(
  napi_env env, napi_deferred* deferred, napi_value* promise
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (deferred == nullptr || promise == nullptr) {
      return napi_invalid_arg;
    }
    auto* made = new napi_deferred__();
    auto executor = jsi::Function::createFromHostFunction(
      rt, jsi::PropNameID::forAscii(rt, "executor"), 2,
      [made](
        jsi::Runtime& runtime, const jsi::Value&, const jsi::Value* args,
        size_t count
      ) {
        if (count >= 2) {
          made->resolve.emplace(runtime, args[0]);
          made->reject.emplace(runtime, args[1]);
        }
        return jsi::Value::undefined();
      }
    );
    jsi::Value created;
    try {
      created = rt.global()
                  .getPropertyAsFunction(rt, "Promise")
                  .callAsConstructor(rt, executor);
    } catch (...) {
      delete made;
      throw;
    }
    env->deferreds.insert(made);
    *deferred = made;
    *promise = env->push(std::move(created));
    return napi_ok;
  });
}

namespace {

napi_status settle(
  napi_env env, napi_deferred deferred, napi_value value, bool resolve
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (
      deferred == nullptr || value == nullptr ||
      env->deferreds.erase(deferred) == 0
    ) {
      return napi_invalid_arg;
    }
    std::unique_ptr<napi_deferred__> owned(deferred);
    std::optional<jsi::Value>& settler =
      resolve ? owned->resolve : owned->reject;
    if (!settler) {
      return napi_generic_failure;
    }
    settler->getObject(rt).getFunction(rt).call(rt, valueOf(value));
    return napi_ok;
  });
}

}  // namespace

napi_status napi_resolve_deferred(
  napi_env env, napi_deferred deferred, napi_value resolution
) {
  return settle(env, deferred, resolution, true);
}

napi_status napi_reject_deferred(
  napi_env env, napi_deferred deferred, napi_value rejection
) {
  return settle(env, deferred, rejection, false);
}

napi_status napi_create_threadsafe_function(
  napi_env env, napi_value func, napi_value /*async_resource*/,
  napi_value /*async_resource_name*/, size_t /*max_queue_size*/,
  size_t initial_thread_count, void* thread_finalize_data,
  napi_finalize thread_finalize_cb, void* context,
  napi_threadsafe_function_call_js call_js_cb, napi_threadsafe_function* result
) {
  return guard(env, [&](jsi::Runtime& rt) {
    if (
      result == nullptr || initial_thread_count == 0 ||
      (func == nullptr && call_js_cb == nullptr)
    ) {
      return napi_invalid_arg;
    }
    // The queue is unbounded, which a nonblocking call, the module's only
    // kind, can't tell from a bounded one with room.
    auto function = std::make_shared<napi_threadsafe_function__>();
    function->env = env;
    if (func != nullptr) {
      function->function.emplace(rt, valueOf(func));
    }
    function->context = context;
    function->call = call_js_cb;
    function->finalizeData = thread_finalize_data;
    function->finalize = thread_finalize_cb;
    function->threads = initial_thread_count;
    function->self = function;
    env->functions.insert(function);
    env->host->hold();
    *result = function.get();
    return napi_ok;
  });
}

napi_status napi_call_threadsafe_function(
  napi_threadsafe_function func, void* data,
  napi_threadsafe_function_call_mode /*is_blocking*/
) {
  if (func == nullptr) {
    return napi_invalid_arg;
  }
  {
    std::scoped_lock lock(func->mutex);
    if (func->closing) {
      return napi_closing;
    }
    func->queue.push_back(data);
    if (func->posted) {
      return napi_ok;
    }
    func->posted = true;
  }
  post(func);
  return napi_ok;
}

napi_status napi_ref_threadsafe_function(
  napi_env env, napi_threadsafe_function func
) {
  if (env == nullptr || func == nullptr) {
    return napi_invalid_arg;
  }
  if (!func->referenced && !func->finalized) {
    func->referenced = true;
    env->host->hold();
  }
  return napi_ok;
}

napi_status napi_unref_threadsafe_function(
  napi_env env, napi_threadsafe_function func
) {
  if (env == nullptr || func == nullptr) {
    return napi_invalid_arg;
  }
  if (func->referenced) {
    func->referenced = false;
    env->host->release();
  }
  return napi_ok;
}

napi_status napi_release_threadsafe_function(
  napi_threadsafe_function func, napi_threadsafe_function_release_mode mode
) {
  if (func == nullptr) {
    return napi_invalid_arg;
  }
  {
    std::scoped_lock lock(func->mutex);
    if (func->threads == 0) {
      return napi_invalid_arg;
    }
    func->threads--;
    if (mode == napi_tsfn_abort) {
      func->aborted = true;
      drop(func, func->queue);
    }
    if (func->threads > 0 && !func->aborted) {
      return napi_ok;
    }
    func->closing = true;
    func->finalizing = true;
    if (func->posted) {
      return napi_ok;
    }
    func->posted = true;
  }
  post(func);
  return napi_ok;
}

}  // extern "C"

namespace mln::napi {

Env::Env(jsi::Runtime& runtime, std::shared_ptr<Host> host)
    : env_(new napi_env__(runtime, std::move(host))) {}

Env::~Env() {
  if (env_->live) {
    teardown(true);
  }
  delete env_;
}

jsi::Object Env::load() {
  jsi::Runtime& rt = env_->runtime;
  Scope scope(env_);
  napi_value exports = env_->push(jsi::Object(rt));
  napi_value returned = napi_register_module_v1(env_, exports);
  if (env_->exception) {
    jsi::Value error = std::move(*env_->exception);
    env_->exception.reset();
    throw jsi::JSError(rt, std::move(error));
  }
  const jsi::Value& result = valueOf(returned != nullptr ? returned : exports);
  return jsi::Value(rt, result).getObject(rt);
}

void Env::teardown(bool runtimeLive) {
  napi_env env = env_;
  if (!env->live) {
    return;
  }
  // The cleanup hooks, last added first, while the runtime is live.
  env->live = runtimeLive;
  {
    std::optional<Scope> scope;
    if (runtimeLive) {
      scope.emplace(env);
    }
    while (!env->cleanupHooks.empty()) {
      auto [hook, arg] = env->cleanupHooks.back();
      env->cleanupHooks.pop_back();
      hook(arg);
    }
    auto functions = std::move(env->functions);
    env->functions.clear();
    for (const auto& function : functions) {
      finalizeFunction(env, function.get());
    }
    // What the module wrapped, and the finalizers that the collector queued,
    // which run once, before the runtime ends.
    std::vector<Finalizer> finalizers;
    {
      std::scoped_lock lock(env->shared->mutex);
      env->shared->closed = true;
      finalizers.swap(env->shared->finalizers);
      for (const jsi::NativeState* state : env->shared->states) {
        auto* wrap = const_cast<Wrap*>(static_cast<const Wrap*>(state));
        if (wrap->wrapped && wrap->finalize != nullptr) {
          finalizers.push_back({wrap->finalize, wrap->data, wrap->hint});
        }
        wrap->wrapped = false;
      }
    }
    for (const Finalizer& finalizer : finalizers) {
      finalizer.callback(env, finalizer.data, finalizer.hint);
      if (runtimeLive) {
        env->reportPending();
      }
    }
    if (env->instanceFinalize != nullptr) {
      env->instanceFinalize(env, env->instanceData, env->instanceHint);
    }
    env->instanceData = nullptr;
    env->instanceFinalize = nullptr;
  }
  env->live = false;
  if (!runtimeLive) {
    for (napi_ref reference : env->references) {
      if (reference->strong) {
        leak(std::move(*reference->strong));
      }
      if (reference->weak) {
        leak(std::move(*reference->weak));
      }
    }
    for (napi_deferred deferred : env->deferreds) {
      if (deferred->resolve) {
        leak(std::move(*deferred->resolve));
      }
      if (deferred->reject) {
        leak(std::move(*deferred->reject));
      }
    }
    if (env->exception) {
      leak(std::move(*env->exception));
    }
    for (jsi::Value& value : env->values) {
      leak(std::move(value));
    }
  }
  for (napi_ref reference : env->references) {
    delete reference;
  }
  env->references.clear();
  for (napi_deferred deferred : env->deferreds) {
    delete deferred;
  }
  env->deferreds.clear();
  env->exception.reset();
  env->values.clear();
}

}  // namespace mln::napi
