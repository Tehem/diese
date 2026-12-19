# Dièse — consignes du projet

Lecteur et éditeur Markdown natif pour macOS, en Rust avec AppKit (`objc2`). Dépôt public.

## Ce que Dièse doit rester

- **L'édition passe par la source Markdown.** Le rendu et le mode scindé sont des projections
  éditables de cette source. Coup d'œil reste en lecture seule.
- **Rapide et léger** : pas de webview, pas de framework d'interface, pas d'exécution asynchrone.
- **Peu de dépendances** : `objc2` et ses liaisons, `pulldown-cmark`. Toute nouvelle dépendance
  se justifie et se discute avant d'être ajoutée (la coloration syntaxique est maison pour cela).
- **Sans réseau** : aucune image distante, aucune télémétrie. Un lien ne lance jamais de programme.

## Langue et style

- Interface, commentaires, documentation, messages de commit et PR **en français** ;
  identifiants du code en anglais.
- Les commentaires disent *pourquoi* (surtout les contournements d'AppKit), pas *quoi*.
- Le code n'est pas formaté par `rustfmt` : suivre le style voisin et ne pas lancer
  `cargo fmt` sur le dépôt, il réécrirait presque tout.
- Couleurs système sémantiques uniquement, pour que clair et sombre marchent seuls.

## Organisation

- `src/lib.rs` : le rendu, partagé par l'application et l'extension Coup d'œil.
  `render`, `edit`, `format`, `highlight`, `source`, `table`, `html` et `outline` n'utilisent pas AppKit et se testent seuls ;
  `style` fait le pont vers `NSAttributedString`.
- `src/main.rs`, `app.rs`, `minimap.rs`, `toc.rs`, `scroll.rs`, `positions.rs`,
  `drafts.rs` : l'application.
- `src/bin/quicklook.rs` : l'extension Coup d'œil.
- `macos/` : plists, droits du bac à sable, icône. `build.sh` assemble le paquet.

## Avant de dire que c'est fini

```bash
cargo test
```

```bash
cargo clippy --all-targets
```

```bash
./build.sh
```

- Un changement visible se vérifie **dans l'application**, en clair et en sombre.
- Les tests du rendu vérifient les **styles** et les positions, pas seulement le texte.
- Les positions des plages sont en **unités UTF-16** (celles de `NSString`), jamais en octets.
- Toucher au chargement : comparer avec `DIESE_TIMING=1` sur un gros fichier, avant et après.

## Tenir la documentation à jour

Dans la **même PR** que le changement :

- `README.md` : fonctions, raccourcis, limites connues, tableau des fichiers, performances.
  Ne citer que des chiffres réellement mesurés.
- `docs/*.jpg` : refaire les captures quand l'apparence change. Elles ne montrent que Dièse
  et des fichiers de démonstration — pas de barre de recherche (elle reprend la dernière
  recherche faite sur le Mac), ni de dossiers personnels.
- `demo.md` : y ajouter un exemple de toute nouvelle syntaxe prise en charge.
- Ce fichier, quand une règle ou un piège s'ajoute.

## Pièges connus

- **Nom du paquet** : `build.sh` crée `Dièse.app` avec un « è » décomposé. Avec la forme composée,
  l'extension plante au lancement. zsh recompose les noms qu'il développe (`dist/*.app` compris) :
  ne jamais copier ni renommer le paquet depuis zsh, utiliser `./build.sh install`.
- **Coup d'œil** : macOS n'enregistre l'extension qu'après un premier lancement de l'application.
  Vérifier avec `pluginkit -m -v -i net.tehem.diese.quicklook`, puis recharger avec `qlmanage -r`.
  Les plantages sont dans `~/Library/Logs/DiagnosticReports/quicklook-*.ips`.
- **Bac à sable** : l'extension ne peut lire que le fichier prévisualisé.
- **TextKit 1** est nécessaire aux tableaux (`NSTextTable`) : accéder à `layoutManager`.
- `allowsNonContiguousLayout` fausse les positions avec tableaux et blocs : réservé aux
  très gros documents sans eux.
- Depuis macOS 14, une vue ne rogne plus son dessin : remplir `bounds` et `setClipsToBounds(true)`.
- Juste après un chargement, la hauteur du texte est inconnue : défiler avec `scroll::reveal`.
- Pour la zone visible, utiliser `characterIndexForInsertionAtPoint`.
- **Annulation** : la vue source (`allowsUndo`) porte la pile, même quand le rendu a le focus.
  `shouldChange` du rendu renvoie faux : la frappe est traduite (`edit::apply`) puis appliquée
  à la source avec `shouldChange` / `replaceCharactersInRange` / `didChangeText`, et le rendu
  est recalculé. Les plages affichées sont en UTF-16, les plages source en octets.
  Les substitutions automatiques restent désactivées, elles réécriraient le Markdown.

## Git

- Une branche par sujet, fusionnée par PR dans `main`.
- Commits en français, à l'impératif présent comme l'historique (« Ajoute le sommaire »).
- **Aucune co-signature ni mention d'outil** dans les commits, les PR ou les commentaires.
