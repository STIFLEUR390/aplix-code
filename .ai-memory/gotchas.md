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

## Phase 3 — daemon, leases, trust

- **Un seul pilote par session** : `session.attach` prend le lease ; les autres clients
  reçoivent les événements mais toute écriture RPC (`prompt`, `cancel`,
  `approval.respond`) répond `403`. `takeover: true` transfère le lease.
- **Déconnexion** : libère le lease, ne coupe pas le tour en cours (il continue dans la
  tâche de session). `session.cancel` est la seule annulation.
- **Socket et token** en `0600` ; le client lit `<socket>.token` et envoie `auth` en
  premier. Aucun TCP.
- **Trust** : empreinte du contenu (`.aplix/permissions.json`, `.aplix/hooks|plugins`,
  `.git/hooks` hors `.sample`). Modifier un de ces fichiers invalide le trust. Tant que le
  dépôt n'est pas approuvé, ses règles sont ignorées (warning explicite).
- **Hash chaîné** : chaque ligne porte `prev` + `hash` (`APLIX_NO_CHAIN=1` pour désactiver).
  `aplix verify --all` distingue `ok`, `cassé` (précisément le seq) et `sans` (session
  antérieure sans chaîne).
- **Worktrees** : branche `aplix/<session-id>`, dossier
  `$APLIX_DATA_DIR/worktrees/<session-id>`; l'id est validé (pas de `../`).
- `aplix attach` sans `--session` reprend la dernière session, ou en crée une pour le
  dossier courant.

## Phase 3 (suite) — CLI via daemon, config, limites

- **Tout passe par le daemon** : `aplix` / `aplix -p` tentent la socket puis démarrent un
  daemon in-process et s'y connectent. Une socket périmée est supprimée par `serve`.
  Conséquence : `APLIX_MOCK_SCRIPT` doit être présent *au démarrage du daemon* (dans le
  même processus pour `-p`, donc l'env du CLI suffit).
- **Rate limit** : 30 `session.prompt`/min par session, 20 `session.create`/min,
  10 `worktree.create`/min → erreur JSON-RPC `429`.
- **Config persistée** : `config.set` écrit provider/model/base_url/mode dans
  `config.json` ; une session dont les paramètres sont omis prend ces valeurs.
- **`session.list {cwd}`** ajoute les sessions disque du projet (`live: false`) ; sans
  `cwd`, seules les sessions vivantes sont listées.
- `session.create` refuse de reprendre une session déjà vivante (deux writers = fichiers
  corrompus) : utiliser `session.attach`.

## Phase 4 — desktop, review, sidecar

- **Review mode** : `session.create {review: true}` (défaut de l'app). `write`/`edit`
  poussent un `ProposedChange` au lieu d'écrire ; `review.accept` applique (jail revérifié),
  `review.reject` jette. Accepter un fichier n'écrit que lui.
- **Événements tagués** : une connexion peut observer plusieurs sessions ; chaque
  notification porte `{session, event}`. Toujours filtrer côté client, sinon les tours de
  deux sessions se mélangent.
- **Sidecar** : `tauri build` exige `src-tauri/binaries/aplix-<target-triple>` (script
  `scripts/build-sidecar.sh`). En dev, le backend cherche `APLIX_BIN`, puis
  `target/debug/aplix` / `target/release/aplix`, puis à côté de l'exécutable.
- **Deux daemons** : `serve` refuse une socket déjà écoutée (`AddrInUse`) au lieu de la
  supprimer ; une socket périmée est nettoyée au démarrage suivant.
- **UI navigateur** : `src/lib/api.ts` bascule sur `mock.ts` si `__TAURI_INTERNALS__` est
  absent ; c'est ce mode qui sert aux vérifications visuelles (screenshots) sans webview.
- **PTY** : shell `$SHELL -l` dans le workspace, sortie en `Uint8Array` vers xterm ;
  les commandes `bash` de l'agent sont miroirées en jaune dans le terminal, pas exécutées
  dedans.

## Phase 4 (suite) — MCP desktop

- **Bridge dev-only** : feature `dev-tools` + `cfg(debug_assertions)` ; un
  `compile_error!` refuse la feature en release. Ne jamais la passer à `tauri build`.
- **Capabilities** : `mcp-bridge:default` doit être dans `src-tauri/capabilities/default.json`
  (`windows: ["main", "project-*"]`), sinon les scripts MCP injectés échouent en
  « script_result not allowed » et les outils expirent à 2 s.
- **Port** : `127.0.0.1:9223` uniquement (le défaut du plugin est `0.0.0.0`).
- **Vite** : `server.host = "127.0.0.1"` (sinon Vite peut n'écouter que `::1` et la webview
  reste blanche). `devUrl = http://127.0.0.1:1420`.
- **Scénario** : en mode `ask`, il faut d'abord « Autoriser » l'outil, ensuite seulement le
  diff apparaît et « Accepter » écrit le fichier. `wait_for` sur un texte répété peut
  matcher la carte d'approbation : viser « 1 fichier » ou « Aucun changement en attente. ».
- **`ipc_monitor`** exige `withGlobalTauri: true` ; non activé volontairement. Vérifier via
  `read_logs`, le DOM et le JSONL de session.
- Le bridge laisse un daemon `aplix serve` par run d'app : nettoyer avec `pkill -x aplix`
  (pas `pkill -f`, qui tue le shell courant).
