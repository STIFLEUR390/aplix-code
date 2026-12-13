# Mémoire du projet — Aplix Code

Point d'entrée pour tout agent travaillant sur ce dépôt. Lire ce fichier d'abord, puis
seulement les documents nécessaires à la tâche.

## Résumé

Agent de code natif, MIT, multi-provider. Un moteur Rust, un daemon, deux clients
(TUI + app Tauri/Vue). État actuel : **phase 0** — scaffold Tauri, docs, pas encore de
moteur.

## Où est quoi

| Fichier | Rôle |
|---|---|
| `docs/README.md` | index de la documentation |
| `docs/01-cahier-des-charges.md` | périmètre et exigences |
| `docs/02-prd.md` | personas, stories, métriques |
| `docs/03-spec.md` | IR, protocoles, outils, permissions, tokens, RPC |
| `docs/04-architecture.md` | crates, découpage, flux d'événements |
| `docs/05-dependances.md` | toute dépendance autorisée + licence |
| `docs/06-regles.md` | conventions, tests, définition de fini |
| `docs/07-ui-ux.md` | écrans, diff, approbations, raccourcis |
| `docs/08-securite.md` | modèle de confiance, jail, trust |
| `docs/09-roadmap.md` | phases et critères d'acceptation |

## Règles à ne pas casser

1. **MIT.** Aucun code GPL-3 (Lumo Code, Claurst, Zed/GPUI). Des idées, oui ; des fichiers,
   non.
2. **`proto` est le seul crate qui dépend de `genai`.** Pin 0.7, pas 0.8 alpha.
3. **`engine` ne connaît ni Tauri ni le terminal.** Il produit des événements, point.
4. **Toute nouvelle dépendance** passe par `docs/05-dependances.md` avant le `Cargo.toml`.
5. **Pas d'`unwrap()`** dans `engine`, `tools`, `store`, `daemon` hors tests.
6. **Rien du dépôt ne s'exécute** avant un trust explicite (hooks, config, plugins).
7. **Le préfixe du prompt est octet-stable.** On ajoute en queue, on compacte au milieu.

## Conventions de code

- Rust edition 2024, `clippy -D warnings`, `rustfmt` par défaut.
- Erreurs : `thiserror` dans les crates, `anyhow` seulement dans `cli`.
- Noms d'outils exposés au modèle en `snake_case`.
- Commits : `type(scope): impératif court` (`feat(engine): ajoute l'annulation de tour`).

## Erreurs fréquentes

À compléter au fur et à mesure. Voir aussi [`commands.md`](commands.md) pour les commandes
qui marchent réellement sur cette machine.

- `bun install` est lent au premier run (résolution + téléchargement). Ne pas relancer en
  parallèle, ça corrompt le lockfile.
- WebKitGTK exige `webkit2gtk-4.1` et `libsoup-3.0` : si `tauri dev` échoue au build,
  c'est la première chose à vérifier.
- Le dossier `/home/herold/Projects/tauri/` contient d'autres projets (`akooti/`) :
  ne jamais nettoyer ce dossier, seulement `aplix-code/`.
