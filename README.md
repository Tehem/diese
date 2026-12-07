# Dièse `#`

Un lecteur Markdown **natif**, rapide et léger pour macOS, écrit en Rust.
Pas de webview ni d'Electron : AppKit et [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark).

## Fonctions

- Titres, listes, cases à cocher, citations, blocs de code, tableaux, notes de bas de page
- Images locales, liens internes et liens vers d'autres fichiers Markdown
- Rechargement automatique quand le fichier change
- Recherche (⌘F), zoom (⌘+ / ⌘- / ⌘0), impression, mode clair et sombre
- Ouverture depuis le Finder, glisser-déposer, fichiers récents

## Construire

Il faut macOS 14 ou plus récent et une chaîne Rust à jour.

```bash
./build.sh
```

L'application est créée dans `dist/Dièse.app` ; glisse-la dans `/Applications`.

Pour ouvrir un fichier :

```bash
open -a dist/Dièse.app demo.md
```

## Développer

```bash
cargo test
```

`DIESE_TIMING=1` affiche les temps d'analyse et de mise en forme :

```bash
DIESE_TIMING=1 dist/Dièse.app/Contents/MacOS/diese demo.md
```

| Fichier | Rôle |
|---|---|
| `src/render.rs` | Markdown → texte et plages de style (sans AppKit) |
| `src/style.rs` | Plages de style → `NSAttributedString` |
| `src/app.rs` | Fenêtres, menus, liens, rechargement |

## Choix de sécurité

- Aucune image distante n'est téléchargée : elle apparaît comme un lien.
- Un lien ne lance jamais de programme : seuls le web et le courriel sont confiés au système,
  les autres fichiers sont montrés dans le Finder.

## Licence

Au choix : [MIT](LICENSE-MIT) ou [Apache 2.0](LICENSE-APACHE).
