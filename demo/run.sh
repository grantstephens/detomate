#!/usr/bin/env bash
# Build everything and run the demo: service on :8787, proxy on http://127.0.0.1:8080.
# Records land in demo/record-data (development only, never commit).
set -euo pipefail
cd "$(dirname "$0")/.."
bash client/build.sh
cargo build -p detomate-service
mkdir -p demo/record-data
./target/debug/detomate-service --config demo/detomate.toml &
SVC=$!
trap 'kill $SVC 2>/dev/null' EXIT
sleep 1
node demo/proxy.mjs   # HOST=0.0.0.0 node demo/proxy.mjs to open it to the LAN
