# 09 — Roadmap

Quatre phases, chacune **utilisable**. On ne passe à la suivante qu'après avoir coché les
critères d'acceptation. Aucune phase n'ajoute de fonctionnalité prévue pour une phase
ultérieure.

---

## Phase 0 — Socle (fait)

**Livrables**

- Projet Tauri 2 + Vue 3 + TypeScript, build et `tauri dev` fonctionnels.
- Licence MIT, README, ce dossier `docs/`, `.ai-memory/`.
- Dépôt GitHub avec description et topics.

**Fini quand** : `bun run tauri dev` ouvre une fenêtre, `git log` contient le commit
initial, le dépôt distant est lié.

---

## Phase 1 — Moteur + CLI (2–3 semaines)

**État : implémenté et vérifié de bout en bout** avec un endpoint OpenAI-compatible
(FreeLLMAPI, modèle `auto`) : `aplix -p "ajoute un README et un .gitignore"` produit
exactement ces deux fichiers, `supprime le dossier build` est refusé en `plan`, et
`--continue` rejoue l'historique complet (appels d'outils inclus).

**Livrables**

- Workspace Cargo : `proto`, `tools`, `engine`, `store`, `cli`.
- IR (`Block`, `Turn`, `Request`) + provider `mock` scripté.
- Boucle agent : appel modèle, exécution d'outils, retour, fin de tour, plafond d'étapes.
- Quatre outils : `read`, `edit`, `bash`, `search` + `write`, `list`.
- Permissions : 4 modes, 3 effets, règles `allow/ask/deny`, jail de chemins.
- Sessions JSONL, `--continue`, `--resume`, `-p` (texte et JSON).
- Un provider réel (celui que tu paies), en direct (pas `genai` encore).
- TUI linéaire : pas d'écran plein, pas de panneaux.

**Fini quand**

- `aplix -p "ajoute un README et un .gitignore"` produit exactement deux fichiers.
- `aplix -p "supprime le dossier build"` demande confirmation et refuse en `plan`.
- `read ../../etc/passwd` est rejeté (test présent).
- `--continue` reconstruit l'historique complet, appels d'outils inclus.
- `cargo nextest run` passe, sans réseau.

**Non-goals** : multi-provider, daemon, desktop, MCP, compaction intelligente.

---

## Phase 2 — Multi-provider et tokens (2 semaines)

**État : implémenté et mesuré.** `proto` passe par `genai 0.7` (4 protocoles + Ollama),
harnesses `native|minimal|xml|fenced`, appels d'outils parallèles, cache de préfixe,
six réducteurs + `recall`, compaction en queue, fixtures record/replay. Les protocoles
OpenAI Chat Completions, Anthropic Messages et OpenAI Responses sont vérifiés en live sur
un gateway local (tool calls et usage compris) ; Gemini n'est pas exposé par ce gateway
(404) et reste validé par fixture. Mesure du 2026-12-14 dans
[`10-mesure-phase2.md`](10-mesure-phase2.md) : **66,3 %** de tokens d'entrée en moins sur
les 10 actions scriptées, **34,7 %** sur 10 tâches réelles.

**Livrables**

- `crates/proto` bascule sur `genai` 0.7 : Chat Completions, Responses, Messages, Gemini,
  endpoints OpenAI-compatibles.
- Harnesses `native`, `minimal`, `xml`, `fenced`.
- Appels d'outils **parallèles**.
- Préfixe stable + cache : `cache_control` sur les outils, ordre d'assemblage figé.
- Six réducteurs d'sorties + `recall` + écriture des sorties complètes.
- Compaction en queue, `--compact-at`.
- Fixtures de protocole versionnées pour les 4 protocoles.

**Fini quand**

- Le même prompt passe sur OpenAI, Anthropic et Ollama sans changer de code.
- Les fixtures rejouent un stream complet (texte + 2 tool calls + raisonnement) hors ligne.
- Sur 10 tâches internes, les tokens d'entrée baissent d'au moins 30 % par rapport à la
  phase 1, cache mesuré dans `usage`.
- Les appels d'outils parallèles réduisent la durée d'un tour multi-outils.

**Non-goals** : daemon, desktop, MCP.

---

## Phase 3 — Daemon et multi-session (2–3 semaines)

**État : implémenté.** `crates/daemon` (JSON-RPC sur socket Unix 0600, token, leases,
sessions concurrentes, worktrees), `aplix serve` / `aplix attach`, trust par empreinte
(`aplix trust`), hash chaîné et `aplix verify`. Le CLI passe par le daemon (démarrage
in-process si aucune socket), `config.set` persiste les réglages, `session.list {cwd}`
inclut l'historique disque, et les méthodes coûteuses sont limitées par fenêtre.
Test d'intégration : 3 clients, 2 sessions, 1 worktree, sans corruption ; un client qui se
déconnecte ne tue pas le tour.

**Livrables**

- `crates/daemon` : JSON-RPC sur socket, leases, événements.
- `aplix serve` + `aplix attach` (TUI connectée à un daemon existant).
- Multi-sessions concurrentes, une session = un workspace.
- Worktrees git pour les agents parallèles (`worktree.create` / `worktree.remove`).
- Trust des projets (hooks, config, plugins) + vérification par empreinte.
- Hash chaîné optionnel des sessions, `aplix verify`.
- Réglages : `compact_at`, réducteurs, modes par défaut.

**Fini quand**

- Deux sessions tournent en parallèle sur le même dépôt sans se marcher dessus.
- Un deuxième client observe une session sans pouvoir la piloter (lease).
- Couper un client ne tue pas le tour côté daemon.
- Un dépôt avec un `permissions.json` hostile ne s'exécute pas avant `trust`.
- Test d'intégration : 3 clients, 2 sessions, 1 worktree, sans corruption.

**Non-goals** : desktop, MCP générique, sous-agents.

---

## Phase 4 — Application desktop (3–4 semaines)

**État : implémenté.** Sidecar `aplix` lancé par Tauri (ou binaire dev via `APLIX_BIN`), pont
IPC (commandes + événements tagués par session), 3 panneaux + terminal PTY, CodeMirror 6,
revue de diff `@codemirror/merge` avec accept/reject par fichier (les écritures de l'agent
sont proposées, pas appliquées), palette ⌘K, raccourcis, thèmes sombre/clair, chat et
listes limités (200 messages + rendu batché). Tests GUI pilotés par MCP : bridge dev-only
(`dev-tools`), scénario `scripts/e2e-desktop.sh` (prompt → approbation → diff → acceptation
→ multi-fenêtres) exécuté deux fois sous Xvfb, plus un test négatif de sélecteur cassé.
Limite assumée : dmg/msi non produits sur Linux (config et checksums prêts).

**Livrables**

- Tauri 2, binaire `aplix` embarqué en sidecar.
- Une fenêtre = un projet ; sessions sœurs listées.
- CodeMirror 6 pour l'éditeur, `@codemirror/merge` pour le diff.
- xterm.js + PTY persistant partagé humain/agent.
- Review de diff : accepter / rejeter / commenter par fichier et par hunk.
- Panneau d'approbations non bloquant.
- Palette de commandes `⌘K`, raccourcis, thème sombre et clair.
- Virtualisation des longues listes, budget de frame < 16 ms.
- Tests de l'app pilotés par MCP (`tauri-plugin-mcp-bridge` + `mcp-server-tauri`) :
  screenshot, DOM snapshot, clics, saisie, logs console, capture IPC.

**Fini quand**

- Un parcours complet (prompt → tool calls → diff → approbation → fichier écrit) est joué
  sans intervention manuelle, avec screenshots et DOM comme preuve.
- Ouvrir deux projets = deux fenêtres, deux sessions isolées.
- Un changement de 5 fichiers se relit et s'approuve sans toucher au terminal.
- Le terminal de l'app affiche une commande lancée par l'agent **et** par l'humain.
- `tauri build` produit un installateur qui démarre en < 2 s.
- Aucune règle métier dans le frontend (revue de code explicite).

**Non-goals** : IDE complet, extensions, onglets inter-projets.

---

## Phase 5 — TUI plein écran (livrée)

**État : implémenté.** `crates/cli/src/tui` remplace le REPL quand les deux extrémités
sont un terminal (sinon le REPL reste, tel quel). C'est un client du même flux
d'événements que l'app desktop : aucune logique métier, aucun changement du daemon.

**Livrables**

- Écran alterné ratatui : transcript défilant (texte, outils, erreurs), ligne de prompt,
  barre de statut, modale de permission.
- Édition de ligne (frappe, retour arrière, `Ctrl-U`), historique `↑` / `↓`, `PgUp` /
  `PgDn` pour remonter, `Esc` annule le tour, `Ctrl-C` quitte (ou annule).
- Approbations sans blocage : file d'attente, `y` / `a` / `n`, la modale passe à la
  suivante dès la réponse.
- `/exit` quitte proprement ; session en lecture seule : prompt grisé et statut explicite.
- Tests : état pur (`state.rs`) et rendu sur `TestBackend` ; smoke test en pty hors CI.

**Fini quand** : `aplix` ouvre la TUI, un tour s'affiche, une permission s'accorde au
clavier, et `aplix -p` / `--json` / les pipes ne changent pas.

**Non-goals** : markdown, coloration syntaxique, images, mode vim, souris, thèmes.

---

## Après (v2, non planifié)

- MCP (avec `rmcp` ≥ 3, pas avant), en read-only par défaut.
- Hooks et plugins, avec trust obligatoire.
- Sous-agents en worktree, dashboard de review.
- Sandbox réelle (bwrap / seatbelt / Job Objects) — le vrai chantier de sécurité.
- Support Windows du daemon (named pipe).
- Publication : tap Homebrew, paquets AUR, `.deb`, `.dmg`, `.msi`.

## Dimensionnement de référence

| Crate | Phase 1 | Cible v1 |
|---|---|---|
| `proto` | 400 lignes | 900 |
| `tools` | 1 200 | 2 200 |
| `engine` | 1 500 | 2 800 |
| `store` | 400 | 700 |
| `daemon` | — | 1 200 |
| `cli` | 900 | 1 800 |
| `apps/desktop` | — | 6 000 (TS + Vue) |
| **Total Rust** | ~4 400 | ~9 600 |

Si un crate dépasse deux fois sa cible, c'est un signal de périmètre, pas de talent.
