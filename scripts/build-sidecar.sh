#!/usr/bin/env sh
# Builds the CLI and places it where Tauri expects the bundled sidecar:
# src-tauri/binaries/aplix-<target-triple>. Run before `bun run tauri build`.
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p aplix-code-cli
triple=$(rustc --print host-tuple)
mkdir -p src-tauri/binaries
cp target/release/aplix "src-tauri/binaries/aplix-$triple"
chmod +x "src-tauri/binaries/aplix-$triple"
echo "sidecar: src-tauri/binaries/aplix-$triple"
