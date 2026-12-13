# 03 — Spécification technique

## 1. Vue d'ensemble

```
        ┌──────────── clients ────────────┐
        │  CLI/TUI        App Tauri       │
        └───────┬──────────────┬──────────┘
                │  JSON-RPC 2.0 (socket locale) + events
        ┌───────▼──────────────▼──────────┐
        │            daemon                │
        │  sessions · approvals · worktrees│
        └───────────────┬─────────────────┘
                        │ appel direct (in-process)
        ┌───────────────▼─────────────────┐
        │            engine                │
        │  boucle · permissions · contexte │
        └───┬───────────┬─────────────┬───┘
            │           │             │
        ┌───▼───┐  ┌────▼────┐   ┌────▼────┐
        │ tools │  │  proto  │   │  store  │
        └───────┘  └────┬────┘   └─────────┘
                        │
                    ┌───▼───┐
                    │ genai │  transport multi-protocole
                    └───────┘
```

Le CLI n'est pas un cas particulier : il lance le daemon s'il n'existe pas, s'y connecte,
et affiche le flux. Le mode `-p` est le même chemin, avec un renderer texte.

## 2. IR interne

Le moteur ne parle jamais les types de `genai`. Il possède son propre IR :

```rust
pub enum Role { System, User, Assistant, Tool }

pub enum Block {
    Text(String),
    Reasoning { text: String, signature: Option<String> },
    ToolCall { id: String, name: String, args: serde_json::Value },
    ToolResult { call_id: String, content: String, is_error: bool },
    Image { mime: String, data: Vec<u8> },
}

pub struct Turn { pub role: Role, pub blocks: Vec<Block> }

pub struct Request {
    pub system: Vec<Block>,
    pub tools: Vec<ToolSpec>,
    pub turns: Vec<Turn>,
    pub model: ModelRef,
    pub options: ChatOptions, // temperature, max_tokens, reasoning effort, cache
}
```

Règles :

- **R1** — Un `ToolCall` garde l'`id` du provider et ne le réécrit jamais : il sert à
  rattacher le `ToolResult`.
- **R2** — Un `Reasoning` se renvoie tel quel au tour suivant, avec sa signature. On ne
  le résume pas, on ne le réordonne pas.
- **R3** — L'ordre des blocs est significatif. On ne trie jamais.
- **R4** — `crates/proto` est le seul endroit qui connaît `genai`. Deux fonctions :
  `to_wire(Request) -> genai::ChatRequest` et `from_stream(genai::ChatStreamEvent) -> Event`.

## 3. Protocoles

| Capacité | Chat Completions | Responses | Messages (Anthropic) | Gemini |
|---|---|---|---|---|
| prompt système | message `system` | `instructions` | champ `system` top-level | `systemInstruction` |
| appel d'outil | `tool_calls[]`, `arguments` = string JSON | item `function_call` | bloc `tool_use` | `functionCall` |
| résultat d'outil | message `role:"tool"` + `tool_call_id` | item `function_call_output` | `tool_result` dans un message user | `functionResponse` |
| streaming outils | deltas indexés, à concaténer | `output_item.done` | `content_block_delta` typés | `functionCall` partiel |
| état | stateless | `previous_response_id` | stateless | stateless |
| raisonnement | `reasoning` (opaque) | items `reasoning` à renvoyer | blocs `thinking` + `signature` | `thoughtSignature` |
| cache | préfixe automatique (> 1024 tk) | idem | `cache_control` explicite | implicite |
| fin de tour | `finish_reason:"tool_calls"` | `status` | `stop_reason:"tool_use"` | `finishReason` |

`genai` couvre ces quatre protocoles et le round-trip du raisonnement signé. Notre travail
est le mapping IR ↔ wire, pas le transport.

**Décision** : `max_tokens` est toujours envoyé (obligatoire chez Anthropic, ignoré ailleurs).

## 4. Harness

Un harness = ce que le modèle voit et comment on lui parle.

```rust
pub struct Harness {
    pub name: &'static str,
    pub system_prompt: &'static str,
    pub tool_naming: Naming,      // snake_case | camelCase
    pub tool_call_format: Format, // Native | XmlTags | FencedJson
    pub parallel_tools: bool,
}
```

| Harness | Pour | Format |
|---|---|---|
| `native` | frontier models | function calling natif |
| `minimal` | modèles qui n'aiment pas les longues consignes | prompt court, outils natifs |
| `xml` | modèles type Hermes | `<tool_call>{...}</tool_call>` |
| `fenced` | modèles locaux sans function calling | bloc JSON dans un fence |

Le harness ne dépend pas du protocole : un modèle Ollama peut utiliser `xml` sur
Chat Completions. C'est un réglage par modèle, déclaré en JSON.

## 5. Outils

```rust
pub enum Effect { Read, Write, Destructive }

pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: serde_json::Value,
    pub effect: Effect,
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    async fn run(&self, ctx: &ToolContext, args: serde_json::Value) -> Result<ToolOutput>;
}

pub struct ToolOutput {
    pub text: String,          // ce que voit le modèle (réduit)
    pub full: Option<PathBuf>, // sortie complète si réduite
    pub exit_code: Option<i32>,
    pub truncated: bool,
}
```

Outils de la phase 1 : `read`, `edit`, `write`, `bash`, `search` (ripgrep), `list`.
La phase 3 ajoute `web_fetch` et les outils MCP.

Contrat :

- Un outil ne décide jamais s'il peut s'exécuter : il déclare son `Effect`.
- `bash` est `Destructive` dès qu'il n'est pas reconnu comme lecture seule par une
  allowlist de commandes.
- Toute sortie > 4 000 tokens passe par un réducteur (§8).

## 6. Permissions

```rust
pub enum Mode { Ask, AutoEdit, Plan, Yolo }
pub enum Decision { Allow, Ask, Confirm(String), Deny(String) }

pub fn decide(mode: Mode, effect: Effect, tool: &str, always: &HashSet<String>) -> Decision;
```

Matrice :

| Mode | Read | Write | Destructive |
|---|---|---|---|
| `ask` | allow | ask | ask |
| `auto-edit` | allow | allow | ask |
| `plan` | allow | deny | deny |
| `yolo` | allow | allow | confirm |

`Confirm` = demande même en `yolo` et même après un « toujours autoriser » (ex. `rm -rf /`,
`git push --force`, écriture hors dépôt).

Règles utilisateur (`~/.config/aplix-code/permissions.json` et `.aplix/permissions.json`) :

```json
{
  "allow": ["bash(git status)", "bash(cargo test *)"],
  "ask":   ["bash(git push *)"],
  "deny":  ["bash(rm -rf *)", "read(.env*)", "write(.git/**)"]
}
```

Grammaire : `outil(sujet)` où `sujet` est la commande ou le chemin ; `*` = joker. Un
sujet sans parenthèses vaut pour tout l'outil. Ordre d'évaluation : `deny` > `ask` >
`allow` > défaut du mode.

**Piège connu** : le matching sur une commande shell se contourne (`git  push`,
`bash -c '...'`). La règle est donc un filtre de premier niveau, pas une sandbox ; la
sandbox réelle est le jail de chemins (§08) et la confirmation humaine.

## 7. Contexte et tokens

Ordre du prompt, **octet-stable** :

```
[ system ][ tools ][ memory ][ project context ][ historique… ][ tour courant ]
         ↑ cache breakpoint          ↑ jamais réécrit
```

- **R5** — On n'ajoute qu'en queue. Aucune réécriture du préfixe sans invalider le cache.
- **R6** — Les `tools` (statiques, 2–4 k tokens) sont le point de cache prioritaire.
- **R7** — La compaction ne touche qu'au **milieu** de l'historique ; système, outils et
  N derniers tours sont intouchables.

Budget : `compact_at` par défaut = 85 % de la fenêtre ; réglable en tokens (`100k`) ou en
part (`70%`). En dessous de 6 tours, on ne compacte pas.

## 8. Réduction de sorties d'outils

Six réducteurs, pas cent :

| Réducteur | Déclencheur | Ce qu'il garde |
|---|---|---|
| `build` | `cargo build`, `tsc`, `make` | erreurs + warnings, pas les succès |
| `test` | `cargo test`, `pytest`, `vitest` | échecs + résumé, pas les tests verts |
| `errors` | commande avec code ≠ 0 | stderr, 40 lignes autour |
| `grep` | `rg`, `grep` | regroupé par fichier, tronqué |
| `diff` | `git diff`, `git status` | lignes changées seulement |
| `tree` | `ls`, `tree`, `find` | arborescence compacte |

Contrat de chaque réducteur :

1. **Déterministe** — même entrée, même sortie.
2. **Ne cache jamais une erreur** — un test rouge reste visible.
3. **Réversible** — la sortie complète est écrite dans
   `~/.cache/aplix-code/out/<sha256>.txt`, et le texte envoyé au modèle finit par
   `[full output: <path>]`. L'outil `recall` permet au modèle de la relire.
4. **Mesurable** — chaque réduction enregistre `tokens_before`, `tokens_after`.

Ordre de valeur : cache de prompt ≫ réduction des sorties > compaction.

## 9. Sessions

Format JSONL append-only, une ligne par événement :

```json
{"seq":1,"ts":1766000000,"kind":"user","body":{"text":"corrige la race"}}
{"seq":2,"ts":1766000001,"kind":"tool_call","body":{"id":"call_1","name":"read","args":{"path":"src/worker.rs"}}}
```

- `seq` strictement croissant, jamais réécrit.
- `--fork` crée une nouvelle session dont la première ligne pointe la session parente.
- Un hash chaîné optionnel (`prev`, `hash`) permet la vérification locale, sans prétendre
  à une preuve tierce.
- Emplacement : `~/.local/share/aplix-code/sessions/<project-hash>/<session-id>.jsonl`.

## 10. Daemon et RPC

Socket : `~/.local/share/aplix-code/daemon.sock` (Unix), `\\.\pipe\aplix-code` (Windows,
phase 4). JSON-RPC 2.0, une ligne par message.

Méthodes :

| Méthode | Rôle |
|---|---|
| `session.create` | `{cwd, provider, model, mode}` → `{id}` |
| `session.prompt` | `{id, text}` → `{turn_id}` |
| `session.cancel` | `{id}` |
| `session.list` / `session.get` | sessions du projet |
| `approval.respond` | `{approval_id, decision, scope}` |
| `config.get` / `config.set` | providers, modèles, règles |
| `worktree.create` / `worktree.remove` | isolation d'un agent parallèle |

Événements (notifications serveur → clients) :

```
stream.delta       {turn_id, block_index, text}
stream.reasoning   {turn_id, text}
tool.start         {turn_id, call_id, name, args_view}
tool.end           {turn_id, call_id, ok, reduced, full_path}
approval.request   {approval_id, kind, preview}
turn.end           {turn_id, usage: {input, cached, output}}
error              {code, message, retryable}
```

Un seul consommateur peut posséder une session à la fois (`session.attach` → lease) ;
les autres sont en lecture seule. C'est ce qui évite deux clients qui écrivent le même
fichier.

## 11. Erreurs et reprises

| Cas | Comportement |
|---|---|
| 429 / 5xx / timeout | retry avec backoff exponentiel (1 s → 120 s), max 10 |
| 401 | pas de retry, message explicite + `aplix login` |
| Contexte dépassé | compaction forcée, puis retry une fois |
| Appel d'outil invalide (JSON) | une tentative de réparation, puis erreur retournée au modèle |
| Annulation | `CancellationToken`, session marquée `cancelled`, cohérente |

## 12. Stratégie de test

- **Fixtures de protocole** : `crates/proto/tests/fixtures/<protocole>/<cas>.json`,
  enregistrées une fois, rejouées sans réseau. Couvre texte, tool call, raisonnement,
  erreur, stream tronqué.
- **Golden tests de réducteurs** : entrée réelle + sortie attendue, versionnés.
- **Tests de permissions** : table exhaustive mode × effet × règle.
- **Test de jail** : `read ../../etc/passwd`, symlink hors dépôt, chemin absolu.
- **Test d'intégration** : `mock` provider scripté, une session complète en mémoire.
- **Smoke desktop** : `tauri build` + démarrage 2 s en CI, pas de test d'UI fragile.
