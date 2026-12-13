# 02 — PRD (Product Requirements Document)

## 1. Positionnement

> L'agent de code qui tient dans un binaire, parle à tous les modèles, et te montre ce
> qu'il a changé avant de le faire.

Trois promesses, dans cet ordre : **léger**, **agnostique**, **sous contrôle**.

## 2. Personas

### P1 — Sam, développeur solo (persona principal)

- Travaille sur 3 dépôts, souvent en SSH sur un serveur.
- A des clés OpenAI et Anthropic, parfois un Ollama local.
- Veut un binaire, pas `npm i -g` avec 400 paquets.
- **Douleur** : les agents actuels sont lents au démarrage et ne marchent pas hors ligne.

### P2 — Nora, lead technique

- Veut que les agents de son équipe se comportent pareil et soient scriptables en CI.
- **Douleur** : impossible de reproduire un run, de relire une session, ou de garantir
  qu'un agent n'a pas touché `.env`.

### P3 — Yanis, utilisateur desktop

- Ouvre 4 projets en parallèle, veut voir les diffs côte à côte et approuver au clic.
- **Douleur** : les apps agent sont des fenêtres de chat avec un terminal caché.

## 3. Jobs to be done

1. « Quand j'ouvre un projet inconnu, je veux qu'il comprenne la structure avant d'éditer. »
2. « Quand l'agent veut modifier dix fichiers, je veux voir les dix avant, pas après. »
3. « Quand je change de modèle, je ne veux pas changer d'outil. »
4. « Quand je reprends demain, je veux retrouver la session exacte. »
5. « Quand je suis en CI, je veux un run non interactif et un code de sortie fiable. »

## 4. User stories (priorisées MoSCoW)

| ID | Story | Priorité | Critère d'acceptation |
|---|---|---|---|
| US-01 | En CLI, je lance `aplix` dans un projet et il démarre immédiatement. | Must | Démarrage < 100 ms, pas de prompt de configuration si une clé existe. |
| US-02 | Je lui donne une tâche, il lit les fichiers pertinents et propose un changement. | Must | Il montre le diff avant d'écrire. |
| US-03 | J'approuve, refuse ou modifie un changement fichier par fichier. | Must | Refus = aucun octet écrit. |
| US-04 | Je réponds « toujours autoriser » pour un outil le temps de la session. | Must | Persisté en session, pas dans le projet. |
| US-05 | Je lance la même tâche avec Anthropic puis OpenAI sans changer de config. | Must | Seul `--provider`/`--model` change. |
| US-06 | Je reprends une session avec `--continue` / `--resume`. | Must | Historique complet reconstruit, y compris appels d'outils. |
| US-07 | En CI, j'utilise `-p` avec une sortie JSON. | Must | Code de sortie 0 si la tâche finit, non nul sinon. |
| US-08 | Un modèle local sans function calling fonctionne quand même. | Should | Le harness émet le format texte, l'agent parse. |
| US-09 | Je vois ce que l'agent a fait dans un projet, dans l'app desktop. | Should | Onglets chat / éditeur / diff / terminal. |
| US-10 | J'ouvre deux projets en parallèle, chaque agent est isolé. | Should | Aucune écriture croisée, sessions séparées. |
| US-11 | L'agent lance deux commandes indépendantes en parallèle. | Should | Appels d'outils parallèles, résultats ordonnés. |
| US-12 | J'annule une génération en cours. | Should | Annulation < 200 ms, session cohérente. |
| US-13 | Je branche un serveur MCP. | Could (phase 3) | Tools exposés au modèle, read-only par défaut. |
| US-14 | Je relis une session et je vérifie que rien n'a été altéré. | Could (phase 3) | Hash chaîné optionnel, vérification locale. |

## 5. Parcours

### 5.1 Première utilisation

```
$ aplix
no provider configured.
  1. OpenAI (OPENAI_API_KEY)
  2. Anthropic (ANTHROPIC_API_KEY)
  3. Local (Ollama / LM Studio)
  4. Custom endpoint
> 2
✓ claude-… ready · cwd ~/src/payments
```
Aucune étape n'écrit dans le dépôt. Config dans `~/.config/aplix-code/`.

### 5.2 Tâche avec approbations

```
> corrige la race dans le worker de facturation

● read  src/worker.rs
● read  src/billing.rs
● edit  src/worker.rs  (+12 −4)
  ┌─────│ 41   let invoice = fetch(id).await?
  │ 42 − let total = invoice.lines.iter().map(|l| l.amount).sum();
  │ 42 + let total: i64 = invoice.lines.iter().map(|l| l.amount).sum();
  └─ approve? [y/N/a/d]
```

### 5.3 Desktop, deux projets

Une fenêtre = un projet, chacun avec son état agent. Le panneau d'approbations est
global à la fenêtre ; la barre latérale liste uniquement les sessions du projet.

## 6. Indicateurs de succès

| Indicateur | Cible |
|---|---|
| Temps jusqu'au premier token (p50) | < 1,5 s |
| Taux de tâches terminées sans intervention manuelle | > 60 % sur un jeu de 20 tâches internes |
| Tokens d'entrée par tâche résolue | 30 % de moins qu'un harness naïf équivalent |
| Taux de hit du cache de prompt | > 70 % des tokens d'entrée |
| Nombre d'approbations par tâche | < 4 en moyenne |
| Panics / crash sur 100 sessions | 0 |

## 7. Non-objectifs produit

- Pas un IDE, pas un hôte de plugins.
- Pas de mode « équipe » avec permissions serveur.
- Pas de génération d'images, de vidéo ou de voix.
- Pas d'abonnement, pas de crédits.
