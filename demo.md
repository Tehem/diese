# Dièse 🚀

Un lecteur **Markdown** *natif*, écrit en Rust. Voici du `code en ligne`, du ~~texte barré~~ et un [lien](https://commonmark.org). Aller aux [tableaux](#tableaux).

## Listes

- Rapide
- Léger
  - sans webview
- [x] Tâche faite
- [ ] Tâche à faire

1. Un
2. Deux

> Une citation, sur une ligne assez longue pour revenir à la ligne et montrer le filet vertical à gauche du bloc.

## Code

```rust
/// Salue quelqu'un.
fn main() {
    let times: u32 = 3;
    for _ in 0..times {
        println!("Bonjour !"); // en couleur
    }
}
```

## Tableaux

| Fonction | Raccourci | Statut |
|:---------|:---------:|-------:|
| Ouvrir | ⌘O | ✅ |
| Rechercher | ⌘F | ✅ |
| Zoom | ⌘+ / ⌘- | ✅ |

---

Fin du document.
