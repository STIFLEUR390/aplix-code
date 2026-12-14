#!/usr/bin/env bash
# Quick UI feedback while developing: one screenshot, one DOM snapshot, the
# console logs, and a non-zero exit if the webview logged an error.
#
#   ./scripts/build-sidecar.sh
#   bun run dev &                     # or: bun run tauri:dev:mcp
#   scripts/ui-check.sh               # app + bridge must be running
#
# The full scenario (prompt, review, accept, multi-window) is
# scripts/e2e-desktop.sh. This one only observes.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${PORT:-9223}"
OUT="${OUT:-$ROOT/artifacts/ui/latest}"
CLI="$ROOT/node_modules/.bin/tauri-mcp"

[ -x "$CLI" ] || { echo "tauri-mcp absent: bun install" >&2; exit 2; }
mkdir -p "$OUT"

text() { "$CLI" "$@" --json 2>/dev/null | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d.get("content",[{}])[0].get("text","") if d.get("content") else "")'; }

if ! text driver-session status | grep -q '"connected":true'; then
  "$CLI" driver-session start --port "$PORT" >/dev/null 2>&1 || true
  sleep 1
  text driver-session status | grep -q '"connected":true' || {
    echo "app non connectée sur $PORT (lancer bun run tauri:dev:mcp)" >&2
    exit 1
  }
fi

"$CLI" webview-screenshot --file "$OUT/screenshot.png" >/dev/null
"$CLI" webview-dom-snapshot --type accessibility --json > "$OUT/dom.json"
"$CLI" read-logs --source console --json > "$OUT/logs.json"

echo "captures: $OUT/screenshot.png, dom.json, logs.json"
if grep -qiE '\[ (ERROR|FATAL) \]|Uncaught' "$OUT/logs.json"; then
  echo "erreurs console détectées (voir $OUT/logs.json)" >&2
  exit 1
fi
echo "console sans erreur"
