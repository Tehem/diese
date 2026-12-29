<div align="center">

<img src="macos/icon.png" width="128" alt="Icône de Dièse">

# Dièse `#`

**Le Markdown, lu et écrit. Rien d'autre, et tout de suite.**

Un lecteur et éditeur Markdown natif pour macOS, écrit en Rust : AppKit, sans webview ni Electron.

![macOS 14+](https://img.shields.io/badge/macOS-14%2B-black?logo=apple)
![Rust](https://img.shields.io/badge/Rust-édition_2024-b7410e?logo=rust)
![Licence MIT ou Apache 2.0](https://img.shields.io/badge/licence-MIT_ou_Apache_2.0-4c1)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/fenetre-sombre.jpg">
  <img src="docs/fenetre-claire.jpg" width="820" alt="Une fenêtre de Dièse : sommaire à gauche, document mis en forme au centre, minimap à droite, barre d'état en bas">
</picture>

</div>

## Pourquoi Dièse ?

Un `README.md` s'ouvre ici mis en forme, et se modifie au même endroit : dans le rendu,
dans la source, ou les deux côte à côte. Dièse **affiche et édite le Markdown, bien et vite**,
avec les gestes d'une application Mac ordinaire.

- ⚡ **Instantané** : un document courant est analysé et mis en forme en quelques millisecondes.
- 🪶 **Léger** : l'application pèse moins de 2 Mo, extension Coup d'œil comprise.
- 🍎 **Vraiment Mac** : texte natif, mode clair et sombre, recherche, impression, VoiceOver.
- 🔒 **Discret** : aucun accès réseau, aucune image distante téléchargée.

## Coup d'œil dans le Finder

Sélectionnez un fichier `.md`, appuyez sur la **barre d'espace** : il s'affiche mis en forme,
sans ouvrir d'application. Le panneau d'aperçu du Finder en profite aussi.

<div align="center">
<img src="docs/coup-d-oeil.jpg" width="620" alt="La fenêtre Coup d'œil du Finder affichant un fichier Markdown mis en forme par Dièse">
</div>

## Fonctions

| | |
|---|---|
| 📝 **Markdown** | Titres, listes, cases à cocher, citations, tableaux, notes de bas de page, images locales |
| 🎨 **Coloration syntaxique** | Rust, JavaScript/TypeScript, Python, Go, C et cousins (Java, Swift, Kotlin…), Ruby, shell, SQL, JSON, YAML, TOML, CSS, HTML/XML, diff |
| 🧭 **Sommaire** | L'arborescence des titres, la section en cours surlignée, un clic pour y aller |
| 🗺️ **Minimap** | La silhouette du document, à cliquer ou faire glisser pour naviguer |
| 🔁 **Rechargement** | Le document se met à jour dès que le fichier change sur le disque |
| 🔖 **Reprise de lecture** | Un fichier rouvert revient là où vous l'aviez laissé |
| ✍️ **Édition** | Rendu, brut, ou les deux à la fois. La frappe dans le rendu réécrit la source |
| ✒️ **Mise en forme** | ⌘B, ⌘I et ⌘K sur la sélection ou le mot sous le curseur, dans le rendu comme dans la source |
| 🧮 **Tableaux alignés** | ⌥⌘T réaligne les `\|` du tableau sous le curseur, en gardant les alignements de colonnes |
| 📋 **Copier en HTML** | ⌥⌘C copie le document, ou les blocs touchés par la sélection, pour un mail, un wiki ou un CMS |
| ↩️ **Suite des listes** | Entrée poursuit puces, numéros et cases, et sort de la liste sur un élément vide. ⌥Entrée saute simplement une ligne dans la source |
| ☑️ **Cases à cocher** | Un clic dans le rendu coche ou décoche, et ⌘Z annule |
| 🛟 **Brouillon de secours** | Après un plantage ou un arrêt forcé, Dièse propose de restaurer ce qui n'était pas enregistré |
| 🔤 **Trois modes** | « Rendu / Scindé / Brut » dans la barre de titre, au même passage du fichier |
| 📊 **Barre d'état** | Ligne, progression, sélection, mots, temps de lecture, taille, encodage, fins de ligne, zoom |
| 🔗 **Liens** | Ancres internes et liens vers d'autres fichiers Markdown |

## Installation

Il n'y a pas encore de version précompilée : Dièse se construit depuis les sources, avec
macOS 14 ou plus récent et une version récente de [Rust](https://rustup.rs).

```bash
git clone https://github.com/Tehem/diese.git
```

```bash
cd diese && ./build.sh install
```

Ouvrez Dièse une première fois : c'est ce qui enregistre l'extension Coup d'œil auprès de macOS.

> [!NOTE]
> Installez avec `./build.sh install` (ou en glissant l'application dans le Finder), pas avec
> `cp` : l'extension Coup d'œil ne démarre que si le « è » du nom garde la forme Unicode
> produite par `build.sh`, et zsh la change.
>
> Si une autre application fournit déjà un aperçu Markdown, choisissez celui de Dièse dans
> les Réglages Système, parmi les extensions Coup d'œil.

## Raccourcis

| Action | Raccourci |
|---|:---:|
| Nouveau | ⌘N |
| Ouvrir | ⌘O |
| Enregistrer, enregistrer sous | ⌘S, ⇧⌘S |
| Annuler, rétablir | ⌘Z, ⇧⌘Z |
| Gras, italique (bascule) | ⌘B, ⌘I |
| Lien : ajouter ou retirer | ⌘K |
| Aligner le tableau | ⌥⌘T |
| Copier en HTML | ⌥⌘C |
| Recharger | ⌘R |
| Rechercher, suivant, précédent | ⌘F, ⌘G, ⇧⌘G |
| Agrandir, réduire, taille réelle | ⌘+, ⌘-, ⌘0 |
| Rendu, scindé, brut | ⌥⌘1, ⌥⌘2, ⌥⌘3 |
| Mode suivant | ⌥⌘U |
| Sommaire | ⌃⌘S |
| Minimap | ⌃⌘M |
| Barre d'état | ⌘/ |
| Plein écran | ⌃⌘F |
| Imprimer, fermer | ⌘P, ⌘W |

Les fichiers s'ouvrent aussi depuis le Finder, par glisser-déposer ou via les fichiers récents.

## Performances

Temps de chargement (lecture, analyse, mise en forme) mesurés sur un Mac Apple Silicon ;
le lancement de l'application n'est pas compté.

| Document | Chargement |
|---|---:|
| `demo.md` (1 Ko) | ≈ 5 ms |
| 761 Ko | ≈ 0,1 s |

Reprendre la lecture au milieu ou à la fin d'un fichier de 788 Ko ajoute ≈ 0,4 s : tout ce qui
précède doit d'abord être mis en page. Une frappe dans le rendu refait l'analyse et la mise
en forme : sur un gros fichier, elle coûte le même ordre de temps qu'un chargement.

Pour mesurer chez vous :

```bash
DIESE_TIMING=1 dist/*.app/Contents/MacOS/diese demo.md
```

## Sécurité et vie privée

- Aucune image distante n'est téléchargée : elle apparaît comme un lien.
- Un lien ne lance jamais de programme : seuls le web et le courriel sont confiés au système,
  les autres fichiers sont montrés dans le Finder.
- L'extension Coup d'œil tourne dans le bac à sable de macOS, sans accès réseau.
- La reprise de lecture retient, sur votre Mac seulement, le chemin et la ligne des 200 derniers
  fichiers quittés en cours de lecture. « Effacer le menu » des fichiers récents l'efface aussi.

Les modifications non enregistrées sont recopiées, en clair et lisibles par vous seul, dans
`~/Library/Application Support/net.tehem.diese/Brouillons` ; la copie est supprimée dès que le
document est enregistré ou abandonné.

## Limites connues

- Le brouillon de secours est écrit toutes les deux secondes au plus : les toutes dernières
  frappes avant un plantage peuvent manquer.
- Les **images locales** n'apparaissent pas dans Coup d'œil (le bac à sable ne donne accès
  qu'au fichier prévisualisé). Elles s'affichent dans l'application.
- Coup d'œil montre les **400 premiers Ko** d'un très gros fichier.
- Un gros document **rempli de tableaux** finit sa mise en page en quelques secondes
  et consomme nettement plus de mémoire.
- Coup d'œil reste **en lecture seule**.
- Le HTML copié garde les chemins des **images locales** tels quels : elles ne suivent pas
  quand on le colle ailleurs.
- Dans le rendu, modifier une puce, une image ou un filet remplace tout le bloc.
  Les substitutions automatiques (guillemets, tirets) sont désactivées.
- Un fichier dont les fins de ligne sont mélangées est réenregistré en LF.
  L'encodage d'origine est conservé ; un caractère absent de Windows-1252 fait
  passer le fichier en UTF-8.

## Développer

```bash
cargo test
```

```bash
cargo clippy --all-targets
```

```bash
./build.sh && open -a "$PWD"/dist/*.app demo.md
```

| Fichier | Rôle |
|---|---|
| `src/render.rs` | Markdown → texte, styles et correspondance avec la source |
| `src/edit.rs` | Traduction d'une frappe du rendu vers la source |
| `src/format.rs` | Gras, italique et liens |
| `src/table.rs` | Alignement des tableaux dans la source |
| `src/html.rs` | Conversion en HTML pour la copie |
| `src/style.rs` | Plages de style → `NSAttributedString` |
| `src/highlight.rs` | Coloration syntaxique (maison, sans dépendance) |
| `src/source.rs` | Encodage et fins de ligne |
| `src/outline.rs`, `src/minimap.rs` | Silhouette du document et vue minimap |
| `src/toc.rs`, `src/scroll.rs` | Sommaire et défilement |
| `src/positions.rs` | Reprise de lecture |
| `src/drafts.rs` | Brouillons de secours |
| `src/app.rs` | Fenêtres, menus, édition, liens, rechargement |
| `src/bin/quicklook.rs` | Extension Coup d'œil |
| `src/lib.rs` | Le rendu, partagé entre l'application et l'extension |

Les contributions sont bienvenues : ouvrez une *issue* pour en parler, ou une *pull request*.
Les conventions du projet sont dans [`CLAUDE.md`](CLAUDE.md).

## Licence

Au choix : [MIT](LICENSE-MIT) ou [Apache 2.0](LICENSE-APACHE).

Sauf mention contraire, toute contribution proposée pour inclusion dans Dièse est placée
sous cette double licence, sans condition supplémentaire.
