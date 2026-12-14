# Commandes utiles

Vérifiées sur la machine de développement (Fedora, Linux x86_64, décembre 2026).

## Ce qui est installé

| Outil | Version constatée |
|---|---|
| `bun` | 1.4.5 |
| `node` | 26.x |
| `rustc` / `cargo` | 1.100.0 |
| `cargo-nextest` | 0.9.152 (`~/.cargo/bin`) |
| `ripgrep` (`rg`) | 16.0.0 (requis par l'outil `search`) |
| `tauri-cli` (`cargo-tauri`) | 2.13.1 |
| `webkit2gtk-4.1` | 2.54.3 |
| `libsoup-3.0` | 3.8.1 |
| `gh` | connecté (`STIFLEUR390`) |

## Frontend

```sh
bun install            # une seule fois (ou après changement de package.json)
bun run dev            # Vite seul, sans Tauri
bun run build          # vue-tsc + vite build
bun run tauri dev      # app desktop en dev
bun run tauri build    # bundle (linux: .deb / appimage selon config)
```

## Rust

```sh
cargo nextest run --workspace                 # tests hors réseau (41 tests)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo check --manifest-path src-tauri/Cargo.toml   # crate Tauri, hors workspace

# boucle agent hors ligne (provider scripté)
APLIX_MOCK_SCRIPT=/tmp/script.json \
  cargo run -p aplix-code-cli -- -p "test" --provider mock --mode yolo

# vrai provider OpenAI-compatible (ex. FreeLLMAPI)
APLIX_API_KEY=… APLIX_BASE_URL=https://ia-freellmapi.applix.fr/v1 APLIX_MODEL=auto \
  cargo run -p aplix-code-cli -- -p "…" --mode auto-edit
```

Vérifié le 2026-12-13 avec FreeLLMAPI (`auto`) : création de fichiers, refus en `plan`,
`--continue` avec rejeu des appels d'outils. Un endpoint local OpenAI-compatible marche
aussi (`APLIX_BASE_URL=http://localhost:10100/v1`, clé `dummy`) tant que l'URL finit par `/`
— `genai` l'exige.

## Phase 2 — mesure et fixtures

```sh
python3 scripts/measure_phase2.py          # déterministe, hors réseau
python3 scripts/measure_phase2.py --live   # + vrai provider (coûte des tokens)

APLIX_RECORD_FIXTURE=/tmp/rec.json aplix -p "…" --provider openai   # enregistre
APLIX_FIXTURE=/tmp/rec.json aplix -p "…" --provider fixture         # rejoue
```

## Phase 3 — daemon

```sh
aplix serve                        # socket $APLIX_DATA_DIR/daemon.sock + token 0600
aplix attach [--session <id>]      # pilote la session (crée si aucune)
aplix trust                        # approuve le dépôt courant par empreinte
aplix verify --all                 # ok / cassé / sans chaîne
cargo test -p aplix-daemon         # 3 clients, 2 sessions, 1 worktree
```

Le daemon reprend `APLIX_PROVIDER`, `APLIX_MODEL`, `APLIX_BASE_URL`, `APLIX_MOCK_SCRIPT`.

## Phase 4 — desktop

```sh
./scripts/build-sidecar.sh          # src-tauri/binaries/aplix-<triple>
bun run tauri dev                   # app + daemon sidecar
bun run tauri build                 # deb / AppImage
scripts/checksums.sh                # SHA-256 des installeurs
bun run dev                         # UI seule avec le pont factice (navigateur)
```

`APLIX_BIN=/chemin/aplix` force le binaire utilisé par le backend desktop.

Variables d'isolation (tests, CI) : `APLIX_DATA_DIR`, `APLIX_CACHE_DIR`,
`APLIX_CONFIG_DIR`. Sessions : `$APLIX_DATA_DIR/sessions/<hash-projet>/<id>.jsonl`.

## Git / GitHub

```sh
git status
git add -A && git commit -m "type(scope): message"
git push
gh repo view --web
gh repo edit --description "..." --add-topic rust --add-topic tauri
```

## Pièges connus

- `cargo tauri` est disponible, `tauri` non : utiliser `bun run tauri …` ou `cargo tauri …`.
- `phpstan` est cassé sur cette machine (erreur PHAR) — sans rapport avec ce projet, mais
  documenté globalement.
- Ne pas lancer deux `bun install` en parallèle sur le même projet.
