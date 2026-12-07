//! Silhouette du document pour la minimap : des rangées de petits traits,
//! calculées sans mise en page (donc instantanément, même sur un gros fichier).

use crate::render::{self, Document};

/// Nombre de caractères représentés par rangée.
pub const COLUMNS: usize = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Heading,
    Code,
    Link,
    Dim,
}

#[derive(Debug)]
pub struct Row {
    /// Position UTF-16 du premier caractère de la rangée.
    pub start: usize,
    /// Mots de la rangée : (colonne, longueur, nature).
    pub words: Vec<(u8, u8, Kind)>,
}

pub fn rows(doc: &Document) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut row = Row { start: 0, words: Vec::new() };
    let (mut pos, mut col, mut run) = (0usize, 0usize, 0usize);
    let mut in_word = false;
    for c in doc.text.chars() {
        while doc.runs.get(run).is_some_and(|r| pos >= r.start + r.len) {
            run += 1;
        }
        let newline = c == '\n' || c == '\u{2028}';
        if col == 0
            && let Some(r) = doc.runs.get(run) {
                col = usize::from(doc.paras[r.para as usize].list) * 3;
            }
        pos += c.len_utf16();
        if newline || col >= COLUMNS {
            let next = if newline { pos } else { pos - c.len_utf16() };
            rows.push(std::mem::replace(&mut row, Row { start: next, words: Vec::new() }));
            col = 0;
            in_word = false;
            if newline {
                continue;
            }
        }
        if c.is_whitespace() || c == '\u{a0}' {
            in_word = false;
            col += if c == '\t' { 3 } else { 1 };
            continue;
        }
        let kind = doc.runs.get(run).map_or(Kind::Text, |r| {
            let para = &doc.paras[r.para as usize];
            if para.heading > 0 {
                Kind::Heading
            } else if (para.code && !para.raw) || r.flags & render::CODE != 0 {
                Kind::Code
            } else if r.link.is_some() {
                Kind::Link
            } else if r.flags & render::DIM != 0 {
                Kind::Dim
            } else {
                Kind::Text
            }
        });
        match row.words.last_mut() {
            Some((_, len, k)) if in_word && *k == kind => *len = len.saturating_add(1),
            _ => row.words.push((col.min(COLUMNS) as u8, 1, kind)),
        }
        in_word = true;
        col += 1;
    }
    if !row.words.is_empty() {
        rows.push(row);
    }
    rows
}

/// Rangée contenant la position donnée.
pub fn row_at(rows: &[Row], pos: usize) -> usize {
    rows.partition_point(|r| r.start <= pos).saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_the_text() {
        let doc = render::render(&format!("# Titre\n\n{}\n", "mot ".repeat(50)));
        let rows = rows(&doc);
        assert_eq!(rows[0].words, [(0, 5, Kind::Heading)]);
        assert_eq!(rows[1].start, 6);
        assert!(rows.len() > 3, "les longues lignes sont repliées");
        assert!(rows.windows(2).all(|w| w[0].start < w[1].start));
        assert_eq!(row_at(&rows, 0), 0);
        assert_eq!(row_at(&rows, 7), 1);
    }
}
