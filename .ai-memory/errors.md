# Erreurs déjà rencontrées

Une erreur documentée ici se règle avant d'improviser.

## `package ... believes it's in a workspace when it's not`

Le workspace racine (`Cargo.toml`, `members = ["crates/*"]`) englobe aussi `src-tauri/`.
Sans `exclude = ["src-tauri"]`, tout `cargo` lancé dans `src-tauri/` échoue. Le crate Tauri
garde son propre `Cargo.lock` : il reste hors workspace.

## Une session `--continue` en crée une deuxième

`SessionStore::last(&ws)?.unwrap_or(SessionStore::create(&ws)?)` évalue l'argument de
`unwrap_or` **toujours**, donc crée un fichier même quand une session existe. Utiliser un
`match` explicite (`Some(session) => session, None => create`). Test : `continue_reuses_the_last_session`.

## Le dernier événement n'est pas affiché

`tokio::select!` peut voir le futur du tour terminé alors que des événements sont encore
en file. Vider la file avec `while let Ok(event) = events_rx.try_recv()` après la boucle
(le faire pour `-p` et pour la TUI), sinon `ToolEnd`/`denied` manque parfois.

## Le jail laisse passer `sub/../../x`

`canonicalize` échoue quand un dossier intermédiaire n'existe pas ; les composants `..`
survivent alors littéralement et `Path::starts_with` les compare sans les résoudre. Règle :
refuser tout `Component::ParentDir` **avant** de joindre, et revérifier après création
(TOCTOU). Test : `jail::tests::rejects_parent_traversal`.

## `cargo nextest` absent

Installé le 2026-12-13 via `curl -LsSf https://get.nexte.st/install.sh | sh` →
`~/.cargo/bin/cargo-nextest` (0.9.152), déjà dans le `PATH`. Sinon `cargo test --workspace`
fait le même travail.

## genai perd `/v1` dans l'URL du provider

`genai` traite l'`Endpoint` comme une base d'URL relative : si elle ne finit pas par `/`,
le dernier segment est remplacé (`https://host/v1` + `chat/completions` →
`https://host/chat/completions`). Le gateway répond alors une page HTML en 200, `genai` la
lit comme un stream vide et le tour se termine sans texte ni usage. Correctif : toujours
passer une base terminée par `/` (voir `GenaiProvider::new`). Symptôme : `turn_end` avec
`usage: 0` et aucune sortie, sans erreur.

## Un harness non natif ne doit pas garder le stop reason du provider

Avec `xml`/`fenced`, le modèle répond du texte ; le provider renvoie `end_turn`. Si on
exécute les appels extraits sans forcer `StopReason::ToolUse`, la boucle s'arrête avant les
outils. Corrigé dans `Engine::run_turn` (test `fenced_harness_…`).

## Le daemon perd le dernier événement d'un tour

Même course que dans `-p` : le `select!` de la tâche de session voit le futur du tour
terminé avant de vider le canal des événements internes, donc `turn.end` n'est jamais
diffusé et `attach` attend indéfiniment. Correctif : vider `event_rx.try_recv()` dans le
broadcast après la boucle (voir `crates/daemon/src/session.rs`).

## Le daemon démarre en `openai` alors que le mock est configuré

`Config::from_env` prenait `provider = openai` par défaut même avec `APLIX_MOCK_SCRIPT` :
le tour partait vers `genai` sans clé. Désormais le provider par défaut est `mock` dès
qu'un script est présent (et le modèle `mock` par défaut).

## `tauri build` échoue sur `externalBin`

Tauri exige `src-tauri/binaries/aplix-<triple>` (triple via `rustc --print host-tuple`).
Lancer `scripts/build-sidecar.sh` avant `bun run tauri build`. Le dossier `binaries/` est
ignoré par git. En dev, `APLIX_BIN` court-circuite la recherche.

## `APLIX_NO_REDUCE` ne faisait plus rien

Depuis que le CLI passe par le daemon, le registre d'outils est construit dans
`crates/daemon/src/server.rs` ; la variable n'y était plus lue, donc
`scripts/measure_phase2.py` mesurait « avant » et « après » avec les réducteurs actifs
(0 % d'écart, sortie identique). Le registre lit de nouveau la variable
(`Registry::without_reducers()`). Symptôme : la mesure déterministe rend exactement les
mêmes 10 chiffres dans les deux colonnes.

## Un `session.attach` sur la même connexion dupliquait le flux d'événements

Le serveur abonnait un forwarder par appel `session.attach`, sans mémoire de la connexion :
`aplix` attachait une fois dans `local.rs` puis une seconde dans `attach::run_with`, donc
chaque événement arrivait deux fois. Symptôme visible : deux demandes de permission pour un
seul appel d'outil, la seconde restant bloquée à l'écran et avalant toutes les touches.
Correctif : un `HashSet` de sessions déjà abonnées par connexion dans `handle_connection`
(test `attaching_twice_does_not_duplicate_the_event_stream`).
