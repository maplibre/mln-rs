# The native module's runtime

What the generated code (`../generated`) shares, which no item of the binding
surface names. It has two backends: `napi/`, over Node-API 8 through `napi-sys`,
and in the browser build (`target_family = "wasm"`) `web/`, over wasm-bindgen.
The rest is written against the `Cx` and `Value` that a backend gives, so every
host gets the same native table.

- `mod.rs`: the native table's own functions, calls into the library under a
  panic catch, and the library's errors as `MapLibreError`s.
- `object.rs`: an object's one JavaScript object, its handle and teardown, and
  the identities that map the library's objects to their JavaScript objects.
- `completion.rs`: completions as promises.
- `stream.rs`, `wake.rs`: callbacks as `Stream`s, and wakes as `Signal`s, with
  their bounded queues.
- `value.rs`: the binding vocabulary's values in JavaScript's types.
- `testing.rs`: sources of items, wakes and completions that the package's tests
  drive.
- `napi/`: the environment's context and values, the module's registration and
  per-environment data, wrapping, and the dispatcher, one thread-safe function
  per environment, which hands what the library's threads deliver to JavaScript.
- `web/`: the browser's context, whose values are indices among the call's own
  `JsValue`s, the native table as the object that the module's `native()` export
  makes, wrapping through a `WeakMap` and a `FinalizationRegistry`, the web
  objects that a call lends the library, and the dispatcher, a microtask that
  runs what the library hands back once the code that runs returns.

The handwritten TypeScript beside it (`*.ts`) holds the classes that the native
table makes: `Stream`, `Signal`, and the hooks that bind the table.

## The browser

The browser build has one thread, which runs JavaScript and the library's own
tasks (`mln_runtime::web`), so nothing that the library hands back runs inside
the call that started it: the dispatcher queues it for a microtask. A web object
that a call takes, such as a canvas or a `WebGLTexture`, goes in the FFI
runtime's table of the instance's objects for the call, which the library
resolves and references before the call returns (ffi/runtime/src/render_target),
and leaves it as the call returns; one that the library gives back, such as a
frame's texture, is its own entry's object.

## Node-API

The module needs Node-API 8 (`node_api_module_get_api_version_v1`), and calls
only these functions:

- Module and environment: `napi_create_function`, `napi_set_instance_data`,
  `napi_get_instance_data`, `napi_add_env_cleanup_hook`, `napi_get_cb_info`,
  `napi_get_global`, `napi_open_handle_scope`, `napi_close_handle_scope`.
- Values: `napi_typeof`, `napi_get_undefined`, `napi_get_boolean`,
  `napi_get_value_bool`, `napi_create_double`, `napi_get_value_double`,
  `napi_create_bigint_int64`, `napi_create_bigint_uint64`,
  `napi_get_value_bigint_int64`, `napi_get_value_bigint_uint64`,
  `napi_create_string_utf8`, `napi_get_value_string_utf8`, `napi_create_object`,
  `napi_get_property`, `napi_set_property`, `napi_create_array_with_length`,
  `napi_is_array`, `napi_get_array_length`, `napi_get_element`,
  `napi_set_element`, `napi_create_arraybuffer`, `napi_create_typedarray`,
  `napi_is_typedarray`, `napi_get_typedarray_info`, `napi_call_function`,
  `napi_new_instance`.
- Objects: `napi_wrap`, `napi_unwrap`, `napi_type_tag_object`,
  `napi_check_object_type_tag`, `napi_create_reference`,
  `napi_get_reference_value`, `napi_delete_reference`.
- Errors: `napi_create_error`, `napi_create_type_error`,
  `napi_create_range_error`, `napi_throw`, `napi_is_exception_pending`,
  `napi_get_and_clear_last_exception`.
- Promises: `napi_create_promise`, `napi_resolve_deferred`,
  `napi_reject_deferred`.
- The dispatcher: `napi_create_threadsafe_function`,
  `napi_call_threadsafe_function`, `napi_ref_threadsafe_function`,
  `napi_unref_threadsafe_function`, `napi_release_threadsafe_function`.

On OpenHarmony, whose ArkTS finds a module that its library registered as it
loaded rather than by its entry's symbol, the module also calls
`napi_module_register`, from the library's initializer. React Native's Hermes
has no Node-API: the React Native package's shim (`react-native/cpp`) implements
the functions above, and no others, over JSI.
