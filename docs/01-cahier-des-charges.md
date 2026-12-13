# 01 — Cahier des charges

## 1. Objet

Construire **Aplix Code** : un agent de code natif, multi-provider, distribué en binaire
unique pour le CLI et en application desktop, sous licence MIT.

Le produit doit tenir la comparaison avec les agents de référence (Codex, Claude Code,
OpenCode) sur l'essentiel — lire un dépôt, éditer des fichiers, lancer des commandes,
demander avant ce qui est risqué — sans en reprendre ni le runtime (Node/browser) ni le
modèle économique.

## 2. Problème

Un agent de code utile aujourd'hui exige : un runtime lourd (Node, Electron), un compte
chez un fournisseur unique, et une confiance aveugle dans le harness. Les alternatives
« maison » cassent sur trois points : elles ne tiennent qu'un seul protocole d'API, elles
ne savent pas gérer le contexte (tokens, cache, compaction), et elles n'inspirent pas
confiance sur les permissions.

## 3. Utilisateurs

| Utilisateur | Ce qu'il attend |
|---|---|
| Développeur solo | Un binaire qui démarre vite, marche en SSH, et accepte ses propres clés. |
| Équipe/plateforme | Un moteur scriptable (`-p`, JSON), des sessions reprises, un comportement reproductible en CI. |
| Utilisateur d'app desktop | Plusieurs projets ouverts en parallèle, review de diff lisible, aucune ligne de commande. |

## 4. Périmètre

### 4.1 MVP (phase 1) — utilisable en CLI

- Moteur + boucle agent, un provider, quatre outils, TUI linéaire, mode headless `-p`.
- Permissions : `ask`, `auto-edit`, `plan`, `yolo` + règles `allow/ask/deny`.
- Sessions persistées, `--continue`, `--resume`.

### 4.2 v1 (phases 2–3) — multi-provider et daemon

- Tous les protocoles via `genai` : Chat Completions, Responses, Messages, Gemini,
  endpoints OpenAI-compatibles.
- Harnesses par famille de modèles.
- Daemon : multi-sessions, multi-projets, worktrees, flux d'événements.
- Réduction de sorties d'outils, cache de prompt, compaction.

### 4.3 v2 (phase 4) — application desktop

- Tauri + Vue 3 + TypeScript, une fenêtre = un projet.
- Éditeur (CodeMirror 6), terminal (xterm.js), review de diff, panneau d'approbations.

### 4.4 Hors périmètre (assumé)

- Pas de cloud, pas de compte hébergé, pas de télémétrie par défaut.
- Pas de agents en arrière-plan à distance, pas d'app mobile.
- Pas de plugins/hooks/MCP avant la phase 3 (ils arrivent après le daemon, pas avant).
- Pas de support Windows natif avant que le daemon et le path jail soient stables
  (le transport IPC Windows — named pipe — est un chantier à part).

## 5. Exigences fonctionnelles

| ID | Exigence |
|---|---|
| EF-01 | L'agent lit, écrit et édite des fichiers dans le répertoire du projet, jamais en dehors. |
| EF-02 | L'agent lance des commandes shell, avec sortie capturée et code de retour. |
| EF-03 | Toute action classée `Write` ou destructrice demande confirmation, sauf mode explicite. |
| EF-04 | Le contexte est géré : préfixe stable, réduction des sorties d'outils, compaction. |
| EF-05 | Une session se reprend, se branche (`--fork`) et reste lisible en JSONL. |
| EF-06 | Un même moteur fonctionne avec au moins : OpenAI, Anthropic, Gemini, Ollama. |
| EF-07 | L'app desktop gère plusieurs projets, un par fenêtre, sans partager l'état agent. |
| EF-08 | L'utilisateur peut voir et approuver chaque changement de fichier avant application. |
| EF-09 | Rien venant du dépôt (hook, config, plugin) ne s'exécute avant un trust explicite. |

## 6. Exigences non fonctionnelles

| ID | Exigence | Cible |
|---|---|---|
| ENF-01 | Démarrage à froid du CLI | < 100 ms |
| ENF-02 | Mémoire au repos (app desktop) | < 150 MB |
| ENF-03 | Latence de rendu d'un token streamé | < 16 ms par frame |
| ENF-04 | Binaire CLI | < 30 MB, statique si possible |
| ENF-05 | Aucune dépendance runtime (pas de Node, pas de Python) | obligatoire |
| ENF-06 | Fonctionne hors ligne avec un provider local | obligatoire |
| ENF-07 | Test déterministe des protocoles sans réseau (fixtures) | obligatoire |
| ENF-08 | Pas de perte de données : écriture atomique, session append-only | obligatoire |

## 7. Contraintes

1. **Licence MIT.** Aucun code GPL-3 (Lumo Code, Claurst, Zed/GPUI) n'est copié. Les
   dépendances Apache-2.0 sont autorisées avec notice.
2. **Pas de dépendance à un registre privé** : tout doit se builder avec un `cargo build`
   sur une machine vierge.
3. **Un seul langage côté moteur** : Rust. Le frontend desktop est en TypeScript.
4. **Pas d'abstraction spéculative** : chaque crate existe parce qu'une phase l'exige.

## 8. Critères d'acceptation globaux

- Sur un dépôt vierge, `aplix -p "ajoute un README et un .gitignore"` produit les deux
  fichiers, sans modifier autre chose, et laisse une session rejouable.
- Le même prompt fonctionne avec trois providers différents sans changement de code.
- Sur un monorepo de 10 000 fichiers, un prompt qui touche 3 fichiers ne consomme pas
  plus de X tokens de contexte (budget fixé en phase 3).
- L'app desktop ouvre deux projets en parallèle et chaque agent ignore l'autre.

## 9. Risques

| Risque | Mitigation |
|---|---|
| `genai` 0.8 alpha casse son API | Pinner 0.7, isoler derrière `crates/proto`. |
| WebKitGTK instable sur Linux | La TUI est un client de première classe, même daemon. |
| Le périmètre dérive vers un IDE | Le desktop reste un client ; aucun éditeur maison. |
| Cache de prompt non exposé par `genai` | Vérifier en phase 2 ; sinon adaptateur maison pour le provider principal. |
| Fuite de tokens sur les sorties d'outils | Réducteurs + `recall` + budget mesuré en phase 3. |
