# Wasm prototype lab

Research tools for the WebGPU C browser package. Use a disposable build
directory. The splitters depend on the release's symbols, worker protocol and
generated bindings. Missing code can trap on untested inputs. Keep these
packages out of production.

Run from the repository root in Bash using the pinned project tools, Node 26 and
Binaryen 134. Build the named reference first for the browser comparisons. The
standalone static splitter also works without the reference or map data.

## Named reference

Install the web dependencies, style-spec fixtures and generated shader packs for
the test plugin. Append `--chromium <path>` to browser commands if needed.

```bash
source tools/web-build.sh
base=target/wasm-reference
web_build . target release c-webgpu
web_bind target release maplibre_native_c "$base" -g
web_build . target release c-shaper-webgpu
web_bind target release mln_web_shaper "$base" -g
cp ffi/c/web-package/*.js "$base/"
```

## Static splitter

Use fresh relative output directories under target. The first block produces
`static-pkg/index.js` and its sibling modules without any map data. Serve Wasm
as `application/wasm`. Use the package entry so it installs the loader. The
graph report and Binaryen manifest are under `static/`.

```bash
lab=tools/wasm-lab
build=target/static-build
bash "$lab/static.sh" "$build"
export RELOC="$build/cargo/wasm32-unknown-unknown/release/maplibre_native_c.wasm"
node "$lab/static-package.mjs" "$build/named" target/standalone
node "$lab/static-test.mjs" "$build/named" target/standalone/static-pkg
```

The tests include all six link orders, checking that late modules fill disjoint
slots and restore the unified memory image. Omit `RELOC` to keep every indirect
target and all data eager. Always pair the original link with its own optimized
named output.

For the browser checks, use the named reference above and the Liberty fixtures.

```bash
mise run bench:fixtures
run=target/static-streets
WITH_MLT=1 node "$lab/streets.mjs" reference target/wasm-reference "$run"
HOLD=1 node "$lab/streets.mjs" static "$build/named" "$run"
export SPLIT=static
node "$lab/streets-check.mjs" "$run"
for chunk in faces mlt geojson; do
  ISOLATE="$chunk" node "$lab/streets-check.mjs" "$run"
done
VERIFY=1 node "$lab/streets-check.mjs" "$run"
VERIFY=1 REVERSE=1 node "$lab/streets-check.mjs" "$run"
SLOW_WASM=1 node "$lab/streets-check.mjs" "$run"
SLOW_WASM=1 ISOLATE=faces node "$lab/streets-check.mjs" "$run"
```

## Profile-guided Liberty splitter

Use a fresh shell for each experiment. This one trains on a pair of styles. A
profile cannot guarantee coverage on another input.

```bash
mise run bench:fixtures
lab=tools/wasm-lab
run=target/liberty
bash "$lab/unified.sh" target/unified
node "$lab/streets.mjs" reference target/wasm-reference "$run"
node "$lab/streets.mjs" train target/unified "$run"
node "$lab/streets.mjs" dynamic target/unified "$run"
node "$lab/streets.mjs" tables target/unified "$run"
node "$lab/streets-check.mjs" "$run"
export SPLIT=tables
node "$lab/streets-check.mjs" "$run"
SLOW_WASM=1 node "$lab/streets-check.mjs" "$run"
SLOW_WASM=1 FACES_FIRST=1 node "$lab/streets-check.mjs" "$run"
VERIFY=1 node "$lab/streets-check.mjs" "$run"
VERIFY=1 REVERSE=1 node "$lab/streets-check.mjs" "$run"
```

Use a fresh run directory for a different build. The outputs include
`tables-pkg/index.js`, the split Wasm modules, `tables/manifest.txt`, per-run
`result.json`, pixel buffers and size reports. Profiles can vary between runs.
The scripts patch copies of the current browser ABI fixture.

For a different pair of styles, set `STYLE` and `NEXT_STYLE` to their JSON paths
for both training and splitting. Set `ROUTE` to a JSON array of
`[longitude, latitude, zoom, bearing, pitch]` for each run. Provide resources
resolvable by the browser or the fixture server. The generated package uses the
two documents as its exact manifest keys. The default font substitution, marker
location and assertions in `streets-check.mjs` are specific to the San Francisco
fixture.

## Size attribution, packing and separate shaper

Continue from the named reference setup in a fresh shell. The browser fixture
checks the C ABI with its default scene or a vector tile and a WOFF2 label. The
rehash experiment builds a private copy of the nightly standard library.

```bash
web_build . target release c-gl
web_bind target release maplibre_native_c target/wasm-gl -g

lab=tools/wasm-lab
map="$base/maplibre_native_c_bg.wasm"
font="$base/mln_web_shaper_bg.wasm"
cargo run --profile dev-opt -p mln-rs-binary-size -- "$map" --emit-json target/map.json
cargo run --profile dev-opt -p mln-rs-binary-size -- "$font" --emit-json target/font.json
node "$lab/measure.mjs" size "$map" "$font" target/wasm-gl/*.wasm
node "$lab/measure.mjs" js "$base"
node "$lab/measure.mjs" probe "$map" target/map.json
node "$lab/pack.mjs" "$map" "$font"
bash "$lab/rehash.sh"

cargo build -p mln-rs-plugin-c --example dynamic_test_plugin --target wasm32-unknown-unknown --profile dev-opt
plugin=target/wasm32-unknown-unknown/dev-opt/examples/dynamic_test_plugin.wasm
node "$lab/split.mjs" "$base" "$plugin"
SCENE=vector node "$lab/split.mjs" "$base" "$plugin"
```

Use the vector run's printed scratch directory for `run` below. Compare profiles
only to the exact named modules used for training. The scripts use Binaryen
134's profile format. Timing and coverage can vary across runs. The slow test is
for the vector run only.

```bash
run=target/wasm-lab-XXXXXX
node "$lab/measure.mjs" size "$run"/pkg/*.wasm
node "$lab/measure.mjs" reached "$map" "$run/map.prof" target/map.json
node "$lab/measure.mjs" reached "$font" "$run/font.prof" target/font.json
node "$lab/frames.mjs" "$base" "$run" "$plugin"
SLOW_WASM=1 node "$lab/frames.mjs" "$base" "$run" "$plugin"
```

Generated files, instrumented packages and the private toolchain for the rehash
experiment are under `target/`. The browser scripts patch scratch copies of the
project's ABI test. They depend on its current source and the wasm-bindgen
output. Use them only for research.
