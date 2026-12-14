# Aplix Code

A native AI coding agent: one Rust engine, a terminal client and a desktop app.
MIT licensed, multi-provider, and built so the agent loop stays yours.

- **Native.** One Rust engine, a Tauri desktop app and a TUI on top of it. No Node
  runtime at execution time, no embedded browser for the agent.
- **Multi-provider, native protocols.** OpenAI Chat Completions, OpenAI Responses,
  Anthropic Messages, Gemini, plus any OpenAI-compatible endpoint (Ollama, LM Studio,
  vLLM, OpenRouter…). Providers are declared in JSON, not compiled in.
- **Harnesses, not vendor lock-in.** A harness is the prompt, the tool names and the
  tool-call format a model sees, so the same engine drives a frontier model and a local
  one that cannot do function calling.
- **You see what changed.** Diff review is the primary surface, not a chat bubble.
- **Token-aware by design.** Stable prompt prefix and provider-side caching, compacted
  tool output with a path back to the full text, compaction at the tail only.

## Status

Phase 1: the Rust engine, the tool set, permissions, JSONL sessions, an
OpenAI-compatible provider, a headless `-p` mode and a linear TUI. The daemon and the
desktop app land in phases 3 and 4 (see [`docs/09-roadmap.md`](docs/09-roadmap.md)).

## Quick start

Requirements: Rust 1.89+, Bun 1.2+, ripgrep (`rg`), and the Tauri 2 Linux dependencies
(`webkit2gtk-4.1`, `libsoup-3.0`, `librsvg2`, `patchelf` on Fedora/Arch/Debian) for the
desktop app only.

Desktop (three panes, diff review, PTY terminal):

```sh
./scripts/build-sidecar.sh     # bundles the CLI where Tauri expects it
bun run tauri dev              # or: bun run tauri build (deb/AppImage) + scripts/checksums.sh
```

The agent's writes are proposed, not applied: the right pane shows the diff and you accept
or reject per file before anything touches the disk.

Desktop E2E (dev only, real webview under Xvfb):

```sh
cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools
scripts/e2e-desktop.sh        # prompt → approval → diff → accept → multi-window
scripts/ui-check.sh           # screenshot + DOM + console logs of a running app
```

See [`docs/11-mcp-desktop.md`](docs/11-mcp-desktop.md).

```sh
cargo nextest run --workspace          # tests, sans réseau
cargo run -p aplix-code-cli -- -p "ajoute un README" --mode ask
```

The real provider is OpenAI-compatible (OpenAI, OpenRouter, Groq, Ollama, LM Studio):

```sh
export APLIX_API_KEY=…
export APLIX_BASE_URL=https://api.openai.com/v1   # optional
export APLIX_MODEL=gpt-4o-mini                    # optional
cargo run -p aplix-code-cli -- -p "corrige le test qui échoue" --mode auto-edit
```

Modes: `ask` (default), `auto-edit`, `plan`, `yolo`. `--json` emits one JSON event per
line; `--continue`, `--resume <id>` and `--fork <id>` manage sessions. With no prompt the
linear TUI starts (`Esc` cancels a turn).

Providers: `openai` (Chat Completions, any OpenAI-compatible endpoint), `openai-resp`,
`anthropic`, `gemini`, `ollama`, plus `mock` and `fixture` for offline runs. Harnesses:
`--harness native|minimal|xml|fenced` (text-based tool calls for models without function
calling). `--compact-at 85%|100k` controls history compaction. Tool outputs above 4 000
tokens are reduced per tool (build, test, errors, grep, diff, tree) and the full text stays
readable through the `recall` tool. `APLIX_RECORD_FIXTURE=…` records a stream once;
`APLIX_FIXTURE=…` replays it with no network.

Everything runs through the daemon: `aplix` and `aplix -p` connect to a running one, or
start an in-process daemon if the socket is absent. The daemon owns sessions, so a second
client can attach while a run is live:

```sh
aplix serve                 # socket Unix 0600 + token, foreground
aplix attach                # drives a session (creates one if none); other clients observe
aplix trust                 # trusts the current repository (project rules, hooks) by fingerprint
aplix verify --all          # checks the hash chain of every session
```

`config.set` (RPC) persists provider, model, base URL and mode in
`~/.config/aplix-code/config.json`; `session.list {cwd}` also lists on-disk sessions.
Expensive methods are rate limited per minute.

## Documentation

Everything lives in [`docs/`](docs/README.md): cahier des charges, PRD, technical spec,
architecture, dependencies and licences, rules, UI/UX, security, roadmap.

## Licence

MIT. See [`LICENSE`](LICENSE) and [`docs/05-dependances.md`](docs/05-dependances.md)
for the licence of every dependency.
