# AGENTS.md — Aplix Code

Agent de code natif (MIT) : un moteur Rust, un daemon, deux clients (TUI + app Tauri/Vue).
État : **phases 1–4 livrées** — workspace `crates/{proto,store,tools,engine,daemon,cli}` :
boucle agent, outils, permissions, sessions JSONL, multi-provider via `genai`, daemon
JSON-RPC avec leases, trust par empreinte, hash chaîné, et application desktop Tauri
(sidecar, revue de diff, terminal).

Lire d'abord `.ai-memory/index.md` (règles + pièges vécus), puis `docs/06-regles.md`
(ingénierie), `docs/03-spec.md` (comportement), `docs/09-roadmap.md` (phase courante).
Docs en français, identifiants et code en anglais. **Répondre toujours en français.**

## Tâches et suivi (Kaneo MCP)

Les tâches du projet et leur avancement vivent dans Kaneo, pas dans un fichier local :
workspace `GAiYlKA3Nr2yEh3Ea40IY0f0tvK4rjQ0`, project id `mpygea098jgrr3za2tgn5zju`.
Créer/mettre à jour les tâches via le MCP `kaneo` (statut à jour avant de conclure).

Après chaque tâche terminée :
1. commit (`type(scope): impératif court`) ;
2. push sur la branche principale ;
3. si des GitHub Actions existent, vérifier que le run passe (`gh run list` / `gh run watch`).

## Commandes

- `bun install` — une fois, ou après changement de `package.json`. Ne jamais lancer deux
  installs en parallèle (lockfile corrompu).
- `bun run dev` — Vite seul, port **1420 strict** (Tauri l'exige).
- `bun run tauri dev` — app desktop. `tauri` n'est pas sur le PATH : toujours
  `bun run tauri …` (ou `cargo tauri …`).
- `bun run build` — `vue-tsc --noEmit && vite build`. C'est le seul type-check front.
  Aucun lint/test JS configuré : ne pas invoquer `bun run lint` / `bun run test`.
- Rust : workspace à la racine (`members = crates/*`), `src-tauri` **exclu**. Tout se lance à
  la racine : `cargo nextest run --workspace`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo fmt --all`. Pour le crate Tauri :
  `cargo check --manifest-path src-tauri/Cargo.toml`.
- `cargo run -p aplix-code-cli -- -p "…" --provider mock` avec `APLIX_MOCK_SCRIPT=/chemin.json`
  teste la boucle hors ligne ; `--provider fixture` + `APLIX_FIXTURE=/chemin.json` rejoue un
  stream enregistré. Vrai provider : `APLIX_API_KEY`, `APLIX_BASE_URL`, `APLIX_MODEL`
  (`--provider openai|openai-resp|anthropic|gemini|ollama`).
- Flags phase 2 : `--harness native|minimal|xml|fenced`, `--compact-at 85%|100k`.
  Enregistrement d'une fixture : `APLIX_RECORD_FIXTURE=/chemin.json`.
- Mesure des tokens : `scripts/measure_phase2.py` (déterministe) et `--live`.
  `APLIX_NO_REDUCE=1` / `APLIX_NO_CACHE=1` reproduisent la configuration de la phase 1.
- Daemon : `aplix serve` (socket `$APLIX_DATA_DIR/daemon.sock`, token 0600), puis
  `aplix attach [--session <id>]`. `aplix` et `aplix -p` passent aussi par le daemon
  (démarrage in-process si la socket n'existe pas) : le `-p` ne crée plus d'engine local.
  `aplix trust` approuve le dépôt courant ; `aplix verify --all` contrôle les chaînes de
  hash. Le daemon lit `APLIX_PROVIDER`, `APLIX_MODEL`, `APLIX_BASE_URL`, `APLIX_MOCK_SCRIPT`.
- Tests isolés du vrai `$HOME` : `APLIX_DATA_DIR`, `APLIX_CACHE_DIR`, `APLIX_CONFIG_DIR`.
- Desktop E2E (dev only) : `cargo build --manifest-path src-tauri/Cargo.toml --features
  dev-tools`, puis `scripts/e2e-desktop.sh` (Xvfb + WebKitWebDriver + tauri-driver).
  `scripts/ui-check.sh` = screenshot + DOM + logs. Le bridge MCP est interdit en release
  (`scripts/check-release-guards.sh`, CI) et `opencode.json` le déclare désactivé.
- `docs/11-mcp-desktop.md` documente les prérequis, la boucle de feedback et les limites.

Linux/Tauri : `webkit2gtk-4.1`, `libsoup-3.0`, `librsvg2`, `patchelf` sont requis ; un
échec de build `tauri dev` vient d'abord de là.

## Structure actuelle

- Front : `src/main.ts` → `src/App.vue` (démo scaffold `greet`, à remplacer librement).
- Rust : workspace racine.
  - `crates/proto` : IR (`Block`/`Turn`/`Request`), traits provider, `mock`, `openai`
    (Chat Completions, SSE).
  - `crates/store` : sessions JSONL append-only + chemins XDG + rejeu de l'historique.
  - `crates/tools` : jail de chemins, 6 outils, troncature réversible des sorties.
  - `crates/engine` : boucle agent, permissions, plafond d'étapes, annulation.
  - `crates/daemon` : JSON-RPC sur socket Unix, sessions concurrentes, leases, worktrees.
  - `crates/cli` : binaire `aplix` (`-p`, `--json`, sessions, TUI, `serve`, `attach`,
    `trust`, `verify`).
- `src-tauri/` : backend desktop (hors workspace), lance le sidecar `aplix serve`, expose
  les commandes IPC, les événements tagués par session et le PTY.
- Frontend (`src/`) : coquille Vue (`App.vue` + composants), aucune règle métier — tout
  passe par les commandes Tauri. Un pont factice (`src/lib/mock.ts`) permet de lancer l'UI
  dans un navigateur (`bun run dev`) pour les tests visuels.
- `scripts/build-sidecar.sh` produit `src-tauri/binaries/aplix-<triple>` (ignoré par git)
  sans lequel `tauri build` échoue (`externalBin`).

## Règles non négociables (docs/05, 06, 08)

- **MIT uniquement.** Aucun code GPL-3/AGPL/SSPL (Zed/GPUI, Lumo Code, Claurst) ; idées
  oui, fichiers non.
- Toute nouvelle dépendance (`Cargo.toml` ou `package.json`) passe d'abord par
  `docs/05-dependances.md`.
- `unwrap()` interdit dans le runtime de `engine`, `tools`, `store`, `daemon` ; un
  `expect()` doit expliquer l'impossible.
- Rust edition 2024, `rustfmt`, `clippy -D warnings` ; `thiserror` aux frontières,
  `anyhow` seulement dans `cli`. Noms d'outils exposés au modèle en `snake_case`.
- Le préfixe du prompt doit rester **octet-stable** (ajout en queue, compaction en queue).
- Modèle, sorties d'outils, fichiers du dépôt et réseau = **non fiables** : validation,
  jail de chemins avec symlinks résolus, rien du dépôt n'est exécuté avant trust explicite.
- Une logique non triviale arrive avec son test ; un test ne dépend ni du réseau, ni du
  temps réel, ni d'un modèle réel.
- Commits `type(scope): impératif court` ; branches `feat/`, `fix/`, `docs/`, `chore/`.
- Ne pas nettoyer `/home/herold/Projects/tauri/` (d'autres projets y vivent), seulement ce
  dépôt.
