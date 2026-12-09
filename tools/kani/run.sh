#!/usr/bin/env bash
# `mise run kani`: with no arguments, checks the proofs of every package that
# has any, each a `#[cfg(kani)]` module. With arguments, runs `cargo kani` with
# them, as in `mise run kani -p mln-rs-style --harness scaled_to`.
set -euo pipefail
cd "$(dirname "$0")/../.."

# The proofs' build, apart from the tests' in target/debug. Kani names a file
# after each harness's mangled path, which can pass the 143 bytes that an
# eCryptfs home directory allows a file name: there, the build goes under
# /var/tmp, in a directory of this checkout's own.
target_dir="${CARGO_TARGET_DIR:-target}/kani"
mkdir -p "$target_dir"
probe="$target_dir/$(printf 'x%.0s' {1..250})"
if touch "$probe" 2>/dev/null; then
    rm -f "$probe"
else
    target_dir="/var/tmp/mln-rs-kani-$(id -un)/$(printf '%s' "$PWD" | cksum | cut -d' ' -f1)"
    mkdir -p "$target_dir"
fi

if [ $# -gt 0 ]; then
    # A subcommand takes its own options, after its name.
    case "$1" in
        autoharness | playback)
            subcommand="$1"
            shift
            exec cargo kani "$subcommand" --target-dir "$target_dir" "$@"
            ;;
    esac
    exec cargo kani --target-dir "$target_dir" "$@"
fi

# The packages whose sources declare a proof module.
manifests="$(
    grep -rl --include='*.rs' '^#\[cfg(kani)\]' crates ffi src \
        | while read -r file; do
            dir="$(dirname "$file")"
            until [ -f "$dir/Cargo.toml" ]; do dir="$(dirname "$dir")"; done
            echo "$PWD/$dir/Cargo.toml"
        done | sort -u
)"
packages="$(
    cargo metadata --no-deps --format-version 1 \
        | jq -r --arg manifests "$manifests" \
            '($manifests | split("\n")) as $m | .packages[] | select(.manifest_path as $p | $m | index($p)) | .name'
)"

failed=()
for package in $packages; do
    echo "== $package"
    cargo kani --target-dir "$target_dir" -p "$package" --output-format terse || failed+=("$package")
done
if [ ${#failed[@]} -gt 0 ]; then
    echo "error: proofs failed in: ${failed[*]}" >&2
    exit 1
fi
