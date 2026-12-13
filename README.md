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

Scaffold. The engine, the daemon and the clients land in the phases described in
[`docs/09-roadmap.md`](docs/09-roadmap.md).

## Quick start

Requirements: Rust 1.89+, Bun 1.2+, and the Tauri 2 Linux dependencies
(`webkit2gtk-4.1`, `libsoup-3.0`, `librsvg2`, `patchelf` on Fedora/Arch/Debian).

```sh
bun install
bun run tauri dev
```

## Documentation

Everything lives in [`docs/`](docs/README.md): cahier des charges, PRD, technical spec,
architecture, dependencies and licences, rules, UI/UX, security, roadmap.

## Licence

MIT. See [`LICENSE`](LICENSE) and [`docs/05-dependances.md`](docs/05-dependances.md)
for the licence of every dependency.
