# 07 — UI/UX

## 1. Principe

**Le diff est l'écran principal, le chat est la télécommande.** L'utilisateur ne regarde
pas des bulles : il regarde ce qui change dans son code, et il décide.

Trois règles qui en découlent :

1. Aucun changement de fichier n'est appliqué sans être visible avant.
2. Toute action risquée a une **prévisualisation**, pas une question vague.
3. Le chat ne prend jamais plus de place que le code quand il y a du code à voir.

## 2. Fenêtre principale (desktop)

Une fenêtre = un projet.

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ▾ aplix-code · ~/src/payments          ⌘K  ● claude-sonnet · auto-edit   │
├───────────┬──────────────────────────────────────────────────────────────┤
│ SESSIONS  │  ┌ chat ─────────────────────┐ ┌ diff / editor ───────────┐ │
│           │  │ > corrige la race          │ │ src/worker.rs      12/12 │ │
│ ● auj.    │  │                            │ │ ─────────────────────────│ │
│   14:02   │  │ ● read  src/worker.rs      │ │ 41   let invoice = ...   │ │
│   fix race│  │ ● read  src/billing.rs     │ │ 42 − sum()               │ │
│           │  │ ● edit  src/worker.rs      │ │ 42 + sum::<i64>()        │ │
│ ● hier    │  │   +12 −4   [voir]          │ │                          │ │
│   18:31   │  │                            │ │ [Accepter] [Rejeter]     │ │
│   refacto │  │ ▍                          │ │ [Commenter]              │ │
│           │  └────────────────────────────┘ └──────────────────────────┘ │
├───────────┴──────────────────────────────────────────────────────────────┤
│ terminal · zsh · ~/src/payments                              ▁▂▃ 2 jobs │
│ $ cargo test                                                        │
└──────────────────────────────────────────────────────────────────────────┘
```

- Colonne gauche : sessions du projet uniquement (jamais d'un autre projet).
- Centre : chat + outils, en colonne étroite, repliable.
- Droite : éditeur ou diff, **prioritaire** en largeur.
- Bas : terminal persistant, partagé entre l'humain et l'agent.
- Barre haute : projet, palette (`⌘K`), provider/modèle, mode de permission.

## 3. Review de diff

- Un fichier par bloc, repliable ; compteur `+n −m` ; navigation `J`/`K`.
- Hunks avec 3 lignes de contexte, coloration sémantique par langage.
- Actions par fichier : **Accepter**, **Rejeter**, **Commenter**.
- Rejeter ne laisse aucun octet sur disque ; Commenter renvoie le texte à l'agent dans le
  tour suivant (pas un nouveau tour facturé si la génération est en cours).
- Bandeau récapitulatif : « 3 fichiers, +48 −12 » avec Accepter tout / Rejeter tout.
- Après acceptation, le fichier est marqué « appliqué » et reste consultable.

## 4. Approbations

Une demande d'approbation n'est **jamais** une modale bloquante qui cache le code. C'est
une carte dans le fil, avec le détail déplié par défaut.

| Type | Prévisualisation |
|---|---|
| écriture fichier | le diff complet |
| commande | la commande exacte, le cwd, ce qu'elle touche si connu |
| commande destructrice | la commande, la raison du classement, la cible (`rm -rf build/`) |
| réseau | l'URL, la méthode, les octets sortants |
| hors dépôt | le chemin résolu + « en dehors de ~/src/payments » |

Réponses : `y` accepter · `n` refuser · `a` toujours pour cet outil (session) ·
`d` détail · `Esc` annuler le tour. Le refus est toujours possible, y compris en `yolo`
pour les commandes classées destructrices.

## 5. États

| État | Rendu |
|---|---|
| vide | raccourcis + « décrivez une tâche » ; pas de faux exemple pré-rempli |
| streaming | curseur, tokens en flux, annulation visible |
| outil en cours | nom, args résumés, durée après 1 s |
| approbation en attente | carte + badge dans la barre de titre |
| erreur provider | message exact, bouton « réessayer », aucun retry silencieux |
| hors ligne | bandeau discret, providers locaux restent actifs |
| contexte compacté | marqueur dans le fil : « historique résumé (12 tours) » |

## 6. Multi-projet

- Un projet par fenêtre (état agent isolé). Pas d'onglets inter-projets dans une même
  fenêtre : ça invite aux erreurs de contexte.
- Le menu de l'app liste les projets récents et permet « Nouvelle fenêtre ».
- Les agents parallèles sur un même dépôt s'affichent comme des sessions sœurs, avec la
  mention du worktree.
- Fermer une fenêtre demande confirmation seulement si un tour est en cours.

## 7. Raccourcis

| Touche | Action |
|---|---|
| `⌘K` / `Ctrl+K` | palette de commandes |
| `⌘↵` | envoyer |
| `Esc` | annuler la génération |
| `⌘P` | fichier |
| `⌘⇧F` | recherche dans le projet |
| `J` / `K` | fichier suivant/précédent dans le diff |
| `⌘⇧D` | basculer chat/diff |
| `⌘\`` | terminal |
| `⌘⇧Y` | mode yolo (confirmation) |
| `F1` | aide des raccourcis |

## 8. Design system (minimal)

- Deux thèmes : sombre (défaut) et clair. Pas de thème « amusant » avant la v1.
- Trois tailles de texte : 12 / 14 / 16 px. Monospace pour le code et le terminal.
- Espacement sur une base de 4 px. Rayons 6 px. Une seule couleur d'accent.
- Couleurs sémantiques : succès, avertissement, danger, neutre — jamais plus de quatre.
- Pas de gradient, pas d'ombre décorative, pas d'animation au-delà de 120 ms.

## 9. Accessibilité

- Navigation clavier complète : aucun contrôle inatteignable au clavier.
- Focus visible partout (anneau 2 px, contraste ≥ 3:1).
- Contraste texte ≥ 4,5:1 sur les deux thèmes.
- Les régions dynamiques (stream, approbations) sont annoncées via ARIA live, une fois
  par événement, jamais par token.
- Respect de `prefers-reduced-motion`.
- Les couleurs ne portent jamais seules une information (diff : `+`/`−` en plus du vert/rouge).

## 10. Budget de performance

| Métrique | Cible |
|---|---|
| Frame pendant le streaming | < 16 ms |
| Ouverture d'une session de 200 tours | < 150 ms |
| Scroll d'un diff de 5 000 lignes | virtuel, pas de lag perceptible |
| Mémoire app au repos | < 150 MB |
| Mémoire pendant une session | < 400 MB |

Interdits qui coûtent cher : re-render du fil complet à chaque token (on rend le dernier
bloc), diff recalculé à chaque frappe (debounce), liste non virtualisée.

## 11. Ce qu'on ne fait pas

- Pas de bulles de chat géantes ni d'avatars.
- Pas de modale pour un message d'erreur.
- Pas de toast pour une erreur qui demande une action (une erreur actionnable reste dans
  le fil).
- Pas de personnalisation avant que le produit serve tous les jours.
