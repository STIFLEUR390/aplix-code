# 10 — Mesure phase 2 : tokens d'entrée

Mesure du 2026-12-14. Même workspace, mêmes tâches, deux configurations :

- **phase 1 (avant)** : `APLIX_NO_REDUCE=1 APLIX_NO_CACHE=1` (sorties brutes, pas de cache).
- **phase 2 (après)** : six réducteurs, cache de préfixe, compaction par défaut.

## Mesure déterministe (hors réseau)

Mêmes 10 actions scriptées, provider `mock` avec `APLIX_ESTIMATE_TOKENS=1` : l'usage
remplacé par la taille réelle de la requête. Seuls les réducteurs changent.

| # | Action | tokens in (avant) | tokens in (après) |
|---|---|---:|---:|
| 1 | lis le fichier src/big.rs | 22121 | 5262 |
| 2 | affiche le contenu de src/big.rs | 22134 | 5268 |
| 3 | lance `cargo test` | 7735 | 1428 |
| 4 | lance `cargo build` | 1244 | 1244 |
| 5 | cherche `fn test_` | 2788 | 2788 |
| 6 | lance `git diff` | 7363 | 5258 |
| 7 | lance `git status` | 1355 | 1355 |
| 8 | liste src | 1222 | 1222 |
| 9 | lis README.md | 1228 | 1228 |
| 10 | affiche le contenu de src/tests.rs | 22564 | 5269 |

**Total** : 89754 → 30322 tokens d'entrée, soit **66.2 %** de baisse.

> La tâche 3 passe de 1362 à 1428 tokens : le réducteur `Test` garde désormais le message
> de panique et les valeurs `left`/`right`, qui étaient masqués (voir `reduce.rs`).

## Mesure live (vrai provider)

Provider `openai` sur un endpoint local OpenAI-compatible, modèle
`opencode-go/mimo-v2.6-flash`, 10 tâches naturelles. Le modèle
choisit librement ses outils : la variance porte surtout sur le nombre d'étapes.

| # | Tâche | tokens in (avant) | tokens in (après) | cached (après) |
|---|---|---:|---:|---:|
| 1 | liste les fichiers du projet | 2040 | 1995 | 1792 |
| 2 | cherche toutes les occurrences de `fn test_` et donne leur nombre | 8604 | 8653 | 5632 |
| 3 | lis le fichier src/big.rs et dis combien de fonctions il contient | 34057 | 14884 | 8768 |
| 4 | lance `cargo test` et donne le nombre exact de tests en échec | 12076 | 8260 | 7104 |
| 5 | lance `cargo build` et résume les avertissements du compilateur | 200854 | 65243 | 31296 |
| 6 | lance `git status` et dis quels fichiers ont changé | 2127 | 2117 | 1856 |
| 7 | lance `git diff` et résume les modifications | 9754 | 7074 | 1856 |
| 8 | lance `seq 1 30000` et donne la dernière ligne | 1988 | 89668 | 68800 |
| 9 | cherche les TODO du projet et liste-les | 62748 | 19642 | 4864 |
| 10 | lis README.md et résume-le en une phrase | 1975 | 1968 | 1856 |

**Total** : 336223 → 219504 tokens d'entrée (34.7 %), 133824 tokens servis par le cache.

> Un modèle qui choisit librement ses outils introduit de la variance (tâche 8 : le refus
> de permission change le nombre d'étapes). La mesure déterministe isole l'effet des
> réducteurs ; le cache est visible dans `usage.cached`.

