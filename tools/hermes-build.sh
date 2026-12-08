#!/usr/bin/env bash
# Builds Hermes, the JavaScript engine of React Native, from its pinned
# release's sources, once per user and release, into a cache that CI keeps:
# the engine's shared library, JSI's and the bytecode compiler, hermesc,
# which the TypeScript binding's desktop Hermes host (bindings/typescript/
# test/hermes) builds against. Prints the build's directory, whose `src`
# holds the sources.
#
#     tools/hermes-build.sh
#
# HERMES_CACHE moves the cache from ~/.cache/mln-rs/hermes.
set -euo pipefail

# React Native 0.88's Hermes (its hermes-compiler package), which the React
# Native package's bytecode targets.
version=260318099.0.5
checksum=3b40de638bb564005618d2fdadb8c0772358fc132fbf506060275fb3cb8891e3

cache="${HERMES_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/mln-rs/hermes}"
root="$cache/$version"
if [[ -f $root/done ]]; then
    echo "$root"
    exit 0
fi
rm -rf "$root"
mkdir -p "$root"
archive="$root/hermes.tar.gz"
curl -fsSL --retry 3 -o "$archive" \
    "https://github.com/facebook/hermes/archive/refs/tags/hermes-v$version.tar.gz"
if command -v sha256sum >/dev/null; then
    echo "$checksum  $archive" | sha256sum -c - >&2
else
    echo "$checksum  $archive" | shasum -a 256 -c - >&2
fi
mkdir -p "$root/src"
tar -xzf "$archive" -C "$root/src" --strip-components 1
rm "$archive"
# A shared JSI, which the engine and the host link, so that both share its
# types; no ICU (Unicode lite) and no Intl, which the binding doesn't use.
cmake -S "$root/src" -B "$root/build" -G "Unix Makefiles" \
    -DCMAKE_BUILD_TYPE=Release \
    -DHERMES_BUILD_SHARED_JSI=ON \
    -DHERMES_ENABLE_INTL=OFF \
    -DHERMES_UNICODE_LITE=ON \
    -DHERMES_ENABLE_TEST_SUITE=OFF \
    -DHERMES_ENABLE_TOOLS=ON \
    -DHERMES_ENABLE_DEBUGGER=OFF >&2
cmake --build "$root/build" --target hermesvm hermesc \
    --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}" >&2
touch "$root/done"
echo "$root"
