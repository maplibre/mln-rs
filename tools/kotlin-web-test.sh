# shellcheck shell=bash
# Sourced by kotlin:js-test and kotlin:wasm-test.
#
# `kotlin_web_test <task> <backend> [gradle argument]...` runs the Kotlin
# binding's browser test task, jsBrowserTest or wasmJsBrowserTest, once for
# each backend of the TypeScript binding's browser package that <backend>
# names (webgpu, webgl2, or all), in the Chromium that examples/web's
# playwright-core pins, and fails when a run fails.

kotlin_web_test() {
    local task="$1" backend="$2" chromium
    shift 2
    local backends
    case "$backend" in
        webgpu | webgl2) backends=("$backend") ;;
        all) backends=(webgpu webgl2) ;;
        *)
            echo "error: unknown backend $backend" >&2
            return 1
            ;;
    esac
    chromium=$(cd examples/web && node -p "require('playwright-core').chromium.executablePath()")
    if [[ ! -x "$chromium" ]]; then
        echo "error: no Chromium at $chromium: run pnpm -C examples/web exec playwright-core install --no-shell chromium" >&2
        return 1
    fi
    for each in "${backends[@]}"; do
        echo "# $task with $each"
        gradle --project-dir bindings/kotlin ":$task" -Pmaplibre.mln.web.backend="$each" \
            -Pmaplibre.mln.chromium="$chromium" "$@"
    done
}
