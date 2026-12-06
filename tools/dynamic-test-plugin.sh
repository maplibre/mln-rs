#!/usr/bin/env bash
# Builds the plugin-c crate's dynamic_test_plugin example as a shared library,
# with Cargo's dev profile, and prints its absolute path. The bindings' test
# tasks pass the path to their suites in MLN_DYNAMIC_TEST_PLUGIN, whose plugin
# tests load it as a plugin library.
set -euo pipefail
cd "$(dirname "$0")/.."
path="$(cargo build -q --locked -p mln-rs-plugin-c --example dynamic_test_plugin --message-format=json |
    jq -r 'select(.reason == "compiler-artifact" and .target.name == "dynamic_test_plugin")
        | .filenames[] | select(test("\\.(dylib|so|dll)$"))')"
if [[ -z $path ]]; then
    echo "cargo built no shared library of dynamic_test_plugin" >&2
    exit 1
fi
echo "$path"
