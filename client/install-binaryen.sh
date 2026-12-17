#!/usr/bin/env bash
# Install the pinned binaryen release (wasm-opt) into the given directory: install-binaryen.sh DIR
# then put DIR/bin on PATH.
#
# Why pinned instead of apt: distribution binaryen is too old for the externref table that
# wasm-bindgen emits. Debian bookworm's v111 rewrites it as a funcref table and the client glue
# then throws in `table.set(0, undefined)` at start-up, so the widget silently never runs.
# client/build.sh refuses a wasm-opt older than this version.
set -euo pipefail

version=132
sha256=195ddc94f9bc89f45abdabb0b9eea86023d727ba90eac8b35b80f2544fc30572   # x86_64-linux tarball
dest="${1:?usage: install-binaryen.sh DIR}"

case "$(uname -m)" in
    x86_64) ;;
    *) echo "install-binaryen.sh: only x86_64 Linux is pinned (got $(uname -m))" >&2; exit 1 ;;
esac

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/WebAssembly/binaryen/releases/download/version_${version}/binaryen-version_${version}-x86_64-linux.tar.gz"
curl -fsSL --retry 3 -o "$tmp/binaryen.tar.gz" "$url"
echo "$sha256  $tmp/binaryen.tar.gz" | sha256sum -c - >/dev/null
mkdir -p "$dest"
tar -xzf "$tmp/binaryen.tar.gz" -C "$dest" --strip-components=1
"$dest/bin/wasm-opt" --version
