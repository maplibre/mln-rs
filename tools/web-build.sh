# shellcheck shell=bash
# Sourced by the browser builds' tasks (web:build, c-web:build and web:size),
# so that each module is built one way, and the module web:size measures is
# the one the release build ships.
#
# `web_build <checkout> <target dir> <profile> <build> [cargo flag]...` builds
# one of the browser builds for wasm32-unknown-unknown with cargo:
#
# - c-webgpu or c-gl: the C library's browser package for that backend, and
#   the font-face shaper (ffi/web-shaper);
# - demo: the browser demo (examples/web) with WebGPU;
# - demo-webgl: the browser demo with WebGL2 and the shared font-face shaper,
#   for browsers without WebGPU.
#
# WebGPU builds (`c-webgpu`, `demo`) enable wasm's 128-bit SIMD (`simd128`),
# which every browser with WebGPU supports, shrinking the module and offsetting
# `HOT_CRATES`'s size cost. WebGL2 fallback builds (`c-gl`, `demo-webgl`, and
# the demo's shared shaper) leave `simd128` off so older WebGL2 browsers such
# as Safari 15.0–16.3 can still instantiate them. A release build is made
# small, opt-level "s", except for the leaf crates whose hot loops decode,
# decompress and triangulate tiles (`HOT_CRATES`), which take opt-level 3;
# then wasm-opt when it's bound.
#
# `web_bind <target dir> <profile> <crate> <out dir> [flag]...` makes
# wasm-bindgen's output for a crate's module into the out directory. In a
# release build it then shrinks the module with wasm-opt -Oz, which inlines a
# function with one caller only when it is small. Its default, at any size,
# made the module bigger after brotli and slower to start. wasm-opt also sorts
# the functions by name, which puts the instances of a generic function and
# the functions of a type or module side by side, where a compressor finds
# what they share. The flags go to wasm-opt: `--strip-debug` to ship, or `-g`
# to keep the function names.

# Leaf crates whose inner loops decode and triangulate tile geometry; small
# enough for opt-level 3 while larger engine crates stay at opt-level "z".
HOT_CRATES=(earcut fast-mvt)

web_build() {
    local checkout="$1" target="$2" profile="$3" build="$4" packages config=() crate simd=false toolchain=()
    shift 4
    case "$build" in
        c-webgpu)
            packages=(-p mln-rs-c -p mln-rs-web-shaper --no-default-features --features mln-rs-c/webgpu)
            simd=true
            ;;
        c-gl)
            packages=(-p mln-rs-c -p mln-rs-web-shaper --no-default-features --features mln-rs-c/gl)
            ;;
        demo)
            packages=(-p mln-rs-web)
            simd=true
            ;;
        demo-webgl)
            packages=(-p mln-rs-web -p mln-rs-web-shaper --no-default-features --features webgl)
            ;;
        *)
            echo "error: unknown browser build $build" >&2
            return 1
            ;;
    esac
    # With --target, RUSTFLAGS reach only the wasm32 code, not build scripts
    # and proc macros.
    local -x RUSTFLAGS="${RUSTFLAGS:-}"
    if [[ "$simd" == true ]]; then
        RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=+simd128"
    fi
    if [[ "$profile" == release ]]; then
        # Fail before the build, not after it.
        command -v wasm-opt > /dev/null ||
            { echo "error: wasm-opt not found: put binaryen's wasm-opt on the PATH (examples/web/README.md)" >&2; return 1; }
        # For these builds only: the wasm32 target has its own directory, so
        # native release builds keep theirs.
        local -x CARGO_PROFILE_RELEASE_OPT_LEVEL=z
        for crate in "${HOT_CRATES[@]}"; do
            config+=(--config "profile.release.package.\"$crate\".opt-level=3")
        done
        # Build std from source with size optimizations and stripped Debug
        # formatting. The C library builds (c-webgpu, c-gl) also strip panic
        # strings/locations with immediate-abort panics; the browser demo keeps
        # panic messages so its panic banner and check/page.mjs can inspect them.
        local nightly="${MLN_NIGHTLY:-nightly-2026-11-04}"
        toolchain=("+$nightly")
        config+=(-Z "build-std=std,panic_abort" -Z "build-std-features=optimize_for_size")
        RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Z unstable-options -Z fmt-debug=none -Z merge-functions=trampolines -C link-arg=--merge-data-segments"
        case "$build" in
            c-webgpu | c-gl)
                RUSTFLAGS="$RUSTFLAGS -C panic=immediate-abort -Z location-detail=none"
                ;;
        esac
    fi
    cargo ${toolchain[@]+"${toolchain[@]}"} build --profile "$profile" --target wasm32-unknown-unknown "${packages[@]}" ${config[@]+"${config[@]}"} "$@" \
        --manifest-path "$checkout/Cargo.toml" --target-dir "$target"
}

web_bind() {
    local target="$1" profile="$2" crate="$3" out="$4"
    shift 4
    local dir
    dir=$([[ "$profile" == dev ]] && echo debug || echo "$profile")
    wasm-bindgen --target web --out-dir "$out" "$target/wasm32-unknown-unknown/$dir/$crate.wasm"
    if [[ "$profile" == release ]]; then
        if [[ -n "${MLN_WASM_KEEP_NAMES_DIR:-}" ]]; then
            local opt_flags=() stripped=false flag
            for flag in "$@"; do
                if [[ "$flag" == --strip-debug ]]; then
                    opt_flags+=(-g)
                    stripped=true
                else
                    opt_flags+=("$flag")
                fi
            done
            # Keep target_features on pass 1 so pass 2 reads only the module's
            # actual features (avoiding --all-features, which enables
            # experimental encodings such as compact-imports).
            wasm-opt -Oz --converge --one-caller-inline-max-function-size=10 \
                --reorder-functions-by-name --reorder-locals --reorder-globals --reorder-types \
                --zero-filled-memory --low-memory-unused \
                --strip-producers "${opt_flags[@]}" "$out/${crate}_bg.wasm" -o "$out/${crate}_bg.wasm"
            mkdir -p "$MLN_WASM_KEEP_NAMES_DIR"
            local named="${crate}_bg.wasm"
            case "$out" in
                */webgl) named="${crate}_webgl_bg.wasm" ;;
                */gl) named="${crate}_gl_bg.wasm" ;;
            esac
            wasm-opt --strip-target-features -g "$out/${crate}_bg.wasm" -o "$MLN_WASM_KEEP_NAMES_DIR/$named"
            if [[ "$stripped" == true ]]; then
                wasm-opt --strip-target-features --strip-debug "$out/${crate}_bg.wasm" -o "$out/${crate}_bg.wasm"
            else
                wasm-opt --strip-target-features -g "$out/${crate}_bg.wasm" -o "$out/${crate}_bg.wasm"
            fi
        else
            wasm-opt -Oz --converge --one-caller-inline-max-function-size=10 \
                --reorder-functions-by-name --reorder-locals --reorder-globals --reorder-types \
                --zero-filled-memory --low-memory-unused \
                --strip-producers --strip-target-features "$@" "$out/${crate}_bg.wasm" -o "$out/${crate}_bg.wasm"
        fi
    fi
}

# `web_bind_shaper <target> <profile> <out> <wasm-opt flags>...` binds the
# font-face shaper beside another module in <out>. wasm-bindgen writes the
# inline JavaScript of every crate a module links, numbered in that module's
# order, so the shaper's copies of mln_engine's snippets would replace the
# other module's under the same names. The shaper imports none of them: it
# binds in a directory of its own, and only its own files go to <out>.
web_bind_shaper() {
    local target="$1" profile="$2" out="$3" scratch
    shift 3
    scratch=$(mktemp -d "$target/web-shaper.XXXXXX")
    web_bind "$target" "$profile" mln_web_shaper "$scratch" "$@"
    if grep -q "from ['\"]\./snippets/" "$scratch/mln_web_shaper.js"; then
        echo "error: mln_web_shaper.js imports inline JavaScript, which web_bind_shaper doesn't copy" >&2
        rm -rf "$scratch"
        return 1
    fi
    mkdir -p "$out"
    cp "$scratch"/mln_web_shaper* "$out/"
    rm -rf "$scratch"
}
