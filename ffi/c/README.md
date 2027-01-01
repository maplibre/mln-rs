# mln-rs-c

This crate builds `libmaplibre_native_c`. The
[application schema](../rpc/src/api/mod.rs) defines RPC operations and types.
[The C headers](include/) define the transport, platform integration and
functions exposed directly by the library.
[maplibre-native-ffi](https://github.com/maplibre/maplibre-native-ffi) packages
the library for each platform.

## Calling the application API

Include `maplibre_rpc.h` for the generated C client. Before calling it, compare
`mln_rpc_compatibility_id()` with `MLN_RPC_COMPATIBILITY_ID`. Epoch zero
requires matching schemas. Later epochs use the epoch number.

Each client owns its scratch space and the most recent reply. Strings and
sequences borrowed from a reply remain valid until the next call or close.
Handles have their own lifetimes.

```c
mln_rpc_client client = {0};
mln_msg_create_expression input = {.json = mln_buffer_view_from_cstr("1")};
uint64_t expression;
if (mln_rpc_create_expression(&client, input, &expression, NULL) == MLN_STATUS_OK) {
  mln_msg_expression_inputs inputs = {0};
  mln_buffer_view json;
  if (mln_rpc_evaluate_expression(&client, expression, inputs, &json, NULL) == MLN_STATUS_OK) {
    keep_copy(json);
  }
  mln_handle_dispose(expression, NULL);
}
mln_rpc_close(&client);
```

The [TypeScript binding](../../bindings/typescript/README.md) exposes the
browser operations on typed owners. Use an owner's `id` when a call borrows a
handle.

### Asynchronous calls

Create a mailbox with `mln_mailbox_create`. A wake signals the transition from
empty to readable. Schedule a drain on the host thread. A wake may run before
submission returns, so register the pending call first. Use a distinct nonzero
correlation for each outstanding call. On a submission error remove it
immediately. A native caller can pass zero for both mailbox and correlation on a
command to skip the reply and log any failure after submission. Queries and
lifecycle operations require a mailbox.

Creating a map returns an owned handle immediately. Queue commands on it while
waiting for the readiness reply. In JavaScript, use
`await using map = runtime.createMap(options)` and await `map.ready` before
reading a snapshot. Cancelling the reply leaves the handle with the caller.
Release or dispose it even if readiness fails. Keep servicing a caller-driven
target until map release completes.

`mln_mailbox_drain` takes all ready envelopes in publication order. Each tracked
call produces one terminal envelope with its correlation, status and map
generations. Cancel a pending reply with `mln_rpc_cancel`. The first published
result wins, and a command that ran keeps its effects. Disposing the mailbox
abandons unread and pending replies. The browser client drains on a microtask
and accepts an optional `AbortSignal` on asynchronous calls.

Use `set_runtime_events` to subscribe a mailbox to a runtime. Its event batches
arrive as notices with opcode and correlation zero, in order with replies. A new
subscription replaces the previous destination. Disabling delivery leaves
already published notices readable. Decode them with `mln_wire_read_notice`
while the reply is alive. Browser clients receive owned values in `onNotice` and
may submit more work there.

Read the latest published state with `map_snapshot`. To observe a command's
effects, wait for its reply first. `set_map_settings` applies all supplied
settings together and leaves omitted settings alone. A supplied group such as
momentum replaces the whole group. Use `Unbounded` to clear geographic bounds
and `Bounded` to restrict the camera, even when the rectangle is the whole
world.

Camera commands reply when applied. To also learn when a jump, ease or flight
ends, set `end_token` on the command. The mailbox publishes one `TransitionEnd`
notice with that token, map, outcome and generation. An immediate change can end
before its applied reply. Cancelling the reply leaves the transition and its
notice intact. Use `cancel_camera_transitions` to stop motion, optionally by a
shared `transition_id`.

Each mailbox budgets 512 KiB apiece for logs and runtime event batches between
drains, including envelope storage. When a stream runs out of room, it drops the
incoming batch and later batches of that stream until the next drain. One
`Overflow` notice at the first loss reports the number of dropped log records
and individual events for the drain. Replies, requests, cancellation and
resource release notices remain deliverable. Limit outstanding requests to bound
the storage used by their replies and bulk data.

### Logging

Use `set_logging` with a subscription ID to receive process-wide `Log` notices.
Choose which levels also go to the platform log. Native hosts can select levels
to publish on the log thread. The default sends info and warnings there and
publishes errors inline. A crash always publishes inline. A log wake may drain
the mailbox immediately. Schedule other calls after the wake returns. If the
native log thread already has 1,024 records waiting, further asynchronous
records count toward the mailbox's dropped log total.

Replace the subscription or pass `None` to restore platform logging. Each record
goes to the subscription active when it was logged. `LogsReleased` marks its
last delivery.

### Host requests

A successful drain transfers the `request` handle in each `TransformRequest`,
`ResourceRequest` or `TileRequest` notice to the host. Read the task's `input`.
Answer once, on any thread, or dispose of the handle to fail the request.
Closing the mailbox fails unread requests. Already drained requests remain
answerable after closing the mailbox or replacing the service.

Enable `set_resource_transform` to receive the original URL and resource type
before each network attempt, including retries. Use `answer_transform` to send
the request unchanged, rewrite the URL, add headers or report a failure. The
host owns the handle until it submits a decodable answer. Invalid changes such
as a managed header consume the request and fail it without sending it.

Use `set_resource_provider` to serve network requests matching a resource type
and URL prefix. Routes match before transforms. An empty route list serves all
requests. Pass `None` to remove the provider. A resource request's payload holds
any cached bytes withheld pending revalidation. Use `answer_resource` to return
data in the bulk payload, report no content, revalidate, fail, or pass the
request back to the normal loader.

A `RequestCancelled` notice follows the corresponding request if the engine
stops waiting. Stop work and dispose of the request if it is still outstanding.
The notice borrows the handle. Receiving it after answering requires no action.
A host can also check `resource_cancelled` before preparing an answer.

Use `register_tile_source` on a registry builder with a subscription ID unique
on the mailbox. Answer each tile fetch with `answer_tile`, sending GeoJSON,
vector tile or encoded image bytes in the bulk payload. Use
`invalidate_source_tiles` to refresh tiles after the source changes.

`TileReleased` identifies the original request when the renderer stops using a
tile, even if the host already answered it. Cancel any outstanding work and
dispose of an unanswered handle. Keep serving the subscription until
`TileSourceReleased`, then its ID can be reused.

### Loading plugins

Create a registry builder, load trusted plugins and build a registry. Dispose
the builder even after a successful build. Runtimes retain their own reference
to the registry. On native hosts, `mln_rpc_load_plugin` accepts a library path,
an optional symbol and configuration bytes. The default symbol is
`mln_plugin_entry`. Use `mln_registry_load_entry` for a linked function pointer.

In the browser, load a compiled `WebAssembly.Module` with the generated client.

```js
using builder = client.createRegistryBuilder(true);
builder.loadModule(module, config);
return builder.buildRegistry();
```

The browser package instantiates each plugin in its own memory and forwards
module and configuration data to tile workers. Plugin sources run on the map
thread. In the browser only the in-module C adapter can lend WebGL2 commands. It
passes temporary object-table keys for the context and framebuffer. Direct Rust
and isolated WebAssembly plugins cannot borrow browser commands. WebGPU does not
support lending.

### Rendering

Use `gpu_device_capabilities` to choose targets, depth formats and export modes
for a device. Allocate a writable premultiplied RGBA8 texture with
`create_gpu_texture` and borrow its native backing with
`mln_gpu_texture_get_info`. Row zero is at the top. Before publishing the
texture, leave it in `VK_IMAGE_LAYOUT_GENERAL` on Vulkan or
`D3D12_RESOURCE_STATE_COMMON` on D3D12.

To attach a target, pass its native descriptors separately from the encoded
request. The library borrows the descriptors for submission. Keep the underlying
objects alive as specified in
[render_target.h](include/maplibre_native_c/render_target.h). A successful
submission transfers the wake registrations. A device handle of zero lets the
map create a default device.

```c
mln_render_input graphics = {.target = &target, .options = &options};
mln_status status = mln_rpc_attach_target(
  &client, map, device, &graphics, mailbox, correlation, NULL
);
```

In TypeScript, use `await map.attachTarget({ canvas, width, height }, options)`.
Raw hosts service caller-driven graphics as soon as they submit. If the attach
reply reports a failure, read the error with `render_snapshot` and detach or
abandon the failed target before trying again.

Use `render_capabilities` for an attached target's driver, acquisition,
readback, presentation and GPU synchronization support. `render_snapshot`
reports the current target state, generation and any failure in one read.
Request a frame with `demand_frame`. Each request carries a token and one of
three modes. `IfChanged` finishes immediately when nothing changed, `Force`
draws anyway, and `WaitForUpdate` waits for a change. Only forced requests are
exempt from supersession by a later request of the same mode.

For a target without a redraw wake, `set_frame_pacing` can request frames when
the display refreshes after a change. Use `Display` with an optional positive
frame rate limit on macOS, iOS, tvOS, Android and OpenHarmony. Use `Pacer` with
a handle from `mln_apple_frame_pacer_create` to follow an Apple view's display.
The map keeps its own reference. Use `Off` to stop.

On a frame wake, call `drain_frame_results` to take every queued result in
order. A rendered frame carries the view to use for coordinate conversions and
the transform for depth-tested drawing. Compare its `map_update_generation` to a
command reply's `render_update_generation` to see whether it includes that
change. Projection names in C borrow the reply like other strings.

For a texture ring, `acquire_frame` takes the newest available frame and drops
older ones. Its reply includes the owned handle, frame generation and texture
metadata. Wait for its borrowed `producer_sync` before reading the texture.
Duplicate a sync file before giving it to an API that takes ownership. Use a
frame view to keep the sync and texture valid across concurrent teardown.
Otherwise both expire when the frame is released or its target retires.

Return the frame with `mln_rpc_release_frame` and
`MLN_CONSUMER_COMPLETION_CPU_COMPLETE` when reads have finished, or
`MLN_CONSUMER_COMPLETION_QUEUE_ORDER` for reads submitted on the same queue. Use
`mln_acquired_frame_release` to transfer a native synchronization object such as
a sync file or GL fence. Both paths leave the handle with the caller on failure.
Close outstanding views before retrying a busy release. Discarding the handle
keeps the ring from reusing that texture.

To update dynamic style images or empty image sources, import one GPU frame with
`mln_gpu_image_import` and pass its handle and regions to
`update_dynamic_images` with a mailbox for the release notice. The renderer
applies all regions together. Dispose of an unused import or one whose
submission failed. After submission, wait for `GpuImageReleased` before
recycling the texture, even if the command fails or you cancel its reply.

For offscreen targets, `read_texture` returns the last rendered frame as
premultiplied RGBA8 pixels, top row first, in the bulk reply.

Use `release_target` to let go of a surface or texture ring while keeping the
renderer. Use `set_target` with just the target descriptor to replace a target
or supply a new one after release. The device stays the same. A ring must keep
its kind and texture count. Borrowed textures must also keep the same formats,
depth configuration, layouts and owner. Detach to change these or to switch to
or from an offscreen target.

Return all acquired frames before either operation. For borrowed textures that
the renderer gives up, wait for the sync in the successful reply before reusing
or destroying them. Queue order requires waiting for work submitted after the
reply. Keep the consumer syncs alive until then. The target lends the sync until
the next release or replacement completes, or the target or map retires. A
cancelled reply gives no permission to destroy the textures.

Release acquired frames before `detach_target`. Wait for its successful reply
before freeing graphics objects or attaching another target. If the graphics
context is going away before a detach can finish, `abandon_target` stops the
driver and reports how many objects must stay allocated until process exit. Use
`KeepGraphics` when even cleanup calls would be unsafe. Open frame views and
reentrant driver calls can make abandonment fail with `Busy`.

On a caller-driven target, run `service_driver_work` on the same graphics thread
for each driver wake, including during teardown. A wake can run inside another
call. Schedule work for later or use a separate client for a nested call so the
outer call keeps its scratch storage.

### Bulk data

Bulk bytes follow envelope order in `reply.payload`. Initialize a
`mln_wire_reader` over that buffer and call `mln_wire_take_payload` with each
envelope's `payload_size`. The resulting slices and decoded sequences borrow the
reply. The browser client copies bulk results into named `Uint8Array` fields
that live independently of the client.

## Generating a language binding

The [binding compiler](../../bindings/) supplies the model for each generator.
`mise run generate:c-abi` refreshes [api.json](../../bindings/api.json), the
[graphics constants](../../bindings/platform.json) and the C client. The wire
derive supplies the record fields and variant tags. JSON values use UTF-8 in the
C client.

`mise run wasm:build webgpu` or `mise run wasm:build gl` builds the raw Wasm
transport and platform support independently. A method describes its receiver,
execution mode, opcode, input and output types, any separate payloads, graphics
descriptors and owned handle. A receiver is borrowed unless `consumes` says when
ownership ends. `onDecode` consumes a valid request handle even if its answer
fails validation. `releaseOnAcceptance` consumes the handle when submission
succeeds, independent of reply cancellation. `onSuccess` consumes the handle
only after a successful synchronous call.

`docs` maps a type name or a dotted type and member name to its documentation.
`requires` identifies operations that depend on a runtime feature. The browser
manages its own cache and exposes neither ambient cache nor database operations.
`errors` names domain failures callers may want to handle individually. Any call
can also reject invalid input or state, report an unsupported feature or native
failure, and asynchronous work can be cancelled. Handle unknown failures using
their status and diagnostic.

`transport` lists the API epoch and signed status codes. Compare the epoch with
`mln_c_version()` and use the compatibility rules below. `eventMask` gives
decimal strings for the event bits so bindings can read all 64 bits exactly. Use
the platform headers for the transport and native objects.

Encode fields in declaration order. An enum tag is the zero-based position of
the variant, followed by its argument if present. An option starts with a
presence byte. Text, byte strings and sequences start with their length in bytes
or items. Use unsigned base-128 varints for integers and lengths, zigzag for
signed integers and little-endian IEEE 754 for floats. Text is UTF-8. Reject
incomplete messages and trailing bytes. See
[the wire primitives](include/maplibre_wire.h) for a C implementation.

## Changing the API

- Define application methods in [the protocol](../rpc/src/api/mod.rs) and
  implement their service traits in [the runtime](../runtime/src/host/).
- After editing the protocol or a header, run `mise run generate:c-abi`. The
  generator writes the binding schema, C client, shared platform descriptors,
  transport exports and callback trampolines.
- Use `host::invoke` or `host::catch_and_log` at handwritten entry points so a
  panic never unwinds into a caller.
- Test shared behavior in the runtime and C contracts with
  `mise run test:c-abi`.
- Follow the guidelines below when you design or review a change to the headers.

## API guidelines

If a rule doesn't fit a case, change the rule in the same PR instead of making
an exception. When a tool enforces a rule, delete it here.

### Compatibility

`MLN_C_VERSION` and `mln_c_version()` are the API's epoch. In epoch 0, nothing
stays compatible: make breaking changes when they improve the API, and don't add
compatibility shims. In epoch 1 and later, a release doesn't break the API, ABI,
or documented behavior of earlier releases with the same epoch. A breaking
change increments the epoch.

Wire records are positional. Changing the field list, reordering variants or
changing the meaning of an opcode breaks existing clients. Within a stable
epoch, add a new operation when the old message cannot express a change. Notice
variants are closed too. Only send a new variant after the client opts in
through a new operation, or increment the epoch. During epoch zero the Python
and browser clients also check the compiled service identifier when loading
their platform library.

### Naming

- Name a platform function `mln_<owner>_<verb>[_<noun>]`. The owner is the first
  parameter's type, as in `mln_gpu_device_get_native_context`. A function
  without a handle parameter starts with its subsystem.
- Use `get_` for a function that reads one value, `list_` for one that reads all
  of them, and `is_` for a predicate.
- Name a bitmask enum `mln_<x>_flag`, and the type that holds a set of its bits
  `mln_<x>_flags`.
- Prefer the MapLibre style spec's terms over engine terms.
- Camera terms from the style spec keep their spec names and units: `bearing`,
  `pitch`, `roll`, and `field_of_view` are in degrees, and `center_altitude` is
  in meters. Their comments state the unit.
- A `_size` is a count of bytes, and a `_count` is a count of items.
- When another plain number's type doesn't show its unit, end its name with the
  unit: `duration_ms`, `expires_unix_ms`.

### General API design

- Once decoded, an answer consumes its request handle even when the request was
  cancelled or the answer fails validation. A malformed message leaves ownership
  with the caller.
- Use mailbox replies for asynchronous results. Mark a method as a command only
  if callers can safely forgo the reply.
- Fix surprising behavior instead of documenting it. When a contract is hard to
  state, change the API instead of writing more prose.

### Handles

A handle is an opaque 64-bit ID for state that the library owns and keeps
between calls, such as a runtime, a map, a parsed style expression, or a
delivery queue. Callers can copy and compare handles and pass them between
threads, but can't see the state behind a handle, and must not create or decode
one. `MLN_HANDLE_NULL` is the null handle. The library never reuses a released
handle.

Every handle is freed by one function,
`mln_handle_dispose(handle, out_diagnostic)`, which takes a handle of any kind.
It frees the state right away, or accepts the handle in any state and finishes
teardown in the background, so it suits destructors and finalizers, which can't
handle errors. It waits only for work already in flight to finish. Disposing of
the null handle, or of a handle that was released or disposed of already, does
nothing.

Use `release_map` and `release_runtime` for orderly teardown. Wait for each map
to retire before releasing its runtime. Use `detach_target` to retire the map's
graphics objects while keeping the map alive. Acquired frames take a GPU
completion sync when released.

## Platform headers

These conventions apply to the C transport and native objects. The generated
client types follow the application schema.

### Annotations

The platform headers use `MLN_BINDING` annotations for ownership, nullability
and platform availability. Bindings that can supply a native function pointer
can also expose `mln_registry_load_entry`. The application schema defines
operation types and execution modes for all languages.

Standalone native and WebAssembly plugins include `maplibre_plugin_abi.h`. It
includes `maplibre_plugin_ops.h`, generated from the
[typed plugin procedures](../rpc/src/plugin/opcodes.rs). Application hosts
include `maplibre_native_c.h` separately.

### Types that may grow

In epoch 1 and later, a release can add to the API but can't break existing
declarations. Code built against older headers must keep working with a newer
library, so each type is declared in a way that lets later releases extend it.

```c
typedef enum mln_status : int32_t {
  MLN_STATUS_OK = 0,
  MLN_STATUS_INVALID_ARGUMENT = -1,
  MLN_STATUS_INVALID_STATE = -2,
  // A later release adds -3, -4, and so on.
} mln_status;

typedef struct mln_diagnostic {
  uint32_t size; // sizeof(mln_diagnostic) in the caller's headers
  char message[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
  // A later release adds members here.
} mln_diagnostic;
```

- Use fixed-width integers, `size_t`, `float`, `double`, and `bool`.
- An enum declares a fixed underlying type, usually `uint32_t`. A later release
  can add values, so code that reads an enum from the library must accept values
  its headers don't name.
- A struct passed by pointer begins with `uint32_t size`, and a later release
  adds members only at its end. The side that allocates the struct sets `size`
  to its `sizeof`, and the other side reads or writes only the members within
  that size.
- A struct that is only ever embedded by value in another struct has no `size`.
  Its container's `size` versions it.
- A struct that is also passed by pointer on its own keeps its `size` when
  another struct embeds it. The library ignores the embedded `size`.
- A small value type that is not intended to grow, such as a coordinate or an
  ID, does not need `size`.

### Option bags

An options struct holds a function's settings. Each optional setting has a bit
in the struct's `fields` member. The library reads a setting only when its bit
is set. For a struct that configures one call, the library uses the setting's
default otherwise, so a struct with only `size` set selects every default.

- The bits are a bitmask enum named `mln_<x>_field`, and `fields` has the type
  `mln_<x>_fields`.
- A member with no sensible default, such as a width or a Vulkan device, is
  required instead. It has no bit and carries `MLN_BINDING("required=true")`.

### Data in and out

Neither side frees memory that the other allocated. Data passed into a function
is borrowed for the call. Data that the library returns is either written into
storage that the caller provides, or lent by the library until a stated point,
such as when a callback returns.

- Pass borrowed text as UTF-8 in an `mln_buffer_view`, not as a NUL-terminated
  string. Plain value records that callers copy and keep (such as
  `mln_diagnostic`) hold bounded UTF-8 text in inline fixed-size NUL-terminated
  `char` arrays instead, since borrowed pointers would not outlive the call.
- A function that keeps an input copies it before it returns.
- For RPC results, pass a zero-initialized or previously used `mln_reply`. The
  library owns its buffers. Reuse the reply for another call or release both
  buffers with `mln_reply_free` when finished.
- Lent data stays valid until a point that the declaration states, such as when
  a callback returns or a handle is released.

### Callbacks

A native callback registration pairs a function pointer with `user_data` and an
optional function to release that context. The caller owns the context until
registration succeeds. The library keeps it alive through the final callback,
including any callback still running at disposal. A mailbox wake can run on any
publishing thread. Schedule a drain on the host thread if the language runtime
requires it.

### Platform-specific APIs

A function that only some platforms can use lists those platforms in its
annotation, and so does a tagged union's variant. A function that integrates
with one platform's own objects, such as Android's Java VM, goes in that
platform's header under `include/maplibre_native_c/platform/`. A feature that
each platform provides in its own way, such as pacing frames to the display, is
one function for every platform, which returns `MLN_STATUS_UNSUPPORTED` where
the platform lacks it.

```c
MLN_BINDING("platforms=android")
MLN_API mln_status mln_android_init(/* ... */);

typedef union mln_render_target_data {
  mln_metal_layer_target metal_layer MLN_BINDING(
    "variant=MLN_RENDER_TARGET_KIND_METAL_LAYER;"
    "platforms=ios,macos,tvos,visionos"
  );
  /* ... */
} mln_render_target_data;
```

A union that describes something of many kinds, such as a render target, has one
variant for each kind, in a struct that holds the kind and the union. Bindings
present the struct as a sum type. A later release adds kinds as new variants.

### Reference comments

The header comments are the platform API reference. Write them in plain English
for someone integrating the library. Say what a declaration does and what a
caller must know to use it correctly. Promise only that. Behavior that holds
today but that an integration doesn't need stays out of the comment, so we can
change it.

A comment has a one-sentence summary, then paragraphs about behavior, then these
sections in order. Leave out a section that would be empty:

- `Threads:` says where a callback runs, when its caller needs to know.
- `Returns:` lists the statuses a correct caller handles, each with its
  condition.
- `Lifetimes:` says how long each pointer stays valid and who ends it.

Give every function and type a summary. Comment a field or an enum constant only
when its name and type don't say what a caller needs.

Name parameters in backticks. Leave out what bindings take over, such as
`out_diagnostic`, output pointers, `size` fields, and a callback's `user_data`,
release function, and queue. The rules above cover them, and anything more that
a C caller needs about them goes under `Lifetimes:`.

The generator spells C names and parameters as each binding's symbols, turns
`Returns:` into the binding's errors, and leaves `Lifetimes:` in C.
