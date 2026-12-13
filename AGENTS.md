# AGENTS.md — Aplix Code

Agent de code natif (MIT) : un moteur Rust, un daemon, deux clients (TUI + app Tauri/Vue).
État : **scaffold (phase 0)**. Seuls `src/` (Vue) et `src-tauri/` existent ; les crates
`proto/tools/engine/store/daemon/cli` décrits dans `docs/04-architecture.md` sont la cible de
la phase 1, pas du code actuel. Ne pas les créer à l'avance.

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
- Rust : **pas de workspace à la racine**, `cargo check` à la racine échoue. Cibler le
  crate : `cargo check --manifest-path src-tauri/Cargo.toml` (idem `clippy` / `fmt`).
  Pas de CI ni de `Cargo.lock` commité aujourd'hui.

Linux/Tauri : `webkit2gtk-4.1`, `libsoup-3.0`, `librsvg2`, `patchelf` sont requis ; un
échec de build `tauri dev` vient d'abord de là.

## Structure actuelle

- Front : `src/main.ts` → `src/App.vue` (démo scaffold `greet`, à remplacer librement).
- Rust : `src-tauri/src/main.rs` appelle `aplix_code_lib::run()` (`src-tauri/src/lib.rs`).
  Le nom de lib `aplix_code_lib` est volontaire (collision bin/lib sur Windows).
- `src-tauri/tauri.conf.json` : `beforeDevCommand: bun run dev`, `beforeBuildCommand:
  bun run build`, `devUrl` 1420, `frontendDist ../dist`. Vite ignore `src-tauri`.
- Frontend = coquille : aucune règle métier (outil, contexte, permission) ne va dans Vue.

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
