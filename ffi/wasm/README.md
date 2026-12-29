# Browser transport

`mise run wasm:build --profile release webgpu` builds the raw package in
`target/wasm/webgpu`. Use `gl` for WebGL2. Load `index.js` to initialize the
module, tile workers, plugin bridge and font shaper. The
[TypeScript binding](../../bindings/typescript/) wraps this package.

Each instance owns its memory and object handles. Use `mln_web_alloc` and
`mln_web_free` for scratch storage. A request occupies one contiguous range with
the encoded message first and the bulk payload immediately following. Pass its
address and the two lengths to `mln_web_call` or `mln_web_submit`. The runtime
borrows the range until return. Refresh memory views after any call that can
grow memory.

`mlnWebCreateMailbox` takes a wake callback. Drain replies with
`mln_mailbox_drain`. The [host guide](../c/README.md) describes reply ownership,
correlations and graphics descriptors. Use `mlnWebObjectInsert` for JavaScript
objects referenced by descriptors and release those handles with
`mln_web_object_release`.

## Browser integration

The package configures tile workers and loads the font shaper on demand. Use
`mlnWebConfigureTileWorkers(count, spawn, dataCacheBytes)` before creating the
first runtime to override the worker factory or cache budget. Without a factory,
tiles load on the runtime thread. The default budget splits 32 MiB per map among
workers with a 4 MiB minimum per worker. The workers terminate when the last map
disconnects.

On foreground resume, worker and WebView hosts can call
`mlnWebEnsureTileWorkers(timeoutMs)` to restart workers that fail to answer
within the timeout (500 ms by default). On the main thread the package does this
automatically when the document becomes visible.

Workers need `OffscreenCanvas` for image decoding and local glyph rasterization.
In [Firefox](https://bugzilla.mozilla.org/show_bug.cgi?id=1759688), warm up
system fonts on a main-thread canvas before drawing text on a worker.
