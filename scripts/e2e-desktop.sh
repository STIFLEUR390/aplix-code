#!/usr/bin/env bash
# Desktop smoke test driven through the Tauri MCP bridge (dev-only).
#
#   scripts/e2e-desktop.sh              # full scenario
#   scripts/e2e-desktop.sh --negative   # proves a broken selector fails cleanly
#   scripts/e2e-desktop.sh --no-window  # skip the multi-window check
#
# Requires: Xvfb, WebKitWebDriver, tauri-driver, `@hypothesi/tauri-mcp-cli`,
# and an app built with the bridge:
#   cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${PORT:-9223}"
APP="$ROOT/src-tauri/target/debug/aplix-code"
CLI="$ROOT/node_modules/.bin/tauri-mcp"
ARTIFACTS="${ARTIFACTS:-$ROOT/artifacts/e2e/$(date +%Y%m%d-%H%M%S)}"
NEGATIVE=0
CHECK_WINDOW=1
for arg in "$@"; do
  case "$arg" in
    --negative) NEGATIVE=1 ;;
    --no-window) CHECK_WINDOW=0 ;;
    *) echo "argument inconnu: $arg" >&2; exit 2 ;;
  esac
done

mkdir -p "$ARTIFACTS"
WORK="$(mktemp -d /tmp/aplix-e2e-XXXXXX)"
PROJECT="$WORK/project"
APP_PID=""
VITE_PID=""
STARTED_VITE=0

log() { printf '\033[1m[e2e]\033[0m %s\n' "$*"; }
fail() { printf '\033[1;31m[e2e FAIL]\033[0m %s\n' "$*" >&2; exit 1; }

cleanup() {
  if [ -n "$APP_PID" ]; then kill "$APP_PID" 2>/dev/null || true; fi
  if [ "$STARTED_VITE" = 1 ] && [ -n "$VITE_PID" ]; then kill "$VITE_PID" 2>/dev/null || true; fi
  "$CLI" driver-session stop --port "$PORT" >/dev/null 2>&1 || true
  pgrep -f "target/debug/aplix-code" | xargs -r kill 2>/dev/null || true
}
trap cleanup EXIT

mcp() { "$CLI" "$@"; }
mcp_text() { "$CLI" "$@" --json 2>/dev/null | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d.get("content",[{}])[0].get("text","") if d.get("content") else "")'; }

require() {
  command -v "$1" >/dev/null 2>&1 || fail "prérequis manquant: $1"
}
require Xvfb
require WebKitWebDriver
require tauri-driver
[ -x "$CLI" ] || fail "tauri-mcp absent (bun install)"
[ -x "$APP" ] || fail "app absente: cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools"
[ -x "$ROOT/target/release/aplix" ] || fail "binaire aplix release absent: ./scripts/build-sidecar.sh"

if ss -ltn 2>/dev/null | grep -q ":$PORT "; then
  fail "port $PORT déjà occupé (arrêter l'app précédente)"
fi

# Fixtures: mock provider, no network, review mode.
mkdir -p "$PROJECT"
printf '# projet e2e\n' > "$PROJECT/README.md"
cat > "$WORK/mock.json" <<'JSON'
{"steps":[
  {"text":"","tool_calls":[{"name":"write","args":{"path":"e2e.txt","content":"depuis le smoke test"}}]},
  {"text":"Le fichier est proposé à la revue."}
]}
JSON

if ! curl -sf -o /dev/null http://localhost:1420/; then
  log "démarrage de Vite (devUrl)"
  (cd "$ROOT" && bun run dev > "$WORK/vite.log" 2>&1) &
  VITE_PID=$!
  STARTED_VITE=1
  for _ in $(seq 1 40); do
    curl -sf -o /dev/null http://localhost:1420/ && break
    sleep 0.25
  done
fi

log "lancement de l'app + bridge MCP sur 127.0.0.1:$PORT"
(
  cd "$PROJECT"
  APLIX_DATA_DIR="$WORK/data" APLIX_CONFIG_DIR="$WORK/config" APLIX_CACHE_DIR="$WORK/cache" \
  APLIX_MOCK_SCRIPT="$WORK/mock.json" APLIX_PROVIDER=mock APLIX_MODEL=mock \
  APLIX_BIN="$ROOT/target/release/aplix" \
  nohup xvfb-run -a --server-args="-screen 0 1400x900x24" "$APP" > "$WORK/app.log" 2>&1 &
  echo $! > "$WORK/app.pid"
)
APP_PID="$(cat "$WORK/app.pid")"

for _ in $(seq 1 60); do
  ss -ltn 2>/dev/null | grep -q "127.0.0.1:$PORT" && break
  sleep 0.25
done
ss -ltn 2>/dev/null | grep -q "127.0.0.1:$PORT" || fail "le bridge n'écoute pas sur $PORT (voir $WORK/app.log)"
sleep 3
connected=0
for _ in $(seq 1 20); do
  mcp driver-session stop --port "$PORT" >/dev/null 2>&1 || true
  mcp driver-session start --port "$PORT" >/dev/null 2>&1 || true
  sleep 1.5
  if mcp_text driver-session status 2>/dev/null | grep -q '"connected":true'; then
    connected=1
    break
  fi
done
if [ "$connected" != 1 ]; then
  echo "--- status:"; mcp_text driver-session status 2>&1 | tail -5
  echo "--- processus:"; pgrep -af "aplix-code" | head -5
  echo "--- ports:"; ss -ltn 2>/dev/null | grep -E "9223|1420" || true
  echo "--- app.log:"; tail -20 "$WORK/app.log"
  fail "session MCP non connectée (voir $WORK/app.log)"
fi
log "bridge connecté"

if [ "$NEGATIVE" = 1 ]; then
  log "test négatif : sélecteur volontairement cassé"
  set +e
  output="$("$CLI" webview-wait-for --type selector --value "#selecteur-inexistant" --json 2>&1)"
  status=$?
  set -e
  if echo "$output" | grep -qiE "wait failed|script execution timeout|not found|error:"; then
    log "échec propre vérifié (message explicite, code $status)"
  elif [ "$status" -ne 0 ]; then
    log "échec propre vérifié (code $status)"
  else
    fail "un sélecteur cassé aurait dû échouer: $output"
  fi
  exit 0
fi

mcp webview-wait-for --type selector --value "textarea[aria-label='Message']" --call-timeout 20000 >/dev/null
log "UI prête"

mcp webview-keyboard --action type --selector "textarea[aria-label='Message']" --text "crée e2e.txt" >/dev/null
mcp webview-interact --action click --selector "Envoyer" --strategy text >/dev/null
log "prompt envoyé"

# ask mode: the tool call needs an approval before the diff is proposed.
mcp webview-wait-for --type text --value "Autoriser" --call-timeout 20000 >/dev/null
mcp webview-interact --action click --selector "Autoriser" --strategy text >/dev/null
mcp webview-wait-for --type text --value "1 fichier" --call-timeout 20000 >/dev/null

mcp webview-screenshot --file "$ARTIFACTS/01-review.png" >/dev/null
mcp webview-dom-snapshot --type accessibility --json > "$ARTIFACTS/01-dom.json"
[ ! -f "$PROJECT/e2e.txt" ] || fail "le fichier ne doit pas exister avant acceptation"
log "diff proposé, rien sur disque"

mcp webview-interact --action click --selector "Accepter" --strategy text >/dev/null
mcp webview-wait-for --type text --value "Aucun changement en attente." --call-timeout 20000 >/dev/null
expected="depuis le smoke test"
[ "$(cat "$PROJECT/e2e.txt")" = "$expected" ] || fail "contenu accepté inattendu: $(cat "$PROJECT/e2e.txt")"
log "acceptation : fichier écrit avec le bon contenu"

mcp read-logs --source console --json > "$ARTIFACTS/02-logs.json"
if grep -qiE '\[ (ERROR|FATAL) \]|Uncaught' "$ARTIFACTS/02-logs.json"; then
  fail "erreurs console détectées (voir $ARTIFACTS/02-logs.json)"
fi
log "console sans erreur"

# The daemon really saw the prompt (bridge-agnostic evidence).
grep -rq '"kind":"user"' "$WORK/data/sessions" || fail "session JSONL sans prompt utilisateur"

if [ "$CHECK_WINDOW" = 1 ]; then
  mcp ipc-execute-command --command open_project --args "{\"path\":\"$PROJECT\"}" >/dev/null
  sleep 1
  windows="$(mcp manage-window --action list --json)"
  count="$(echo "$windows" | python3 -c 'import sys,json;print(json.load(sys.stdin)["content"][0]["text"].count("\"label\""))')"
  [ "$count" -ge 2 ] || fail "multi-fenêtres non observé ($count fenêtre)"
  log "multi-fenêtres : $count fenêtres"
fi

mcp webview-screenshot --file "$ARTIFACTS/03-final.png" >/dev/null
mcp webview-dom-snapshot --type accessibility --json > "$ARTIFACTS/03-dom.json"
cp "$WORK/app.log" "$ARTIFACTS/app.log" 2>/dev/null || true
log "preuves dans $ARTIFACTS"
log "OK"
