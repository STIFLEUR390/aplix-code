#!/usr/bin/env bash
# Release guardrails: the MCP bridge must never reach a distributed artifact.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "guard FAIL: $*" >&2; exit 1; }
ok() { echo "guard ok: $*"; }

# 1. The feature is refused at compile time in release mode.
if cargo check --quiet --manifest-path src-tauri/Cargo.toml --release --features dev-tools >/tmp/aplix-guard.log 2>&1; then
  fail "dev-tools compiled in release (compile_error did not fire)"
fi
grep -q "must never be enabled in a release build" /tmp/aplix-guard.log \
  || fail "release build failed for another reason: $(tail -3 /tmp/aplix-guard.log)"
ok "dev-tools refuse les builds release"

# 2. The plugin is only registered behind cfg(feature = "dev-tools", debug_assertions).
grep -q 'cfg(all(feature = "dev-tools", debug_assertions))' src-tauri/src/lib.rs \
  || fail "registration is not behind dev-tools + debug_assertions"
ok "enregistrement conditionné"

# 3. The control socket is localhost-only.
grep -q 'bind_address("127.0.0.1")' src-tauri/src/lib.rs \
  || fail "bridge not bound to 127.0.0.1"
ok "bridge limité à localhost"

# 4. If a release binary exists, it must not contain the bridge.
BINARY="src-tauri/target/release/aplix-code"
if [ -f "$BINARY" ]; then
  if strings "$BINARY" | grep -qi "mcp-bridge\|MCP Bridge plugin"; then
    fail "le binaire release contient le bridge"
  fi
  ok "binaire release sans bridge"
fi

echo "tous les garde-fous passent"
