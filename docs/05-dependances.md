# 05 — Dépendances et licences

Politique : le projet est **MIT**. Sont acceptées les licences **MIT, Apache-2.0, BSD-2/3,
ISC, MPL-2.0, Zlib, Unicode-3.0**. Sont **interdites** : GPL-2/3, AGPL, SSPL, BUSL, et
toute licence « source available ».

Règle : aucune dépendance n'entre dans un `Cargo.toml` ou un `package.json` sans être
listée ici. `cargo-deny` (à ajouter au scaffold CI) fait respecter la politique.

## 1. Backend (Rust)

| Crate | Version cible | Licence | Rôle | Risque |
|---|---|---|---|---|
| `genai` | `=0.7.0` (pin) | MIT / Apache-2.0 | transport multi-protocole (Chat Completions, Responses, Messages, Gemini, Ollama) ; vérifié en live sur Chat Completions, Messages et Responses ; `proto` est le seul crate qui le connaît | API mouvante en 0.8 alpha → **pin exact** ; `Endpoint` sans `/` final perd le dernier segment d'URL (voir `.ai-memory/errors.md`) |
| `tauri` | `2` | MIT / Apache-2.0 | coquille desktop + IPC + sidecar | webview système (WebKitGTK sur Linux) |
| `tokio` | `1` | MIT | runtime async | — |
| `serde` / `serde_json` | `1` | MIT / Apache-2.0 | sérialisation, IR, fixtures | — |
| `clap` | `4` | MIT / Apache-2.0 | CLI | — |
| `ratatui` | `0.30` (feature `crossterm_0_29`) | MIT | TUI plein écran du CLI : transcript, approbations, barre de statut | crossterm vient par ré-export (`ratatui::crossterm`), pas de dépendance directe : une seule version dans le graphe |
| `ignore` | `0.4` | Unlicense / MIT | respect du `.gitignore` pour la recherche | — |
| `globset` | `0.4` | Unlicense / MIT | matching des règles de permission | jokers, voir §06 spec |
| `similar` | `2` | Apache-2.0 | calcul de diff | — |
| `tree-sitter` + grammaires | `0.25` | MIT | découpe de code pour le contexte | une grammaire = un crate, à n'ajouter qu'en phase 3 |
| `portable-pty` | `0.9` | MIT | PTY du terminal desktop (spawn du shell, lecture/écriture, resize) | côté Rust uniquement, jamais exposé au webview |
| `sha2` | `0.10` | MIT / Apache-2.0 | hash des sorties réduites, hash chaîné | — |
| `dirs` | `6` | MIT / Apache-2.0 | chemins de config/cache par OS | — |
| `thiserror` | `2` | MIT / Apache-2.0 | erreurs typées aux frontières | — |
| `anyhow` | `1` | MIT / Apache-2.0 | erreurs dans `cli` uniquement (docs/06) | jamais dans les libs |
| `futures-util` | `0.3` | MIT / Apache-2.0 | itération sur le stream `genai` (`StreamExt::next`) | — |
| `async-trait` | `0.1` | MIT / Apache-2.0 | traits `Provider` et `Tool` object-safe | — |
| `tokio-util` | `0.7` | MIT | `CancellationToken` (annulation de tour, `Esc`) | — |
| `tempfile` | `3` | MIT / Apache-2.0 | **dev** : dossiers temporaires des tests | jamais en dépendance de prod |
| `tracing` + `tracing-subscriber` | `0.1` / `0.3` | MIT | logs structurés locaux | — |
| `zeroize` | `1` | MIT / Apache-2.0 | effacement des secrets en mémoire | — |
| `secret-service` / `keyring` | selon OS | MIT / Apache-2.0 | trousseau système | Linux headless : fallback fichier 0600 |
| `toml` ou `json5` | — | — | **non retenu** : `serde_json` suffit pour la config | — |

Interdits explicites, et pourquoi :

| Crate | Licence | Pourquoi non |
|---|---|---|
| crates de Zed (`rope`, `text`, `gpui`) | GPL-3.0 | contamine le MIT |
| code de Lumo Code / Claurst | GPL-3.0 | idem |
| `rmcp` < 3 | MIT | deux advisories RUSTSEC ouverts (SSRF OAuth, buffering) → n'ajouter MCP qu'avec `rmcp` ≥ 3 |

## 2. Frontend (TypeScript)

| Paquet | Version | Licence | Rôle |
|---|---|---|---|
| `vue` | `3.5` | MIT | framework UI |
| `vite` | `8` | MIT | build/dev server |
| `typescript` | `6` | Apache-2.0 | typage |
| `vue-tsc` | `3` | MIT | type-check du build |
| `@tauri-apps/api` | `2` | MIT / Apache-2.0 | IPC et événements |
| `@tauri-apps/plugin-opener` | `2` | MIT / Apache-2.0 | ouvrir un lien externe |
| `codemirror` + `@codemirror/state` + `@codemirror/view` + `@codemirror/lang-javascript` | `6` | MIT | éditeur de code et lots de base |
| `@codemirror/merge` | `6` | MIT | vue diff côte à côte (revue) |
| `@xterm/xterm` + `@xterm/addon-fit` | `5` | MIT | terminal |
| `markdown-it` (ou `marked`) | — | MIT | rendu du chat, à ajouter en phase 4 |
| `shiki` (optionnel) | — | MIT | coloration hors éditeur, si CodeMirror ne suffit pas |

Règles frontend : pas de framework CSS lourd, pas de state manager avant d'en avoir
besoin (les composables Vue suffisent), pas de `node_modules` de 400 Mo.

## 3. Outils de développement

| Outil | Licence | Usage |
|---|---|---|
| `cargo-deny` | MIT / Apache-2.0 | licences, advisories, doublons |
| `cargo-nextest` | MIT / Apache-2.0 | tests plus rapides |
| `clippy` / `rustfmt` | MIT / Apache-2.0 | lint et format |
| `eslint` + `prettier` | MIT | frontend |
| `gh` | MIT | repo, PR, releases |
| `@hypothesi/tauri-mcp-server` | `0.13.3` (pin, devDependency) | MIT | MCP qui pilote l'app Tauri : screenshots, DOM, clics, logs, IPC — **dev uniquement** |
| `@hypothesi/tauri-mcp-cli` | `0.13.3` (pin, devDependency) | MIT | même chose en ligne de commande (`tauri-mcp driver-session start`) |
| `tauri-driver` | `2.2.0` (outil local/CI) | MIT / Apache-2.0 | pilote WebDriver des apps Tauri, scénario desktop |
| `tauri-plugin-mcp-bridge` (crate) | `0.13` (pin) | MIT | pont MCP, feature `dev-tools` + `debug_assertions` uniquement, `127.0.0.1` | `compile_error!` en release ; voir docs/11 |
| `tauri-driver` + `WebKitWebDriver` | MIT / Apache-2.0 | prérequis Linux du mode automation |

Notes sur `mcp-server-tauri` (hypothesi, 343 ★, MIT) : 19 outils (UI automation, IPC,
logs, mobile), Node 20+, Tauri CLI, nécessite le plugin `tauri-plugin-mcp-bridge` dans
`src-tauri`. Le projet indique lui-même être développé par des agents et pouvoir contenir
des bugs : il sert à **vérifier**, jamais à démontrer la correction. Le bridge est une
surface d'exécution de code (webview, IPC) → il doit être compilé hors des builds de
release (feature `dev-tools`, `cfg!(debug_assertions)`).

## 4. Ce qu'on n'installe pas, volontairement

- Pas de framework de plugins, pas de bus d'événements externe : le daemon suffit.
- Pas de base de données : JSONL et un index en mémoire.
- Pas de conteneur : le binaire est statique si possible.
- Pas de télémétrie, donc aucun SDK d'analytics.

## 5. Suivi

À chaque ajout :

1. vérifier la licence dans `cargo metadata` / `package.json` ;
2. l'ajouter au tableau ci-dessus avec son rôle réel ;
3. si un advisory existe, écrire la raison et **la condition de sortie** dans `deny.toml` ;
4. si la licence est ambiguë, ne pas l'ajouter.

Le `deny.toml` du projet devra ressembler à celui de Lumo Code sur ce point précis : un
`ignore` sans condition de sortie est une dette déguisée en configuration.
