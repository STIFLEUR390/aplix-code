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

## Phase 2 — limites et invariants

- **Réducteurs** : seuil 16 000 caractères (~4 000 tokens). En dessous, sortie intacte.
  Un filtre qui ne garde rien retombe sur la troncature générique : une erreur ne disparaît
  jamais. `recall` ne lit que `$APLIX_CACHE_DIR/out/`.
- **Harnesses non natifs** (`xml`, `fenced`) : `Request.tools` est vide, la liste des outils
  est dans le prompt système, les résultats reviennent en message user `<tool_result>`.
- **Compaction** : déterministe, sans appel modèle. Garde les 2 premiers tours, remplace le
  milieu, conserve les 6 derniers. Seuil par défaut 85 % de 128 k tokens.
- **Cache** : `prompt_cache_key` uniquement pour OpenAI/Responses, `cache_control` explicite
  uniquement pour Anthropic (OpenAI rejette parfois un breakpoint inutile).
- **Mesure** : `APLIX_NO_REDUCE=1` et `APLIX_NO_CACHE=1` sont réservés au benchmark ;
  `APLIX_ESTIMATE_TOKENS=1` remplace l'usage par la taille réelle de la requête.
- **Fixtures** : format `{"protocol":"…","steps":[[events…]]}` ; une fixture est neutre au
  protocole (événements IR), pas une capture wire. Les fichiers `recorded-*.json` sont des
  captures réelles (gateway local) pour OpenAI, Anthropic et Responses.
- **Stop reason ≠ fin de tour** : OpenAI Responses renvoie `completed` avec un function
  call. La boucle exécute dès que `calls` n'est pas vide, jamais sur la seule valeur du
  stop reason (régression testée).
- **Gemini** : le gateway local n'expose pas `/v1beta`, l'appel échoue proprement en 404.
  Le mapping Gemini reste couvert par la fixture synthétique.
