#!/usr/bin/env sh
# Publishes SHA-256 checksums for the built installers (release).
set -eu
cd "$(dirname "$0")/.."
out="dist-checksums"
mkdir -p "$out"
found=0
for file in src-tauri/target/release/bundle/deb/*.deb \
            src-tauri/target/release/bundle/appimage/*.AppImage \
            src-tauri/target/release/bundle/dmg/*.dmg \
            src-tauri/target/release/bundle/msi/*.msi; do
  [ -f "$file" ] || continue
  sha256sum "$file" >> "$out/SHA256SUMS"
  found=$((found + 1))
done
if [ "$found" -eq 0 ]; then
  echo "aucun installeur trouvé : lancer d'abord 'bun run tauri build'" >&2
  exit 1
fi
sort -u "$out/SHA256SUMS" -o "$out/SHA256SUMS"
echo "$found installeur(s) — $out/SHA256SUMS"
