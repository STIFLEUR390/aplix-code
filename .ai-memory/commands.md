# Commandes utiles

Vérifiées sur la machine de développement (Fedora, Linux x86_64, décembre 2026).

## Ce qui est installé

| Outil | Version constatée |
|---|---|
| `bun` | 1.4.5 |
| `node` | 26.x |
| `rustc` / `cargo` | 1.100.0 |
| `tauri-cli` (`cargo-tauri`) | 2.13.1 |
| `webkit2gtk-4.1` | 2.54.3 |
| `libsoup-3.0` | 3.8.1 |
| `gh` | connecté (`STIFLEUR390`) |

## Frontend

```sh
bun install            # une seule fois (ou après changement de package.json)
bun run dev            # Vite seul, sans Tauri
bun run build          # vue-tsc + vite build
bun run tauri dev      # app desktop en dev
bun run tauri build    # bundle (linux: .deb / appimage selon config)
```

## Rust

```sh
cargo check --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --all
cargo nextest run --workspace   # si installé, sinon cargo test
```

## Git / GitHub

```sh
git status
git add -A && git commit -m "type(scope): message"
git push
gh repo view --web
gh repo edit --description "..." --add-topic rust --add-topic tauri
```

## Pièges connus

- `cargo tauri` est disponible, `tauri` non : utiliser `bun run tauri …` ou `cargo tauri …`.
- `phpstan` est cassé sur cette machine (erreur PHAR) — sans rapport avec ce projet, mais
  documenté globalement.
- Ne pas lancer deux `bun install` en parallèle sur le même projet.
