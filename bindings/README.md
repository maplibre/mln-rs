# Language bindings

Add an application operation to the [service](../ffi/rpc/src/api/mod.rs) and
implement its behavior in the [runtime](../ffi/runtime/). Derive `Wire` with
`#[wire(schema = crate::schema)]` on application records and variants. The same
fields and tags drive encoding, decoding and binding metadata. Declare API
semantics such as JSON, defaults, flags, request handles and ownership transfers
in the protocol.

The [binding compiler](compiler/) resolves the types reachable from operations
and notices and validates the service. Generators use `mln_bindgen::compile()`.
Run `mise run generate:c-abi` to refresh [api.json](api.json), the graphics
constants in [platform.json](platform.json) and the native headers.
`mise run bindings-check` calls the generated clients with independently encoded
requests and replies, then runs native integration tests on macOS and Linux. It
builds the CPython extension and writes the clients to `target/binding-tests`.

In TypeScript and Python a live map keeps its runtime and resource handlers
reachable. An acquired frame does the same for its map. Return frames before
releasing the map and release maps before their runtime. Explicit disposal ends
an owner's subscriptions.

- The [C client](../ffi/c/) borrows reply buffers. Graphics descriptors and wake
  registrations use the native platform headers.
- The [browser TypeScript client](typescript/) uses Wasm and copies results that
  outlive a call.
- [Python](python/) uses a [Rust extension](../ffi/python/). Open
  `with mln.Client() as client` on one asyncio event loop. Use `async with` for
  runtimes and maps, await `view.ready` before reading snapshots, and cancel a
  future to cancel its reply. Register a handler with
  `runtime.on("resourceRequest", handler)` or set `client.on_notice` for
  unhandled notices. Synchronous callbacks run in mailbox order. Async callbacks
  run as tasks and can outlive the release acknowledgement. Answer or close each
  incoming request. Pass
  `RenderInput(OffscreenTarget(width, height), RenderOptions(on_frame=wake))` to
  render offscreen. Wakes run on the event loop. Native extensions pass graphics
  descriptors as capsules named after their C types and retain the resources for
  the lifetimes specified in the platform headers.
- [Zig](zig/) encodes Zig records, slices, optional values and tagged unions
  directly with [its wire codec](zig/wire.zig). Translate only the
  [raw ABI](../ffi/c/include/maplibre_native_c.h) with `zig translate-c` into
  `c.zig` next to the generated `mln.zig`. Text uses UTF-8 slices. Opaque
  message fields use `Bytes` and bulk payloads accept arbitrary byte slices.
  Keep the result of `Client.init(wake)` at a stable address and call `deinit`
  on owners before the client. Match drained replies to tickets by correlation
  and call `ticket.result(message)`. Call `defer batch.deinit()` after draining
  to release unread requests on early exit. Decode each notice once with
  `message.notice()`. Returned owners, including those inside notices, require
  an answer or `deinit`. Iterate borrowed sequences with `next()`. For sequences
  containing owners, call `deinit()` before the buffer expires to dispose any
  unread owners. Synchronous results borrow storage until the next call. Mailbox
  views last until the next drain.

The [Rust binding](rust/) adapts SDK traits to standalone
[plugin procedures](../ffi/rpc/src/plugin/opcodes.rs). Each declaration
specifies the receiver, request, reply and bulk data. The host and guest
dispatchers validate the call before invoking its typed handler.
