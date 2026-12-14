# 08 — Sécurité

## 1. Modèle de confiance

| Élément | Confiance |
|---|---|
| L'utilisateur | fiable, c'est l'autorité finale |
| Le modèle | **non fiable** (il peut halluciner, être manipulé) |
| La sortie des outils | **non fiable** (contient du contenu arbitraire) |
| Les fichiers du dépôt | **non fiables** (un dépôt cloné peut être piégé) |
| Le réseau | **non fiable**, sauf TLS vérifié |
| Le binaire installé | fiable après vérification de signature (§7) |

Conséquence : aucun contenu non fiable ne déclenche une action sans passer par la
politique de permission et, pour les cas risqués, par l'utilisateur.

## 2. Menaces principales

| Menace | Contre-mesure |
|---|---|
| Injection de prompt via un fichier ou une sortie de commande | contenu traité comme donnée ; les outils qui « partagent » du contenu demandent une approbation |
| Écriture hors du workspace (`..`, symlink, chemin absolu) | jail de chemins (§3) |
| Effacement massif (`rm -rf`, `git reset --hard`) | classe `Destructive`, confirmation même en `yolo` |
| Exfiltration de secrets (`.env`, clés SSH) | règles `deny` par défaut + lecture hors dépôt interdite |
| Exécution de code du dépôt à l'ouverture | trust explicite avant hooks/config/plugins (§5) |
| Fuite de clé API dans un log ou une session | secrets en trousseau, redaction à l'écriture |
| Client local malveillant sur la socket du daemon | socket 0600 + token de session (§6) |
| Mise à jour substituée | signatures et checksums (§7) |

## 3. Jail de chemins

Algorithme obligatoire pour **toute** opération fichier :

```
1. résoudre le workspace en chemin absolu canonique (symlinks inclus)
2. si le chemin fourni est absolu → le rejeter d'emblée
3. joindre au workspace
4. canonicaliser le résultat (résout les symlinks)
5. vérifier que le résultat est égal au workspace ou commence par workspace + "/"
   (comparaison de composants, pas de préfixe de chaîne)
6. rejeter les composants `.git` en écriture, sauf action explicite de l'utilisateur
7. re-vérifier après création si le fichier n'existait pas (TOCTOU)
```

Tests obligatoires : `../x`, `/etc/passwd`, `sub/../../x`, symlink vers l'extérieur,
nom avec séparateur Windows, casse sur macOS, chemin UNC.

Le jail s'applique aussi aux **outils MCP** qui touchent des fichiers.

## 4. Commandes

- Une commande est `Destructive` si elle n'est pas dans l'allowlist de lecture
  (`ls`, `cat`, `rg`, `git status`, `git diff`, `cargo test`…).
- Une commande composée (`|`, `&&`, `;`, `$()`, backticks) est analysée **au premier
  segment**, et tout segment non reconnu rend l'ensemble destructeur.
- Les redirections d'écriture (`>`, `>>`, `tee`) rendent la commande destructrice.
- Les motifs `deny` de l'utilisateur s'appliquent à la commande **normalisée** (espaces
  multiples réduits, quotes retirés) — c'est un filtre, pas une garantie.
- `sudo`, `su`, `curl | sh` : toujours `Confirm`, jamais mémorisable.
- Timeout par défaut : 120 s, tuable ; sortie plafonnée puis réduite.

**Ce qu'on ne prétend pas** : ce n'est pas une sandbox. Un agent qui lance `bash` peut
faire ce que l'utilisateur peut faire. La sandbox réelle (conteneur, bwrap, seatbelt) est
un chantier de phase 4, hors périmètre v1.

## 5. Trust d'un projet

Au premier lancement dans un dépôt inconnu, l'app calcule une empreinte des éléments
exécutables :

- `.aplix/permissions.json`, hooks, scripts de plugin, config MCP.

Rien de ces éléments n'est actif avant un `trust` explicite. Le trust est stocké par
empreinte de dépôt, pas par chemin : un dépôt déplacé redemande.

C'est exactement la faille de CVE-2026-19590 (Codex Desktop exécutait le git hook d'un
dépôt piégé à l'ouverture) : le moment où on ajoute une GUI est le moment où ouvrir un
dossier devient exécuter du code.

## 6. Daemon et IPC

- Socket Unix `0600` dans le répertoire utilisateur, jamais TCP.
- Chaque client s'authentifie avec un token de session tiré au démarrage du daemon et
  écrit dans un fichier `0600`.
- Une méthode RPC vérifie que la session demandée appartient bien au même utilisateur et
  au même workspace.
- `approval.respond` n'est accepté que depuis un client **attaché** à la session (lease).
- Rate limit par fenêtre glissante : 30 prompts/min par session, 20 créations/min,
  10 worktrees/min ; au-delà, erreur JSON-RPC `429`.

## 7. Distribution

- Binaires compilés en CI reproductible, checksum SHA-256 publié.
- Signature Minisign (ou équivalent) des artefacts ; l'installeur vérifie avant de poser
  le binaire.
- Pas d'auto-update silencieux : l'utilisateur voit la version et confirme.
- Les releases publient les sources correspondantes (le MIT l'exige de toute façon pour
  les dépendances Apache-2.0 redistribuées).

## 8. Journalisation

- Logs locaux uniquement, rotation par taille.
- Redaction systématique : clés (`sk-…`, `ghp_…`), tokens, en-têtes `Authorization`.
- Une session ne contient jamais de secret : le contenu d'un `.env` lu est remplacé ou
  refusé par une règle `deny` par défaut.
- Aucune télémétrie par défaut ; si un jour il y en a, elle est opt-in, documentée, et
  n'envoie jamais de contenu de code.

## 9. Réponse à incident

1. Révocation immédiate d'une version compromise (tag retiré, avis publié).
2. `GHSA` sur le dépôt, avec versions affectées et correctif.
3. Si des secrets ont pu fuiter : demander la rotation, pas seulement patcher.
4. Post-mortem dans `docs/`, pas dans un fil de discussion.
