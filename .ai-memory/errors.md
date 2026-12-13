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
