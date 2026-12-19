//! Alignement des `|` d'un tableau dans la source. Les positions sont en octets.

use crate::format::Formatted;
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag};

/// Une ligne du tableau : ce qui précède (citation, puce, retrait) et ses cellules,
/// sans leurs blancs, avec l'octet de la source où chacune commence.
struct Row<'a> {
    start: usize,
    end: usize,
    prefix: &'a str,
    cells: Vec<(usize, &'a str)>,
}

/// Réaligne le tableau qui contient l'octet `at`, et garde le curseur dans sa cellule.
/// `None` s'il n'y a pas de tableau à cet endroit.
pub fn align(source: &str, at: usize) -> Option<Formatted> {
    // L'analyseur du rendu dit où sont les tableaux : des `|` dans un bloc de code
    // ou dans un paragraphe n'en font pas un.
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let line_start = |p: usize| source[..p].rfind('\n').map_or(0, |i| i + 1);
    let (range, aligns) = Parser::new_ext(source, options).into_offset_iter().find_map(|(event, range)| {
        let Event::Start(Tag::Table(aligns)) = event else { return None };
        let end = range.start + source[range.clone()].trim_end().len();
        (line_start(range.start) <= at && at <= end).then_some((range.start..end, aligns))
    })?;

    let mut rows: Vec<Row> = Vec::new();
    let mut start = line_start(range.start);
    while start < range.end {
        let end = source[start..].find('\n').map_or(source.len(), |i| start + i);
        rows.push(row(source, start, end, range.start.saturating_sub(start)));
        start = end + 1;
    }

    // La deuxième ligne est celle des tirets : elle est réécrite, pas mesurée.
    let columns = rows.iter().map(|r| r.cells.len()).max()?;
    let mut widths = vec![3; columns];
    for (i, r) in rows.iter().enumerate() {
        if i != 1 {
            for (w, (_, cell)) in widths.iter_mut().zip(&r.cells) {
                *w = (*w).max(width(cell));
            }
        }
    }

    let first = rows.first()?.start;
    let last = rows.last()?.end;
    let mut out = source[..first].to_owned();
    let mut caret = None;
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let here = r.start <= at && at <= r.end;
        // La cellule du curseur : la dernière commencée avant lui.
        let current = r.cells.iter().rposition(|c| c.0 <= at).unwrap_or(0);
        out.push_str(r.prefix);
        out.push('|');
        // Des cellules en trop sont ignorées au rendu, mais restent dans la source.
        let count = if i == 1 { aligns.len() } else { r.cells.len().max(aligns.len()) };
        for (j, &w) in widths.iter().enumerate().take(count) {
            let align = aligns.get(j).copied().unwrap_or(Alignment::None);
            let (from, cell) = r.cells.get(j).copied().unwrap_or((r.end, ""));
            let rule;
            let cell = if i == 1 {
                let (left, right) = match align {
                    Alignment::None => ("", ""),
                    Alignment::Left => (":", ""),
                    Alignment::Center => (":", ":"),
                    Alignment::Right => ("", ":"),
                };
                rule = format!("{left}{}{right}", "-".repeat(w - left.len() - right.len()));
                &rule
            } else {
                cell
            };
            let pad = w - width(cell);
            let before = match align {
                Alignment::Right => pad,
                Alignment::Center => pad / 2,
                _ => 0,
            };
            out.push(' ');
            out.extend(std::iter::repeat_n(' ', before));
            if here && j == current {
                let mut offset = at.saturating_sub(from).min(cell.len());
                while !cell.is_char_boundary(offset) {
                    offset -= 1;
                }
                caret = Some(out.len() + offset);
            }
            out.push_str(cell);
            out.extend(std::iter::repeat_n(' ', pad - before));
            out.push_str(" |");
        }
    }
    let caret = caret.unwrap_or(first);
    out.push_str(&source[last..]);
    Some(Formatted { source: out, start: caret, end: caret })
}

/// `skip` : octets de syntaxe de bloc que l'analyseur laisse avant la première ligne.
fn row(source: &str, start: usize, end: usize, skip: usize) -> Row<'_> {
    let line = &source[start..end];
    let rest = &line[skip..];
    let prefix = line.len() - rest.trim_start_matches([' ', '\t', '>']).len();
    let body = line[prefix..].trim_end();
    let mut from = usize::from(body.starts_with('|'));
    let mut cells = Vec::new();
    let mut escaped = false;
    let mut push = |a: usize, b: usize| {
        let cell = &body[a..b];
        let lead = cell.len() - cell.trim_start().len();
        cells.push((start + prefix + a + lead, cell.trim()));
    };
    for (i, c) in body.char_indices().skip(from) {
        if c == '|' && !escaped {
            push(from, i);
            from = i + 1;
        }
        escaped = c == '\\' && !escaped;
    }
    if from < body.len() {
        push(from, body.len());
    }
    Row { start, end, prefix: &line[..prefix], cells }
}

/// Largeur en colonnes d'une police à chasse fixe. Approximation maison (idéogrammes
/// et émojis comptent double, les accents combinants rien), pour ne pas ajouter de
/// dépendance.
fn width(s: &str) -> usize {
    s.chars()
        .map(|c| match u32::from(c) {
            0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
            0x1100..=0x115F
            | 0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x2614..=0x2615
            | 0x26A1
            | 0x2705
            | 0x2728
            | 0x274C
            | 0x2753..=0x2757
            | 0x2B50
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F900..=0x1F9FF => 2,
            _ => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `‸` marque le curseur.
    fn run(marked: &str) -> Option<String> {
        let at = marked.find('‸').unwrap();
        let source = marked.replace('‸', "");
        let f = align(&source, at)?;
        let mut out = f.source;
        out.insert(f.start, '‸');
        Some(out)
    }

    #[test]
    fn columns_are_padded_and_the_caret_follows_its_cell() {
        assert_eq!(
            run("a\n\n|Nom|Âge|\n|-|-|\n|Zoé‸|7|\n\nb\n").unwrap(),
            "a\n\n| Nom | Âge |\n| --- | --- |\n| Zoé‸ | 7   |\n\nb\n"
        );
    }

    #[test]
    fn alignments_are_kept() {
        assert_eq!(
            run("g|c|d\n:--|:-:|--:\nlongue‸|x|1\n").unwrap(),
            "| g      |  c  |   d |\n| :----- | :-: | --: |\n| longue‸ |  x  |   1 |\n"
        );
    }

    #[test]
    fn missing_and_extra_cells_lose_nothing() {
        assert_eq!(
            run("‸|a|b|\n|-|-|\n|1|\n|1|2|trois|\n").unwrap(),
            "| ‸a   | b   |\n| --- | --- |\n| 1   |     |\n| 1   | 2   | trois |\n"
        );
    }

    #[test]
    fn quotes_lists_escapes_and_wide_characters() {
        assert_eq!(
            run("> |a\\|b|✅|\n> |-|-|\n> |‸x|y|\n").unwrap(),
            "> | a\\|b | ✅  |\n> | ---- | --- |\n> | ‸x    | y   |\n"
        );
        assert_eq!(
            run("- |a|b|\n  |-|-|\n  |‸1|2|\n").unwrap(),
            "- | a   | b   |\n  | --- | --- |\n  | ‸1   | 2   |\n"
        );
    }

    #[test]
    fn only_a_real_table_is_touched() {
        assert_eq!(run("a | b‸\n"), None);
        assert_eq!(run("```\n|a‸|\n|-|\n```\n"), None);
        assert_eq!(run("|a|\n|-|\n\ntexte‸\n"), None);
    }

    #[test]
    fn aligning_twice_changes_nothing() {
        let once = run("|a|bb|\n|-|-|\n|‸ccc|d|\n").unwrap();
        assert_eq!(run(&once).unwrap(), once);
    }
}
