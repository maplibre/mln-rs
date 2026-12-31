#!/usr/bin/env bash
# Experiment on a private copy of rust-src. Run from the workspace root.
set -euo pipefail
source tools/web-build.sh
mkdir -p target
dir=$(mktemp -d target/rehash-XXXXXXXX)
echo "Experiment directory: $dir"
export RUSTUP_HOME="$PWD/$dir/rustup"
if command -v cygpath >/dev/null; then
    RUSTUP_HOME=$(cygpath -w "$RUSTUP_HOME")
fi
rustup toolchain install "$MLN_NIGHTLY" --profile minimal --component rust-src --no-self-update
libs=("$dir"/rustup/toolchains/*/lib/rustlib/src/rust/library)
lib=${libs[0]}
# Use a path dependency so neither the user's Cargo cache nor vendored
# packages with checksums are edited.
cp -R "$lib/vendor/hashbrown-0.17.1" "$lib/rehash"
node --input-type=module - "$lib" <<'JS'
import {readFileSync,writeFileSync} from "node:fs";
function patch(file,re,change) {
    const path=process.argv[2]+"/"+file;
    const src=readFileSync(path,"utf8");
    const updated=src.replace(re,change);
    if (src===updated) throw Error("unexpected nightly sources in "+file);
    writeFileSync(path,updated);
}
patch("std/Cargo.toml",'hashbrown = { version = "0.17.1"','hashbrown = { path = "../rehash"');
patch("rehash/src/raw.rs",/#\[expect\(clippy::inline_always\)\]\s*#\[inline\(always\)\](\s*unsafe fn reserve_rehash_inner)/,"#[inline(never)]$1");
JS
web_build . "$dir/build" release c-webgpu
web_bind "$dir/build" release maplibre_native_c "$dir/pkg" -g
cp ffi/c/web-package/*.js "$dir/pkg/"
node tools/wasm-lab/measure.mjs size "$dir/pkg/maplibre_native_c_bg.wasm"
