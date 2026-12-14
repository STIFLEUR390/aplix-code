# Documentation — Aplix Code

Point d'entrée de toute la documentation du projet. Chaque document est autonome, mais
ils se lisent dans cet ordre.

| # | Document | À quoi il sert |
|---|---|---|
| 01 | [Cahier des charges](01-cahier-des-charges.md) | Ce qu'on construit, pour qui, et ce qu'on ne construit pas. |
| 02 | [PRD](02-prd.md) | Personas, user stories, parcours, indicateurs de succès. |
| 03 | [Spécification technique](03-spec.md) | IR, protocoles, harness, outils, permissions, tokens, sessions. |
| 04 | [Architecture](04-architecture.md) | Crates, daemon, clients, flux d'événements, multi-projet. |
| 05 | [Dépendances et licences](05-dependances.md) | Chaque crate et chaque lib, sa version, sa licence, son risque. |
| 06 | [Règles d'ingénierie](06-regles.md) | Conventions, définition de « fini », ce qui est interdit. |
| 07 | [UI/UX](07-ui-ux.md) | Écrans, panneaux, review de diff, approbations, raccourcis. |
| 08 | [Sécurité](08-securite.md) | Modèle de confiance, jail de chemins, secrets, hooks. |
| 09 | [Roadmap](09-roadmap.md) | Les quatre phases, chacune utilisable, avec critères d'acceptation. |
| 10 | [Mesure des tokens](10-mesure-phase2.md) | Ce que les réducteurs économisent, mesuré hors réseau. |
| 11 | [Desktop et bridge MCP](11-mcp-desktop.md) | Prérequis, boucle de feedback et limites des tests GUI. |

## Décisions déjà prises (ne pas les rouvrir sans raison)

1. **MIT.** On n'intègre aucun code GPL-3 (Lumo Code, Claurst, Zed/GPUI). On reprend des
   *idées*, jamais des fichiers.
2. **Un moteur, plusieurs surfaces.** Le daemon est le produit ; la TUI et l'app Tauri sont
   des clients du même flux d'événements.
3. **`genai` comme transport.** On n'écrit pas les adaptateurs de protocole ; on les isole
   derrière `crates/proto` pour pouvoir changer d'avis.
4. **Tauri + Vue 3 + TypeScript** pour le desktop, CodeMirror 6 et xterm.js à l'intérieur.
5. **Pas de framework UI purement Rust** (CPUI, egui, iced, Dioxus) : aucun n'offre un
   éditeur de code et un terminal utilisables aujourd'hui.

## Conventions

- Documents en français, identifiants et code en anglais.
- Toute nouvelle dépendance passe par `05-dependances.md` avant d'entrer dans un `Cargo.toml`.
- Toute décision d'architecture se note dans ce dossier, pas seulement dans une PR.
