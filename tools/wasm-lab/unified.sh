#!/usr/bin/env bash
# Build a named module with the in-process shaper, without editing the checkout.
set -euo pipefail
source tools/web-build.sh
mkdir -p target
src=$(mktemp -d target/unified-XXXXXXXX)
git archive HEAD | tar -xf - -C "$src"
node --input-type=module - "$src" <<'JS'
import {readFileSync,writeFileSync} from "node:fs";
const file=process.argv[2]+"/crates/core/engine/src/context/mod.rs";
const source=readFileSync(file,"utf8");
const unified=source.replace(/#\[cfg\(not\(target_family = "wasm"\)\)\]\s*(fn default_font_face_engine[^}]+})\s*#\[cfg\(target_family = "wasm"\)\]\s*fn default_font_face_engine[^}]+}/,"$1");
if(unified===source) throw Error("unexpected font engine selection");
writeFileSync(file,unified);
JS
web_build "$src" target release c-webgpu --features mln-rs-c/font-face-shaper
web_bind target release maplibre_native_c "${1:-target/unified}" -g
