//! Mise en forme d'une sélection de la source : gras, italique, lien.
//! Les positions sont en octets.

/// Nouvelle source et nouvelle sélection.
#[derive(Debug)]
pub struct Formatted {
    pub source: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Emphasis {
    Bold,
    Italic,
}

impl Emphasis {
    fn marker(self) -> &'static str {
        match self {
            Emphasis::Bold => "**",
            Emphasis::Italic => "*",
        }
    }

    /// Une suite de `n` étoiles (ou `_`) porte-t-elle déjà ce style ?
    /// Trois valent gras et italique.
    fn in_run(self, n: usize) -> bool {
        match self {
            Emphasis::Bold => n >= 2,
            Emphasis::Italic => n % 2 == 1,
        }
    }
}

/// Nombre de `*` (ou de `_`) identiques au début d'une suite de caractères.
fn run(mut chars: impl Iterator<Item = char>) -> usize {
    match chars.next() {
        Some(c @ ('*' | '_')) => 1 + chars.take_while(|&x| x == c).count(),
        _ => 0,
    }
}

/// Le texte entre `lo` et `hi` est-il déjà encadré par les marques du style ?
fn wrapped(source: &str, lo: usize, hi: usize, style: Emphasis) -> bool {
    let before = run(source[..lo].chars().rev());
    let after = run(source[hi..].chars());
    style.in_run(before.min(after))
}

/// Longueur de la syntaxe de bloc en tête de ligne (`## `, `- [ ] `, `> `, `1. `) :
/// les marques d'emphase vont après.
fn block_prefix(line: &str) -> usize {
    let mut at = 0;
    loop {
        let rest = &line[at..];
        let spaces = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let body = &rest[spaces..];
        let hashes = body.len() - body.trim_start_matches('#').len();
        let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let len = if body.starts_with('>') {
            1
        } else if (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') {
            hashes + 1
        } else if ["- ", "* ", "+ "].iter().any(|m| body.starts_with(m)) {
            2
        } else if digits > 0 && body[digits..].starts_with(". ") {
            digits + 2
        } else if ["[ ] ", "[x] ", "[X] "].iter().any(|m| body.starts_with(m)) {
            4
        } else {
            return at + spaces;
        };
        at += spaces + len;
    }
}

/// Découpe la sélection en morceaux d'une ligne, sans blancs ni syntaxe de bloc :
/// une emphase ne traverse ni un paragraphe ni une puce.
fn segments(source: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    for line in source[line_start..].split_inclusive('\n') {
        if line_start >= end {
            break;
        }
        let text = line.trim_end_matches(['\n', '\r']);
        let lo = start.max(line_start + block_prefix(text));
        let hi = end.min(line_start + text.len());
        if lo < hi {
            let piece = &source[lo..hi];
            // Les marques prises dans la sélection restent dehors : on les retrouve
            // ensuite de part et d'autre, que la sélection les englobe ou non.
            let outside = |c: char| c.is_whitespace() || c == '*' || c == '_';
            let lo = lo + piece.len() - piece.trim_start_matches(outside).len();
            let len = piece.trim_matches(outside).len();
            if len > 0 {
                found.push((lo, lo + len));
            }
        }
        line_start += line.len();
    }
    found
}

/// Le mot sous le curseur, s'il y en a un.
fn word_at(source: &str, at: usize) -> Option<(usize, usize)> {
    let inside = |c: char| c.is_alphanumeric();
    let lo = source[..at].char_indices().rev().take_while(|&(_, c)| inside(c)).last().map_or(at, |(i, _)| i);
    let hi = at + source[at..].find(|c| !inside(c)).unwrap_or(source.len() - at);
    (lo < hi).then_some((lo, hi))
}

/// Retire ou pose les marques autour d'un morceau ; rend le morceau déplacé.
fn apply_one(source: &mut String, (mut lo, mut hi): (usize, usize), style: Emphasis, remove: bool) -> (usize, usize) {
    let marker = style.marker();
    let n = marker.len();
    if remove {
        source.replace_range(hi..hi + n, "");
        source.replace_range(lo - n..lo, "");
        return (lo - n, hi - n);
    }
    if wrapped(source, lo, hi, style) {
        return (lo, hi);
    }
    if style == Emphasis::Bold {
        // Sélection commencée ou finie au milieu d'un passage en gras : l'absorber
        // plutôt que d'entrecroiser les marques.
        let line = source[..lo].rfind('\n').map_or(0, |i| i + 1);
        if source[line..lo].matches(marker).count() % 2 == 1 {
            lo = line + source[line..lo].rfind(marker).unwrap_or(0);
        }
        let line_end = source[hi..].find('\n').map_or(source.len(), |i| hi + i);
        if source[lo..hi].matches(marker).count() % 2 == 1 {
            hi += source[hi..line_end].find(marker).map_or(0, |i| i + n);
        }
        let inner = source[lo..hi].replace(marker, "");
        source.replace_range(lo..hi, &inner);
        hi = lo + inner.len();
    }
    source.insert_str(hi, marker);
    source.insert_str(lo, marker);
    (lo + n, hi + n)
}

/// Met la sélection en gras ou en italique, ou l'en retire si elle l'est toute.
/// Sans sélection : le mot sous le curseur, sinon une paire vide où écrire.
pub fn toggle(source: &str, start: usize, end: usize, style: Emphasis) -> Formatted {
    let mut out = source.to_owned();
    let mut pieces = segments(source, start, end);
    if start == end {
        pieces.extend(word_at(source, start));
    }
    if pieces.is_empty() {
        let marker = style.marker();
        out.insert_str(start, &marker.repeat(2));
        let caret = start + marker.len();
        return Formatted { source: out, start: caret, end: caret };
    }
    let remove = pieces.iter().all(|&(lo, hi)| wrapped(source, lo, hi, style));
    // De la fin vers le début : les positions précédentes restent justes.
    let mut selection = None;
    for &piece in pieces.iter().rev() {
        let before = out.len();
        let (lo, hi) = apply_one(&mut out, piece, style, remove);
        selection = Some(match selection {
            None => (lo, hi),
            Some((_, last)) => {
                (lo, (last as isize + out.len() as isize - before as isize) as usize)
            }
        });
    }
    let (start, end) = selection.unwrap_or((start, end));
    Formatted { source: out, start, end }
}

/// Retire le lien dont le libellé contient la sélection.
pub fn unlink(source: &str, start: usize, end: usize) -> Option<Formatted> {
    let line = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let open = line + source[line..start].rfind('[')?;
    if source[open..start].contains(']') || open > 0 && source[..open].ends_with('!') {
        return None;
    }
    let close = open + source[open..].find("](")?;
    if close < end {
        return None;
    }
    let paren = close + source[close..].find(')')?;
    if source[open..paren].contains('\n') {
        return None;
    }
    let label = source[open + 1..close].to_owned();
    let mut out = source.to_owned();
    out.replace_range(open..=paren, &label);
    Some(Formatted { start: open, end: open + label.len(), source: out })
}

/// Fait de la sélection (ou du mot sous le curseur) un lien vers `url`.
pub fn link(source: &str, start: usize, end: usize, url: &str) -> Formatted {
    let (lo, hi) = if start == end {
        word_at(source, start).unwrap_or((start, end))
    } else {
        segments(source, start, end).first().copied().unwrap_or((start, end))
    };
    let label = if lo == hi { url } else { &source[lo..hi] };
    let target = if url.contains([' ', '(', ')']) { format!("<{url}>") } else { url.to_owned() };
    let replacement = format!("[{label}]({target})");
    let mut out = source.to_owned();
    out.replace_range(lo..hi, &replacement);
    Formatted { start: lo + 1, end: lo + 1 + label.len(), source: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Emphasis::{Bold, Italic};

    /// `[` et `]` marquent la sélection (`‹` `›` dans les textes à crochets).
    fn run_on(marked: &str, style: Emphasis) -> String {
        let start = marked.find('‹').unwrap();
        let rest = marked.replacen('‹', "", 1);
        let end = rest.find('›').unwrap();
        let out = toggle(&rest.replacen('›', "", 1), start, end, style);
        let mut shown = out.source;
        shown.insert(out.end, '›');
        shown.insert(out.start, '‹');
        shown
    }

    #[test]
    fn toggles_bold_and_italic() {
        assert_eq!(run_on("un ‹mot› ici", Bold), "un **‹mot›** ici");
        assert_eq!(run_on("un **‹mot›** ici", Bold), "un ‹mot› ici");
        assert_eq!(run_on("un ‹**mot**› ici", Bold), "un ‹mot› ici");
        assert_eq!(run_on("un **‹mot›** ici", Italic), "un ***‹mot›*** ici");
        assert_eq!(run_on("un ***‹mot›*** ici", Italic), "un **‹mot›** ici");
        assert_eq!(run_on("un _‹mot›_ ici", Italic), "un ‹mot› ici");
        assert_eq!(run_on("‹un mot ›ici", Bold), "**‹un mot›** ici");
    }

    #[test]
    fn without_a_selection_uses_the_word_or_an_empty_pair() {
        assert_eq!(run_on("un m‹›ot", Bold), "un **‹mot›**");
        assert_eq!(run_on("un ‹› ici", Italic), "un *‹›* ici");
    }

    #[test]
    fn keeps_block_syntax_outside_the_markers() {
        assert_eq!(run_on("‹## Titre›", Bold), "## **‹Titre›**");
        assert_eq!(run_on("‹- un\n- deux›\n", Bold), "- **‹un**\n- **deux›**\n");
        assert_eq!(run_on("- **‹un**\n- **deux›**\n", Bold), "- ‹un\n- deux›\n");
        assert_eq!(run_on("> - [ ] ‹faire›", Italic), "> - [ ] *‹faire›*");
    }

    #[test]
    fn a_partly_bold_selection_becomes_one_bold_run() {
        assert_eq!(run_on("**bo‹ld** et› fin", Bold), "**‹bold et›** fin");
        assert_eq!(run_on("‹avant **gr›as** fin", Bold), "**‹avant gras›** fin");
    }

    #[test]
    fn makes_and_removes_links() {
        let made = link("voir le site ici", 8, 12, "https://x.io");
        assert_eq!(made.source, "voir le [site](https://x.io) ici");
        assert_eq!(&made.source[made.start..made.end], "site");
        assert_eq!(link("", 0, 0, "https://x.io").source, "[https://x.io](https://x.io)");
        assert_eq!(link("a", 0, 1, "un fichier.md").source, "[a](<un fichier.md>)");
        let removed = unlink(&made.source, made.start, made.end).unwrap();
        assert_eq!(removed.source, "voir le site ici");
        assert!(unlink("[a](u) b", 7, 8).is_none());
        assert!(unlink("![image](u)", 2, 4).is_none());
    }
}
