# 04 — Architecture

## 1. Principe

**Un moteur, un daemon, plusieurs clients.** Le moteur ne connaît ni le terminal ni la
fenêtre : il produit un flux d'événements. Tout ce qui affiche est un abonné.

C'est le modèle qu'ont convergé Codex (`codex app` est une sous-commande du même binaire
CLI), Antigravity (Desktop + IDE + CLI + SDK derrière un « agent manager ») et Claude Code
(terminal + IDE + onglet desktop). On ne l'invente pas, on l'applique.

Conséquences directes :

- ajouter un client ne touche pas le moteur ;
- le multi-projet appartient au daemon, pas au GUI ;
- le desktop peut être réécrit sans risque pour le reste ;
- la TUI est une garantie de continuité (SSH, CI, Linux cassé).

## 2. Crates

```
aplix-code/
├─ apps/
│  └─ desktop/            Tauri 2 + Vue 3 + TS (coquille, pas de logique agent)
├─ crates/
│  ├─ proto/              IR + pont genai + fixtures de protocole
│  ├─ tools/              registre d'outils, jail de chemins, réducteurs
│  ├─ engine/             boucle agent, permissions, contexte, compaction
│  ├─ store/              sessions JSONL, config, secrets
│  ├─ daemon/             RPC, sessions vivantes, worktrees, leases
│  └─ cli/                binaire `aplix` : TUI, `-p`, `serve`, `app`
├─ docs/
└─ Cargo.toml (workspace)
```

Dépendances autorisées entre crates (sens unique, pas de cycle) :

```
cli → daemon → engine → {tools, proto, store}
tools → proto
store → proto
proto → genai (pin 0.7)
```

Le daemon est la seule voie d'exécution : `aplix` / `aplix -p` se connectent à un daemon
existant, ou en démarrent un dans leur propre processus. Le desktop lance le binaire
`aplix` en sidecar (`serve`) et lui parle en JSON-RPC ; le webview ne connaît que les
commandes Tauri, jamais le protocole.

Règles :

- `engine` n'importe **ni** `tauri` **ni** `ratatui` **ni** `clap`.
- `desktop` n'importe que `daemon` (via IPC) et les types partagés sérialisables.
- `proto` est le seul crate qui dépend de `genai` (phase 2). Les quatre protocoles
  (Chat Completions, Responses, Messages, Gemini) et Ollama passent par lui ; `mock`,
  `fixture` et le wrapper de mesure restent dans `proto`.

## 3. Flux d'un tour

```
client                daemon                 engine                 proto/genai
  │ session.prompt ─────▶│                       │                       │
  │                      │── prompt(tx) ───────▶│                       │
  │                      │                       │── Request ──────────▶│
  │                      │                       │◀─ StreamEvent ────────│
  │◀─ stream.delta ──────│◀─ Event::Delta ───────│                       │
  │                      │                       │                       │
  │                      │                       │── ToolCall ──▶ tools  │
  │◀─ approval.request ──│◀─ Event::Approval ────│  (attend)             │
  │─ approval.respond ──▶│── Decision ──────────▶│                       │
  │◀─ tool.end ──────────│◀─ Event::ToolEnd ─────│                       │
  │                      │                       │── Request (+result) ─▶│
  │◀─ turn.end ──────────│◀─ Event::TurnEnd ─────│                       │
```

Le moteur est **suspendable** : quand une approbation ou un outil long bloque, il rend la
main et reprend sur un événement. C'est ce qui permet plusieurs sessions dans un même
processus sans threads bloqués.

## 4. Multi-projet

- Une **session** = `(workspace_root, session_id)`. Le workspace est fixé à la création.
- Un **projet** dans le desktop = une fenêtre = un `workspace_root`.
- Un **agent parallèle** sur le même dépôt tourne dans un **git worktree** distinct
  (`~/.local/share/aplix-code/worktrees/<session-id>`). C'est l'isolation qui évite deux
  agents qui se marchent dessus.
- Le travail dans un worktree se termine par une branche nommée `aplix/<session-id>`,
  à merger ou jeter.

Une session vivante = un `Engine` possédé par une tâche du daemon, un broadcast
d'événements et un lease. Le CLI local garde le même chemin in-process pour `-p` et la TUI.

## 5. Où vivent les fichiers

| Chemin | Contenu |
|---|---|
| `~/.config/aplix-code/config.json` | provider, modèle, mode, préférences |
| `~/.config/aplix-code/providers.json` | endpoints, clés de résolution, fenêtres de contexte |
| `~/.config/aplix-code/permissions.json` | règles globales |
| `.aplix/permissions.json` | règles du projet (jamais exécutées sans trust) |
| `~/.local/share/aplix-code/sessions/` | sessions JSONL |
| `~/.local/share/aplix-code/daemon.sock` | IPC |
| `~/.local/share/aplix-code/worktrees/` | worktrees des agents parallèles |
| `~/.cache/aplix-code/out/` | sorties d'outils complètes (réduction) |
| `~/.cache/aplix-code/models/` | cache de listes de modèles |

Secrets : trousseau OS (Secret Service / Keychain / Credential Manager). Jamais en clair
dans `config.json`. Variables d'environnement toujours prioritaires.

## 6. Le desktop ne code pas

`apps/desktop` contient trois choses, pas plus :

1. le **renderer** (Vue) : chat, éditeur, diff, terminal, panneau d'approbations ;
2. un **pont IPC** : invoque les méthodes du daemon, s'abonne aux événements ;
3. le **bundling** : le binaire `aplix` embarqué en sidecar Tauri.

Toute décision (quel outil, quel contexte, quelle permission) est prise côté daemon. Si
un jour le frontend contient une règle métier, c'est un bug d'architecture.

## 7. Pourquoi pas d'autre découpage

| Alternative | Pourquoi non |
|---|---|
| Un seul crate | Recompiler 100 k lignes pour changer le titre d'une fenêtre. |
| Trait `Provider` par vendeur | 15 impls qui ne diffèrent que par une URL. On abstrait le protocole, pas la marque. |
| Agent dans le process Tauri | Deux runtimes d'agent, deux jeux de bugs, impossible de tester en CI. |
| GUI purement Rust (CPUI/egui/iced) | Pas d'éditeur de code ni de terminal matures ; on écrirait trois ans de widgets. |
| Réutiliser les crates de Zed | GPL-3.0, incompatible avec le MIT du projet. |

## 8. Ce qui doit rester vrai dans un an

1. `engine` ne sait pas qu'un desktop existe.
2. `proto` est remplaçable en une semaine.
3. Une session se relit sans l'agent.
4. Deux clients peuvent observer la même session sans se corrompre.
5. Aucun fichier du dépôt ne s'exécute sans trust.
