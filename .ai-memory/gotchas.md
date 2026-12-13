# Pièges et raccourcis connus

## Phase 1 — limites assumées

- **Réduction des sorties** : une seule troncature générique (tête + queue, seuil
  ~4 000 tokens) écrit le texte complet dans `~/.cache/aplix-code/out/<sha256>.txt` avec
  `[full output: …]`. Le modèle ne peut pas relire ce fichier (jail + pas de `recall`) :
  `recall` et les six réducteurs sont en phase 2.
- **Permissions projet** : `.aplix/permissions.json` est ignoré (pas de trust avant la
  phase 3). Seul `~/.config/aplix-code/permissions.json` s'applique.
- **Provider** : OpenAI-compatible uniquement, HTTP direct, `APLIX_API_KEY` en variable
  d'environnement (pas de trousseau, pas de `genai`).
- **TUI** : linéaire, `crossterm` seul (pas de `ratatui`, pas d'écran alterné). Saisie
  caractère par caractère en mode raw ; `Esc` annule le tour.
- **`bash`** : le classement est un filtre de premier niveau, pas une sandbox. `sh -c`,
  timeout 120 s. Les commandes composées non reconnues sont `Destructive`.
- **Pas de fichier de config** en phase 1 : flags CLI + variables d'environnement.

## Comportements à ne pas casser

- Sans TTY, une demande d'approbation est **refusée** (jamais acceptée silencieusement).
- En mode `plan`, une écriture est refusée sans même demander.
- `Confirm` (sudo, `rm -rf`, `git push --force`…) n'est jamais mémorisable, même en `yolo`.
- Le préfixe du prompt reste octet-stable : on ajoute en queue, on ne réécrit pas la tête.
- Les sessions sont append-only, `seq` strictement croissant.

## Tests

- Toujours isoler : `APLIX_DATA_DIR`, `APLIX_CACHE_DIR`, `APLIX_CONFIG_DIR` vers un
  `TempDir`, sinon les tests écrivent dans le vrai `$HOME`.
- `APLIX_MOCK_SCRIPT` = script JSON du provider `mock` (étapes texte + `tool_calls`).
- Aucun test ne dépend du réseau, du temps réel ou d'un vrai modèle.
