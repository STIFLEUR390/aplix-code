# 06 — Règles d'ingénierie

## 1. Principe directeur

Le changement le plus petit qui résout **tout** le problème. Pas d'abstraction « pour plus
tard », pas d'option que personne n'a demandée, pas de couche qui ne fait que renommer.

Une ligne de code écrite est une ligne à maintenir, à tester et à expliquer. On préfère
supprimer.

## 2. Avant d'écrire

1. Lire le code touché et la spec correspondante (`docs/03-spec.md`).
2. Lister ce que le changement atteint : appelants, tests, fixtures, config, exports.
3. Identifier ce qu'il peut casser : données détruites, appelants cassés, utilisateurs
   exposés.
4. Se demander : est-ce que ça doit exister ? Si la réponse est non, ne pas coder.

## 3. Choix d'implémentation, dans l'ordre

1. Est-ce que ça doit exister ? (Si non : rien.)
2. Est-ce déjà dans le projet (helper, type, pattern) ? Le réutiliser.
3. Est-ce dans la bibliothèque standard ou dans une dépendance déjà présente ? L'utiliser.
4. Est-ce une ligne évidente ? L'écrire.
5. Sinon, le minimum de code qui marche.

Interdit sans justification écrite dans la PR :

- ajouter une dépendance pour gagner quelques lignes ;
- créer un trait avec une seule implémentation ;
- généraliser un type avant qu'un second cas existe ;
- réécrire un module voisin « en passant ».

## 4. Style et conventions

- Édition **2024**, `rustfmt` par défaut, `clippy -D warnings` en CI.
- Erreurs : `thiserror` aux frontières (lib), `anyhow` uniquement dans `cli`.
- **`unwrap()` interdit** dans le code runtime de `engine`, `tools`, `store` et `daemon`.
  Autorisé dans les tests. Un `expect()` doit dire ce qui est impossible et pourquoi.
- Pas de `panic!` hors cas `unreachable` documenté.
- Noms d'outils en `snake_case` (`read`, `fs_edit`), comme ce que voit le modèle.
- Les fichiers de l'IR (`Block`, `Turn`) ne portent aucune logique de transport.
- Un commentaire explique **pourquoi**, jamais **quoi**.

## 5. Frontières de confiance (non négociable)

- Toute entrée venant du modèle, de la sortie d'un outil, d'un fichier du dépôt ou du
  réseau est **non fiable**. On valide avant d'agir.
- Un chemin est normalisé puis vérifié comme descendant du workspace, **symlinks
  résolus**. Pas de comparaison de chaînes naïves.
- Rien du dépôt ne s'exécute avant un trust explicite : hooks, config de plugin, scripts.
  (Leçon de CVE-2026-19590 : ouvrir un dépôt piégé exécutait un git hook.)
- Les secrets passent par le trousseau OS. Aucune clé dans un fichier du projet, aucune
  clé dans un log, aucune clé dans une session.

## 6. Tests

| Ce qui est testé | Comment |
|---|---|
| Protocoles | fixtures enregistrées, rejouées sans réseau |
| Réducteurs | golden files (entrée réelle → sortie attendue) |
| Permissions | table exhaustive mode × effet × règle |
| Jail de chemins | `..`, symlink, chemin absolu, casse Windows |
| Boucle agent | provider `mock` scripté |

- Une logique non triviale (branche, boucle, parseur, argent, sécurité) arrive avec son
  test.
- Un bug corrigé arrive avec le test qui échouait.
- Pas de test qui dépend du réseau, du temps réel ou d'un modèle.
- `cargo nextest run` avant chaque commit sur un crate touché.

## 7. Git

- Branches : `feat/…`, `fix/…`, `docs/…`, `chore/…`.
- Commits : `type(scope): impératif court`, corps si le pourquoi n'est pas évident.
- Un commit = un changement cohérent qui compile.
- Pas de commit de `Cargo.lock` sans changement de dépendance.
- La PR décrit : problem, approche, ce qui n'est pas fait.

## 8. Définition de « fini »

Un changement est fini quand :

1. il fait ce que la spec dit, pas plus ;
2. il compile sans warning ;
3. les tests passent, y compris ceux du crate voisin ;
4. les docs du dossier `docs/` sont à jour si le comportement change ;
5. une dépendance ajoutée est dans `05-dependances.md` ;
6. une limite connue est écrite en commentaire : `shortcut: <limite>, <quand corriger>`.

## 9. Décisions et documentation

- Toute décision d'architecture se note dans `docs/`, avec la date et l'alternative
  écartée. On ne « discute dans la PR » une décision structurante.
- `.ai-memory/` garde les pièges, les commandes et les erreurs déjà rencontrées. Si une
  erreur est documentée, on applique sa solution avant d'improviser.
- Un document faux est plus coûteux qu'un document absent : on met à jour ou on supprime.
