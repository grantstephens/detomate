#!/usr/bin/env bash
# Build the browser client into client/dist: loader.js widget.js worker.js glpool.js api.js frame.js client.js
# client_bg.wasm.
# Fails when the size budgets are exceeded. Needs wasm-pack, brotli and zstd; uses wasm-opt when
# available.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="$root/client/dist"
js_budget=51200    # loader.js + worker.js + widget.js + glpool.js, unminified
wasm_budget=81920  # client_bg.wasm
compat_budget=12288 # api.js + frame.js (Turnstile-compatible API), unminified

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Small release build, independent of the workspace profile.
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z
export CARGO_PROFILE_RELEASE_LTO=true
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_PANIC=abort

wasm-pack build "$root/crates/detomate-client" --target web --release --no-opt --no-pack \
    --no-typescript --out-dir "$work/pkg" --out-name client

if command -v wasm-opt >/dev/null 2>&1; then
    # Old binaryen mangles the externref table and the client then fails at start-up.
    # Keep in step with client/install-binaryen.sh.
    min_wasm_opt=132
    have_wasm_opt="$(wasm-opt --version | sed -n 's/.*(version_\([0-9]*\)).*/\1/p')"
    if [ "${have_wasm_opt:-0}" -lt "$min_wasm_opt" ]; then
        echo "error: wasm-opt version_${have_wasm_opt:-unknown} is older than version_${min_wasm_opt}; run client/install-binaryen.sh DIR and put DIR/bin on PATH" >&2
        exit 1
    fi
    wasm-opt -Oz -o "$work/client_bg.opt.wasm" "$work/pkg/client_bg.wasm"
    mv "$work/client_bg.opt.wasm" "$work/pkg/client_bg.wasm"
else
    echo "wasm-opt not found: shipping the unoptimised wasm" >&2
fi

rm -rf "$dist"
mkdir -p "$dist"
cp "$root"/client/src/{loader,widget,worker,glpool,api,frame}.js "$dist/"
cp "$work/pkg/client.js" "$work/pkg/client_bg.wasm" "$dist/"
# The service sends the smallest of these that the browser accepts.
for f in "$dist"/*.js "$dist"/*.wasm; do
    brotli -q 11 -k "$f"
    zstd -q -19 -k "$f"
    gzip -9 -n -k "$f"
done

size() { wc -c <"$1" | tr -d ' '; }
js_total=0
for f in loader.js widget.js worker.js glpool.js api.js frame.js client.js client_bg.wasm; do
    printf '%-16s %7d bytes\n' "$f" "$(size "$dist/$f")"
done
for f in loader.js widget.js worker.js glpool.js; do
    js_total=$((js_total + $(size "$dist/$f")))
done
compat_total=$(($(size "$dist/api.js") + $(size "$dist/frame.js")))
wasm_size="$(size "$dist/client_bg.wasm")"
printf '%-16s %7d / %d bytes\n' "js total" "$js_total" "$js_budget"
printf '%-16s %7d / %d bytes\n' "api+frame" "$compat_total" "$compat_budget"
printf '%-16s %7d / %d bytes\n' "wasm" "$wasm_size" "$wasm_budget"

status=0
if [ "$js_total" -gt "$js_budget" ]; then echo "error: loader+worker+widget+glpool over budget" >&2; status=1; fi
if [ "$compat_total" -gt "$compat_budget" ]; then echo "error: api+frame over budget" >&2; status=1; fi
if [ "$wasm_size" -gt "$wasm_budget" ]; then echo "error: client_bg.wasm over budget" >&2; status=1; fi
exit "$status"
