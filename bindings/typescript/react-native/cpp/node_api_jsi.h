// Node-API over JSI: the subset of Node-API that the TypeScript binding's
// native module, mln_js, calls (bindings/typescript/src/runtime/README.md),
// for a JSI runtime such as React Native's Hermes, which has no Node-API of
// its own.
//
// The C declarations are those functions, with Node-API's types and ABI, which
// node_api_jsi.cpp defines for the module to link against. The C++ API below
// them is the host's: it makes an environment for a runtime and the thread
// that runs it, loads the module into it, and tears it down.

#ifndef MLN_NODE_API_JSI_H
#define MLN_NODE_API_JSI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct napi_env__* napi_env;
typedef struct napi_value__* napi_value;
typedef struct napi_ref__* napi_ref;
typedef struct napi_handle_scope__* napi_handle_scope;
typedef struct napi_callback_info__* napi_callback_info;
typedef struct napi_deferred__* napi_deferred;
typedef struct napi_threadsafe_function__* napi_threadsafe_function;

typedef enum {
  napi_ok,
  napi_invalid_arg,
  napi_object_expected,
  napi_string_expected,
  napi_name_expected,
  napi_function_expected,
  napi_number_expected,
  napi_boolean_expected,
  napi_array_expected,
  napi_generic_failure,
  napi_pending_exception,
  napi_cancelled,
  napi_escape_called_twice,
  napi_handle_scope_mismatch,
  napi_callback_scope_mismatch,
  napi_queue_full,
  napi_closing,
  napi_bigint_expected,
} napi_status;

typedef enum {
  napi_undefined,
  napi_null,
  napi_boolean,
  napi_number,
  napi_string,
  napi_symbol,
  napi_object,
  napi_function,
  napi_external,
  napi_bigint,
} napi_valuetype;

typedef enum {
  napi_int8_array,
  napi_uint8_array,
  napi_uint8_clamped_array,
  napi_int16_array,
  napi_uint16_array,
  napi_int32_array,
  napi_uint32_array,
  napi_float32_array,
  napi_float64_array,
  napi_bigint64_array,
  napi_biguint64_array,
} napi_typedarray_type;

typedef enum {
  napi_tsfn_release,
  napi_tsfn_abort
} napi_threadsafe_function_release_mode;

typedef enum {
  napi_tsfn_nonblocking,
  napi_tsfn_blocking,
} napi_threadsafe_function_call_mode;

typedef struct {
  uint64_t lower;
  uint64_t upper;
} napi_type_tag;

typedef napi_value (*napi_callback)(napi_env env, napi_callback_info info);
typedef void (*napi_finalize)(napi_env env, void* data, void* hint);
typedef void (*napi_cleanup_hook)(void* arg);
typedef void (*napi_threadsafe_function_call_js)(
  napi_env env, napi_value js_callback, void* context, void* data
);

#define NAPI_AUTO_LENGTH SIZE_MAX

// The module and its environment.
napi_status napi_create_function(
  napi_env env, const char* utf8name, size_t length, napi_callback cb,
  void* data, napi_value* result
);
napi_status napi_set_instance_data(
  napi_env env, void* data, napi_finalize finalize_cb, void* finalize_hint
);
napi_status napi_get_instance_data(napi_env env, void** data);
napi_status napi_add_env_cleanup_hook(
  napi_env env, napi_cleanup_hook fun, void* arg
);
napi_status napi_get_cb_info(
  napi_env env, napi_callback_info cbinfo, size_t* argc, napi_value* argv,
  napi_value* this_arg, void** data
);
napi_status napi_get_global(napi_env env, napi_value* result);
napi_status napi_open_handle_scope(napi_env env, napi_handle_scope* result);
napi_status napi_close_handle_scope(napi_env env, napi_handle_scope scope);

// Values.
napi_status napi_typeof(napi_env env, napi_value value, napi_valuetype* result);
napi_status napi_get_undefined(napi_env env, napi_value* result);
napi_status napi_get_boolean(napi_env env, bool value, napi_value* result);
napi_status napi_get_value_bool(napi_env env, napi_value value, bool* result);
napi_status napi_create_double(napi_env env, double value, napi_value* result);
napi_status napi_get_value_double(
  napi_env env, napi_value value, double* result
);
napi_status napi_create_bigint_int64(
  napi_env env, int64_t value, napi_value* result
);
napi_status napi_create_bigint_uint64(
  napi_env env, uint64_t value, napi_value* result
);
napi_status napi_get_value_bigint_int64(
  napi_env env, napi_value value, int64_t* result, bool* lossless
);
napi_status napi_get_value_bigint_uint64(
  napi_env env, napi_value value, uint64_t* result, bool* lossless
);
napi_status napi_create_string_utf8(
  napi_env env, const char* str, size_t length, napi_value* result
);
napi_status napi_get_value_string_utf8(
  napi_env env, napi_value value, char* buf, size_t bufsize, size_t* result
);
napi_status napi_create_object(napi_env env, napi_value* result);
napi_status napi_get_property(
  napi_env env, napi_value object, napi_value key, napi_value* result
);
napi_status napi_set_property(
  napi_env env, napi_value object, napi_value key, napi_value value
);
napi_status napi_create_array_with_length(
  napi_env env, size_t length, napi_value* result
);
napi_status napi_is_array(napi_env env, napi_value value, bool* result);
napi_status napi_get_array_length(
  napi_env env, napi_value value, uint32_t* result
);
napi_status napi_get_element(
  napi_env env, napi_value object, uint32_t index, napi_value* result
);
napi_status napi_set_element(
  napi_env env, napi_value object, uint32_t index, napi_value value
);
napi_status napi_create_arraybuffer(
  napi_env env, size_t byte_length, void** data, napi_value* result
);
napi_status napi_create_typedarray(
  napi_env env, napi_typedarray_type type, size_t length,
  napi_value arraybuffer, size_t byte_offset, napi_value* result
);
napi_status napi_is_typedarray(napi_env env, napi_value value, bool* result);
napi_status napi_get_typedarray_info(
  napi_env env, napi_value typedarray, napi_typedarray_type* type,
  size_t* length, void** data, napi_value* arraybuffer, size_t* byte_offset
);
napi_status napi_call_function(
  napi_env env, napi_value recv, napi_value func, size_t argc,
  const napi_value* argv, napi_value* result
);
napi_status napi_new_instance(
  napi_env env, napi_value constructor, size_t argc, const napi_value* argv,
  napi_value* result
);

// Objects.
napi_status napi_wrap(
  napi_env env, napi_value js_object, void* native_object,
  napi_finalize finalize_cb, void* finalize_hint, napi_ref* result
);
napi_status napi_unwrap(napi_env env, napi_value js_object, void** result);
napi_status napi_type_tag_object(
  napi_env env, napi_value value, const napi_type_tag* type_tag
);
napi_status napi_check_object_type_tag(
  napi_env env, napi_value value, const napi_type_tag* type_tag, bool* result
);
napi_status napi_create_reference(
  napi_env env, napi_value value, uint32_t initial_refcount, napi_ref* result
);
napi_status napi_get_reference_value(
  napi_env env, napi_ref ref, napi_value* result
);
napi_status napi_delete_reference(napi_env env, napi_ref ref);

// Errors.
napi_status napi_create_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
);
napi_status napi_create_type_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
);
napi_status napi_create_range_error(
  napi_env env, napi_value code, napi_value msg, napi_value* result
);
napi_status napi_throw(napi_env env, napi_value error);
napi_status napi_is_exception_pending(napi_env env, bool* result);
napi_status napi_get_and_clear_last_exception(napi_env env, napi_value* result);

// Promises.
napi_status napi_create_promise(
  napi_env env, napi_deferred* deferred, napi_value* promise
);
napi_status napi_resolve_deferred(
  napi_env env, napi_deferred deferred, napi_value resolution
);
napi_status napi_reject_deferred(
  napi_env env, napi_deferred deferred, napi_value rejection
);

// Thread-safe functions.
napi_status napi_create_threadsafe_function(
  napi_env env, napi_value func, napi_value async_resource,
  napi_value async_resource_name, size_t max_queue_size,
  size_t initial_thread_count, void* thread_finalize_data,
  napi_finalize thread_finalize_cb, void* context,
  napi_threadsafe_function_call_js call_js_cb, napi_threadsafe_function* result
);
napi_status napi_call_threadsafe_function(
  napi_threadsafe_function func, void* data,
  napi_threadsafe_function_call_mode is_blocking
);
napi_status napi_ref_threadsafe_function(
  napi_env env, napi_threadsafe_function func
);
napi_status napi_unref_threadsafe_function(
  napi_env env, napi_threadsafe_function func
);
napi_status napi_release_threadsafe_function(
  napi_threadsafe_function func, napi_threadsafe_function_release_mode mode
);

// The module's entries, which mln_js defines.
int32_t node_api_module_get_api_version_v1(void);
napi_value napi_register_module_v1(napi_env env, napi_value exports);

#ifdef __cplusplus
}

#include <functional>
#include <memory>

#include <jsi/jsi.h>

namespace mln::napi {

/// What an environment needs of the host that runs its runtime.
class Host {
 public:
  Host() = default;
  Host(const Host&) = delete;
  Host& operator=(const Host&) = delete;
  Host(Host&&) = delete;
  Host& operator=(Host&&) = delete;
  virtual ~Host() = default;

  /// Runs `task` on the runtime's thread, in a task of its own, after which
  /// the host drains the runtime's microtasks. Any thread calls it, and a
  /// task that the host drops as it shuts down is never run.
  virtual void post(std::function<void()> task) = 0;

  /// Keeps the host's loop alive until a matching `release`, as a ref'd
  /// thread-safe function does. A host whose loop lives as long as its app,
  /// such as React Native's, ignores it.
  virtual void hold() {}

  /// Ends a `hold`.
  virtual void release() {}

  /// Reports an exception that a thread-safe function's call left pending,
  /// which nothing else catches.
  virtual void uncaught(
    facebook::jsi::Runtime& runtime, const facebook::jsi::Value& error
  ) = 0;
};

/// An environment: the Node-API state of one runtime, on its thread.
class Env {
 public:
  /// An environment for `runtime`, which `host` runs. Only the runtime's
  /// thread uses it.
  Env(facebook::jsi::Runtime& runtime, std::shared_ptr<Host> host);
  Env(const Env&) = delete;
  Env& operator=(const Env&) = delete;
  Env(Env&&) = delete;
  Env& operator=(Env&&) = delete;
  /// Tears the environment down, if `teardown` didn't.
  ~Env();

  /// Loads mln_js into the environment: a new object with the module's
  /// exports, which `napi_register_module_v1` defined. Throws its error.
  facebook::jsi::Object load();

  /// Ends the environment while its runtime is live, as a host shuts down:
  /// runs the cleanup hooks, ends the thread-safe functions, finalizes what
  /// the module wrapped and its instance data, and frees its references.
  /// The runtime's objects call no finalizer after. Calls into the runtime,
  /// unless `runtimeLive` is false, as when the runtime is already being
  /// destroyed, which leaks the values that it would release.
  void teardown(bool runtimeLive = true);

 private:
  napi_env env_;
};

}  // namespace mln::napi

#endif

#endif
