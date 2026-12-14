# 11 — Tests desktop via MCP (dev uniquement)

L'app Tauri est pilotable par un agent (screenshots, DOM, clics, saisie, logs,
multi-fenêtres) via `mcp-server-tauri`. C'est un **outil de vérification**, jamais une
preuve de correction, et il n'existe que dans les builds de développement.

## Pourquoi pas de plugin « officiel » ailleurs

- **Sidecar** : `tauri-plugin-shell` est officiel mais sert à exposer `spawn` au webview.
  Le backend lance le sidecar en Rust (`std::process`), donc le plugin n'apporte rien et
  élargirait la surface. `bundle.externalBin` + `scripts/build-sidecar.sh` font le bundling.
- **PTY** : aucun plugin officiel. `tauri-plugin-pty` (communautaire) déplacerait le shell
  dans le frontend ; le PTY reste en Rust (`portable-pty`).
- **MCP** : `tauri-plugin-mcp-bridge` + `@hypothesi/tauri-mcp-server` (MIT), dev only.

## Prérequis (Linux)

```sh
node --version            # 20+
cargo install tauri-driver --locked
WebKitWebDriver --version # paquet webkit2gtk4.1 / webkitgtk-webdriver
bun install               # @hypothesi/tauri-mcp-server + cli en devDependencies
```

Vérifié le 2026-12-14 : `tauri-driver 2.2.0`, `/usr/bin/WebKitWebDriver`, Node 26.

## Activer le bridge (dev seulement)

```sh
cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools
bun run tauri:dev:mcp     # équivaut à `tauri dev --features dev-tools`
```

Le plugin écoute sur `127.0.0.1:9223` (jamais `0.0.0.0`). La capability
`mcp-bridge:default` est nécessaire pour que les scripts injectés renvoient leur résultat ;
elle est déclarée dans `src-tauri/capabilities/default.json` et ne sert à rien sans plugin.

Garde-fous, vérifiés par `scripts/check-release-guards.sh` et en CI :

- `#[cfg(all(feature = "dev-tools", debug_assertions))]` autour de l'enregistrement ;
- `compile_error!` si la feature est demandée en release ;
- `bind_address("127.0.0.1")` ;
- contrôle `strings` sur un binaire release s'il existe.

## Configurer le serveur MCP dans le client agent

`opencode.json` déclare le serveur `tauri` **désactivé** :

```json
{"mcp": {"tauri": {"type": "local", "command": ["npx", "-y", "@hypothesi/tauri-mcp-server"], "enabled": false}}}
```

Pourquoi désactivé : le contrôle est une surface d'exécution de code, et le dépôt
`aplix-code` est lui-même piloté par un agent — on évite l'auto-pilotage accidentel.
Pour une session d'UI uniquement, passer `"enabled": true` (ou utiliser un profil dédié),
puis redémarrer le client. Équivalents : `npx -y @a1st/aix add mcp tauri --command 'npx @hypothesi/tauri-mcp-server' --target opencode`.

## Scénario smoke

```sh
./scripts/build-sidecar.sh
cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools
scripts/e2e-desktop.sh              # prompt → approbation → diff → acceptation → preuves
scripts/e2e-desktop.sh --negative   # prouve qu'un sélecteur cassé échoue proprement
scripts/e2e-desktop.sh --no-window  # sans le contrôle multi-fenêtres
```

Le script utilise le provider `mock` (aucun réseau, aucune clé), vérifie que le fichier
n'existe pas avant l'acceptation, puis son contenu exact, l'absence d'erreur console, le
JSONL de session côté daemon, et ouvre une seconde fenêtre (`open_project`) pour vérifier
`manage_window`. Preuves : `artifacts/e2e/<timestamp>/` (screenshot, DOM, logs, app.log).
Exécuté deux fois de suite avec succès le 2026-12-14.

## Boucle de feedback pendant le développement UI

```sh
bun run dev &            # UI seule, pont navigateur factice (src/lib/mock.ts)
scripts/ui-check.sh      # screenshot + DOM + logs de l'app Tauri qui tourne
```

`ui-check.sh` échoue si la console contient une erreur. Pour les IPC, `ipc_monitor`
exigerait `withGlobalTauri: true` ; nous ne l'activons pas dans l'app (surface inutile), la
vérification se fait par `read_logs`, le DOM et le JSONL de session côté daemon.

## CI

- `.github/workflows/ci.yml` : fmt, clippy, nextest, build front, `cargo check` desktop,
  garde-fous release.
- `.github/workflows/desktop-smoke.yml` : manuel, self-hosted (Xvfb + WebKitWebDriver),
  lance le scénario et publie `artifacts/e2e/`.
