#!/usr/bin/env bash
# From the repository root. Keep the unmodified link for pointer analysis.
set -euo pipefail
source tools/web-build.sh
lab=tools/wasm-lab
out=${1:-target/static-build}
mkdir -p "$out"
src=$(mktemp -d "$out/src-XXXXXXXX")
git archive HEAD | tar -xf - -C "$src"
git apply --directory="$src" "$lab/seams.patch"
export RUSTC_WRAPPER=""
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=--emit-relocs -C link-arg=--no-merge-data-segments"
web_build "$src" "$out/cargo" release c-webgpu --features mln-rs-c/font-face-shaper
wasm=wasm32-unknown-unknown/release/maplibre_native_c.wasm
node "$lab/drop-linking.mjs" "$out/cargo/$wasm" "$out/clean/$wasm"
web_bind "$out/clean" release maplibre_native_c "$out/named" -g
