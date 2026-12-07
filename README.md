<img src="macos/icon.png" width="128" alt="Icône de Dièse">

# Dièse `#`

Un lecteur Markdown **natif**, rapide et léger pour macOS, écrit en Rust.
Pas de webview ni d'Electron : AppKit et [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark).

## Fonctions

- Titres, listes, cases à cocher, citations, blocs de code, tableaux, notes de bas de page
- Coloration syntaxique : Rust, JavaScript/TypeScript, Python, Go, C et cousins (Java, Swift, Kotlin…),
  Ruby, shell, SQL, JSON, YAML, TOML, CSS, HTML/XML et diff
- Images locales, liens internes et liens vers d'autres fichiers Markdown
- Rechargement automatique quand le fichier change
- Texte brut : bascule « Rendu / Brut » dans la barre de titre (⌥⌘U), au même passage du fichier
- Sommaire à gauche : l'arborescence des titres, la section en cours surlignée, un clic pour y aller (⌃⌘S)
- Minimap à droite : aperçu du document, clic ou glissement pour naviguer (⌃⌘M)
- Barre d'état : ligne du fichier, progression, sélection, mots, temps de lecture, taille, encodage, fins de ligne, zoom (⌘/)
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
| `src/highlight.rs` | Coloration syntaxique (maison, sans dépendance) |
| `src/source.rs` | Encodage et fins de ligne |
| `src/outline.rs`, `src/minimap.rs` | Silhouette du document et vue minimap |
| `src/toc.rs` | Sommaire |
| `src/app.rs` | Fenêtres, menus, liens, rechargement |

## Choix de sécurité

- Aucune image distante n'est téléchargée : elle apparaît comme un lien.
- Un lien ne lance jamais de programme : seuls le web et le courriel sont confiés au système,
  les autres fichiers sont montrés dans le Finder.

## Licence

Au choix : [MIT](LICENSE-MIT) ou [Apache 2.0](LICENSE-APACHE).
