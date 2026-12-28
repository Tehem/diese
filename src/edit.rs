//! Traduction d'une frappe du rendu vers la source Markdown.
//!
//! Le rendu cache la syntaxe (`**`, `#`, puces). Une modification y est
//! ramenée à une plage d'octets de la source, puis le rendu est recalculé.

use crate::render::{Kind, Span};

/// Résultat d'une édition : nouvelle source et curseur, en octets.
pub struct Applied {
    pub source: String,
    pub caret: usize,
}

/// Applique le remplacement du texte affiché `[start, end)` (UTF-16).
pub fn apply(source: &str, rendered: &str, spans: &[Span], start: usize, end: usize, replacement: &str) -> Applied {
    let start = start.min(end);
    if start == end {
        return insert(source, spans, start, replacement);
    }
    replace(source, rendered, spans, start, end, replacement)
}

fn insert(source: &str, spans: &[Span], at: usize, replacement: &str) -> Applied {
    // Sur la ligne vide après le document : un nouveau bloc, sinon le texte
    // rejoindrait le dernier paragraphe ou deviendrait une ligne de tableau.
    let end = spans.iter().map(|s| s.out + s.out_len).max().unwrap_or(0);
    if at >= end && replacement != "\n" && source.ends_with('\n') && !source.ends_with("\n\n") {
        let mut out = splice(source, source.len(), source.len(), "\n");
        out.source.push_str(replacement);
        out.caret = out.source.len();
        return out;
    }
    let byte = insertion_byte(source, spans, at);
    if replacement == "\n" {
        if let Some((lo, hi)) = empty_item(source, byte) {
            return splice(source, lo, hi, "");
        }
        let repl = if in_code(spans, at) {
            // Reprendre le retrait ou le `>` de la ligne, pour rester dans le bloc.
            let line = &source[source[..byte].rfind('\n').map_or(0, |i| i + 1)..byte];
            let prefix: String = line.chars().take_while(|c| matches!(c, ' ' | '\t' | '>')).collect();
            format!("\n{prefix}")
        } else if let Some(marker) = continuation(source, byte) {
            format!("\n{marker}")
        } else if source[byte..].starts_with('\n') {
            // Le paragraphe a déjà son saut de ligne : un de plus l'aère.
            "\n".to_owned()
        } else {
            "\n\n".to_owned()
        };
        return splice(source, byte, byte, &repl);
    }
    splice(source, byte, byte, replacement)
}

fn replace(source: &str, rendered: &str, spans: &[Span], start: usize, end: usize, replacement: &str) -> Applied {
    let within = |s: &&Span| s.kind != Kind::Text && start >= s.out && end <= s.out + s.out_len;
    if let Some(span) = spans.iter().find(within) {
        if !replacement.is_empty() {
            return insert(source, spans, start, replacement);
        }
        let len = if span.kind == Kind::Marker { span.src_len } else { 0 };
        return splice(source, span.src, span.src + len, "");
    }
    let (out_lo, out_hi) = expanded_out(spans, start, end);
    let repl = {
        let mut text = utf16_slice(rendered, out_lo, start);
        text.push_str(replacement);
        text.push_str(&utf16_slice(rendered, end, out_hi));
        if spans.iter().any(|s| overlaps(s, start, end) && !s.direct && s.out_len > 0)
            && text.chars().all(is_structural)
        {
            String::new()
        } else {
            text
        }
    };
    let lo = boundary(source, spans, out_lo, true, out_hi);
    let hi = boundary(source, spans, out_hi, false, out_hi);
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    splice(source, lo, hi, &repl)
}

fn splice(source: &str, lo: usize, hi: usize, repl: &str) -> Applied {
    let lo = trim_boundary(source, lo);
    let hi = trim_boundary(source, hi.min(source.len()));
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let mut out = String::with_capacity(source.len() - (hi - lo) + repl.len());
    out.push_str(&source[..lo]);
    out.push_str(repl);
    out.push_str(&source[hi..]);
    Applied { caret: lo + repl.len(), source: out }
}

fn trim_boundary(s: &str, mut i: usize) -> usize {
    if i > s.len() {
        return s.len();
    }
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn overlaps(span: &Span, start: usize, end: usize) -> bool {
    span.out_len > 0 && span.out < end && span.out + span.out_len > start
}

fn expanded_out(spans: &[Span], start: usize, end: usize) -> (usize, usize) {
    let mut lo = start;
    let mut hi = end;
    for span in spans.iter().filter(|s| overlaps(s, start, end) && !s.direct) {
        lo = lo.min(span.out);
        hi = hi.max(span.out + span.out_len);
    }
    (lo, hi)
}

/// `at_start` : position source du bord gauche. Un bloc entièrement couvert
/// emporte la syntaxe invisible qui le précède (`# `, `**`).
fn boundary(source: &str, spans: &[Span], pos: usize, at_start: bool, out_hi: usize) -> usize {
    let mut at = 0usize;
    for span in spans {
        if span.out > pos {
            break;
        }
        if span.out_len == 0 {
            // La syntaxe posée sur le bord droit appartient au bloc qui suit.
            if !at_start && span.out == pos {
                break;
            }
            at = span.src + span.src_len;
            continue;
        }
        let end = span.out + span.out_len;
        if pos < span.out {
            break;
        }
        if pos < end || (at_start && pos == span.out) {
            if at_start && pos <= span.out && end <= out_hi {
                // Syntaxe collée devant ce bloc (les plages de longueur nulle
                // qui viennent d'être vues et qui finissent où il commence).
                return prefix_src(spans, span).unwrap_or(span.src);
            }
            if pos <= span.out {
                return span.src;
            }
            if pos >= end {
                at = span.src + span.src_len;
                continue;
            }
            if span.direct {
                return span.src + byte_of(source, span, pos - span.out);
            }
            return span.src + span.src_len;
        }
        if pos == end {
            at = span.src + span.src_len;
        }
    }
    at.min(source.len())
}

fn prefix_src(spans: &[Span], content: &Span) -> Option<usize> {
    let mut start = None;
    for span in spans {
        if span.out > content.out {
            break;
        }
        if span.out_len == 0 && span.out == content.out && span.src + span.src_len == content.src {
            if start.is_none() {
                start = Some(span.src);
            }
        } else if span.out_len > 0 && span.out == content.out && !std::ptr::eq(span, content) {
            start = None;
        }
    }
    start
}

fn insertion_byte(source: &str, spans: &[Span], mut pos: usize) -> usize {
    let mut at = 0usize;
    for span in spans {
        if span.out > pos {
            break;
        }
        if span.out_len == 0 {
            at = span.src + span.src_len;
            continue;
        }
        let end = span.out + span.out_len;
        if pos < end {
            // Devant ou dans une décoration : écrire après elle.
            if span.kind != Kind::Text && pos >= span.out {
                pos = end;
                at = span.src + span.src_len;
                continue;
            }
            if pos <= span.out {
                return before_escape(source, span.src);
            }
            if span.direct {
                return span.src + byte_of(source, span, pos - span.out);
            }
            return if pos + 1 >= end { span.src + span.src_len } else { span.src };
        }
        at = span.src + span.src_len;
    }
    at.min(source.len())
}

/// Le `\\` d'un échappement n'est pas affiché : écrire devant lui, pas après,
/// sinon il échapperait le texte tapé.
fn before_escape(source: &str, at: usize) -> usize {
    let slashes = source[..at].bytes().rev().take_while(|&b| b == b'\\').count();
    let escaped = source[at..].bytes().next().is_some_and(|b| b.is_ascii_punctuation());
    if slashes % 2 == 1 && escaped { at - 1 } else { at }
}

fn byte_of(source: &str, span: &Span, utf16: usize) -> usize {
    let slice = &source[span.src..span.src + span.src_len];
    let mut n = 0usize;
    for (b, c) in slice.char_indices() {
        if n >= utf16 {
            return b;
        }
        n += c.len_utf16();
    }
    slice.len()
}

fn in_code(spans: &[Span], pos: usize) -> bool {
    let mut code = false;
    for span in spans {
        if span.out > pos {
            break;
        }
        if span.out_len == 0 {
            continue;
        }
        let end = span.out + span.out_len;
        if pos < end || pos == span.out {
            return span.code;
        }
        if pos == end {
            code = span.code;
        }
    }
    code
}

fn is_structural(c: char) -> bool {
    c.is_whitespace() || c == '\u{a0}' || c == '\u{fffc}' || c == '\u{2028}'
}

/// Octet de la source où tombe une position UTF-16 du rendu.
pub fn source_byte(source: &str, spans: &[Span], pos: usize) -> usize {
    insertion_byte(source, spans, pos)
}

/// Coche ou décoche la case affichée à `at` (UTF-16). `None` si ce n'en est pas une.
pub fn toggle_task(source: &str, spans: &[Span], at: usize) -> Option<String> {
    let span = spans.iter().find(|s| s.kind == Kind::Marker && s.out <= at && at < s.out + s.out_len)?;
    // Avant la case, il n'y a que la syntaxe de bloc : citation, puce, numéro.
    let rest = source
        .get(span.src..)?
        .trim_start_matches(|c: char| c.is_ascii_digit() || "->*+.) \t".contains(c));
    let mark = match rest.get(..3)? {
        "[ ]" => "x",
        "[x]" | "[X]" => " ",
        _ => return None,
    };
    // `- [x](lien)` est une puce suivie d'un lien, pas une case.
    if !rest[3..].chars().next().is_none_or(char::is_whitespace) {
        return None;
    }
    let inside = source.len() - rest.len() + 1;
    let mut out = source.to_owned();
    out.replace_range(inside..inside + 1, mark);
    Some(out)
}

/// Plage de la source couverte par une sélection du rendu. La fin s'arrête au
/// bout du texte choisi, sans avaler les marques fermantes (`**`, `](…)`).
pub fn selection_bytes(source: &str, spans: &[Span], start: usize, end: usize) -> (usize, usize) {
    let lo = insertion_byte(source, spans, start);
    if end <= start {
        return (lo, lo);
    }
    let hi = spans
        .iter()
        .rfind(|s| s.kind == Kind::Text && s.out_len > 0 && s.out < end)
        .map_or(lo, |s| {
            if s.direct && end < s.out + s.out_len {
                s.src + byte_of(source, s, end - s.out)
            } else {
                s.src + s.src_len
            }
        });
    (lo, hi.max(lo))
}

/// Curseur du rendu correspondant à un octet de la source, après re-rendu.
pub fn caret_utf16(source: &str, spans: &[Span], src_byte: usize) -> usize {
    let src_byte = src_byte.min(source.len());
    let mut at = 0usize;
    for span in spans {
        if span.src > src_byte {
            break;
        }
        if span.out_len == 0 {
            at = span.out;
            continue;
        }
        let src_end = span.src + span.src_len;
        if src_byte < src_end || (span.src_len == 0 && span.src == src_byte) {
            if src_byte <= span.src {
                return span.out;
            }
            if span.direct {
                return span.out + source[span.src..src_byte].encode_utf16().count();
            }
            return if src_byte >= src_end { span.out + span.out_len } else { span.out };
        }
        if src_byte == src_end {
            at = span.out + span.out_len;
        }
    }
    at
}

pub fn byte_to_utf16(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].encode_utf16().count()
}

pub fn utf16_to_byte(s: &str, utf16: usize) -> usize {
    let mut n = 0usize;
    for (b, c) in s.char_indices() {
        if n >= utf16 {
            return b;
        }
        n += c.len_utf16();
    }
    s.len()
}

/// Borne d'un remplacement entre deux textes : (début, fin ancienne, fin nouvelle), en octets.
pub fn splice_bounds(old: &str, new: &str) -> (usize, usize, usize) {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut i = 0usize;
    while i < ob.len() && i < nb.len() && ob[i] == nb[i] {
        i += 1;
    }
    while i > 0 && !old.is_char_boundary(i) {
        i -= 1;
    }
    let mut o = ob.len();
    let mut n = nb.len();
    while o > i && n > i && ob[o - 1] == nb[n - 1] {
        o -= 1;
        n -= 1;
    }
    while o < ob.len() && !old.is_char_boundary(o) {
        o += 1;
    }
    while n < nb.len() && !new.is_char_boundary(n) {
        n += 1;
    }
    (i, o, n)
}

fn utf16_slice(s: &str, start: usize, end: usize) -> String {
    if end <= start {
        return String::new();
    }
    String::from_utf16_lossy(&s.encode_utf16().skip(start).take(end - start).collect::<Vec<_>>())
}

/// Entrée dans la vue source : poursuit la liste, ou en sort sur un élément vide.
/// `None` quand un simple saut de ligne convient.
pub fn source_return(source: &str, at: usize) -> Option<Applied> {
    let line_start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = source[at..].find('\n').map_or(source.len(), |i| at + i);
    let line = &source[line_start..line_end];
    // Une liste citée se poursuit dans sa citation.
    let quote = line.len() - line.trim_start_matches(['>', ' ']).len();
    let quote = if line[..quote].contains('>') { quote } else { 0 };
    let rest = &line[quote..];
    let marker = marker_len(rest)?;
    // Devant la puce, Entrée ne fait que pousser la ligne.
    if at < line_start + quote + marker || is_rule(rest) || in_code_block(source, at) {
        return None;
    }
    if rest[marker..].trim().is_empty() {
        return Some(splice(source, line_start + quote, line_end, ""));
    }
    let next = continuation(rest, at - line_start - quote)?;
    Some(splice(source, at, at, &format!("\n{}{next}", &line[..quote])))
}

/// `- - -` et `* * *` sont des filets, pas des puces.
fn is_rule(line: &str) -> bool {
    let marks: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && matches!(marks[0], '-' | '*') && marks.iter().all(|&c| c == marks[0])
}

fn in_code_block(source: &str, at: usize) -> bool {
    use pulldown_cmark::{Event, Parser, Tag};
    Parser::new(source).into_offset_iter().any(|(event, range)| {
        matches!(event, Event::Start(Tag::CodeBlock(_)))
            && range.start < at
            && at <= range.start + source[range].trim_end().len()
    })
}

fn empty_item(source: &str, at: usize) -> Option<(usize, usize)> {
    let line_start = source[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = source[at..].find('\n').map(|i| at + i).unwrap_or(source.len());
    let line = &source[line_start..line_end];
    let marker = marker_len(line)?;
    if line[marker..].trim().is_empty() {
        Some((line_start, line_start + marker))
    } else {
        None
    }
}

fn continuation(source: &str, at: usize) -> Option<String> {
    let line_start = source[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = source[at..].find('\n').map(|i| at + i).unwrap_or(source.len());
    // Entrée au milieu d'un élément : on continue quand même la liste.
    let line = &source[line_start..line_end];
    let marker = marker_len(line)?;
    let raw = &line[..marker];
    let indent = raw.len() - raw.trim_start().len();
    let body = raw.trim_start();
    if let Some(bullet) = body.chars().next().filter(|c| matches!(c, '-' | '*' | '+'))
        && body.contains('[')
    {
        return Some(format!("{:indent$}{bullet} [ ] ", "", indent = indent));
    }
    if let Some(n) = numbered(body) {
        return Some(format!("{:indent$}{}. ", "", n + 1, indent = indent));
    }
    Some(raw.to_owned())
}

fn marker_len(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let rest = &line[i..];
    for prefix in ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "* [X] ", "+ [ ] ", "+ [x] ", "+ [X] "] {
        if rest.starts_with(prefix) {
            return Some(i + prefix.len());
        }
    }
    if let Some(c) = rest.chars().next()
        && matches!(c, '-' | '*' | '+')
        && rest[c.len_utf8()..].starts_with(' ')
    {
        return Some(i + c.len_utf8() + 1);
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        return Some(i + digits + 2);
    }
    None
}

fn numbered(body: &str) -> Option<u64> {
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && body[digits..].starts_with(". ") {
        body[..digits].parse().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{self, Document};

    fn doc(source: &str) -> (String, Document) {
        (source.to_owned(), render::render(source))
    }

    #[test]
    fn a_rendered_selection_stops_before_closing_markers() {
        let (source, d) = doc("un **mot** et [site](u)\n");
        for word in ["mot", "site"] {
            // Texte ASCII : octets et unités UTF-16 coïncident.
            let at = d.text.find(word).unwrap();
            let (lo, hi) = selection_bytes(&source, &d.spans, at, at + word.len());
            assert_eq!(&source[lo..hi], word);
        }
    }

    /// Source après un clic sur la `n`-ième case affichée.
    fn click_box(source: &str, n: usize) -> Option<String> {
        let (_, d) = doc(source);
        let at = d.text.encode_utf16().enumerate().filter(|&(_, u)| u == 0x2610 || u == 0x2611).nth(n)?.0;
        toggle_task(source, &d.spans, at)
    }

    #[test]
    fn a_click_toggles_the_matching_box() {
        for (before, n, after) in [
            ("- [ ] a\n- [x] b\n", 0, "- [x] a\n- [x] b\n"),
            ("- [ ] a\n- [x] b\n", 1, "- [ ] a\n- [ ] b\n"),
            // Liste aérée, citation, liste numérotée, imbrication, texte accentué.
            ("- [ ] é\n\n- [ ] à\n", 1, "- [ ] é\n\n- [x] à\n"),
            ("> 1. [X] a\n", 0, "> 1. [ ] a\n"),
            ("- [ ] a\n    - [ ] **b**\n", 1, "- [ ] a\n    - [x] **b**\n"),
            ("- [ ] \n", 0, "- [x] \n"),
        ] {
            assert_eq!(click_box(before, n).as_deref(), Some(after), "{before:?}");
        }
    }

    #[test]
    fn only_a_box_can_be_toggled() {
        let (source, d) = doc("- [x](u) puce\n- ☐ texte\n");
        for at in 0..d.text.encode_utf16().count() {
            assert_eq!(toggle_task(&source, &d.spans, at), None, "position {at}");
        }
    }

    fn type_at(source: &str, needle: &str, repl: &str) -> String {
        let (_, d) = doc(source);
        let utf16: Vec<u16> = d.text.encode_utf16().collect();
        let needle16: Vec<u16> = needle.encode_utf16().collect();
        let at = utf16.windows(needle16.len()).position(|w| w == needle16).unwrap();
        let applied = apply(source, &d.text, &d.spans, at, at, repl);
        applied.source
    }

    #[test]
    fn typing_in_a_word_updates_the_source() {
        let source = "Hello\n";
        let (_, d) = doc(source);
        // Après « He ».
        let applied = apply(source, &d.text, &d.spans, 2, 2, "X");
        assert_eq!(applied.source, "HeXllo\n");
        let again = render::render(&applied.source);
        let caret = caret_utf16(&applied.source, &again.spans, applied.caret);
        assert_eq!(utf16_slice(&again.text, caret - 1, caret), "X");
    }

    #[test]
    fn typing_inside_bold_stays_inside_the_markers() {
        let source = "a **bold** b\n";
        assert_eq!(type_at(source, "bold", "X"), "a **Xbold** b\n");
    }

    #[test]
    fn return_splits_a_paragraph() {
        let source = "Hello\n";
        let (_, d) = doc(source);
        // Juste après « Hello », avant le saut de ligne affiché.
        let at = "Hello".encode_utf16().count();
        let applied = apply(source, &d.text, &d.spans, at, at, "\n");
        let again = render::render(&applied.source);
        assert!(again.text.starts_with("Hello\n"), "{}", again.text);
        assert!(applied.source.contains("\n\n"), "{}", applied.source);
    }

    #[test]
    fn return_in_code_is_a_single_newline() {
        let source = "```\nlet x;\n```\n";
        let (_, d) = doc(source);
        let needle = "let x;";
        let utf16: Vec<u16> = d.text.encode_utf16().collect();
        let needle16: Vec<u16> = needle.encode_utf16().collect();
        let at = utf16.windows(needle16.len()).position(|w| w == needle16).unwrap() + needle16.len();
        let applied = apply(source, &d.text, &d.spans, at, at, "\n");
        assert!(applied.source.contains("let x;\n"), "{:?}", applied.source);
        assert!(!applied.source.contains("\n\n\n"), "{:?}", applied.source);
    }

    #[test]
    fn return_continues_a_list_and_an_empty_item_exits() {
        let source = "- un\n- deux\n";
        let continued = type_at(source, "deux", "\n");
        // Le curseur est au début de « deux » : Entrée insère avant, donc un nouvel élément.
        assert!(continued.contains("- "), "{continued}");
        let empty = "- \n";
        let (_, d) = doc(empty);
        let at = d.text.encode_utf16().count().saturating_sub(1);
        let applied = apply(empty, &d.text, &d.spans, at, at, "\n");
        assert!(!applied.source.contains("- "), "{:?}", applied.source);
    }

    /// `‸` marque le curseur.
    fn enter(marked: &str) -> Option<String> {
        let at = marked.find('‸').unwrap();
        let applied = source_return(&marked.replace('‸', ""), at)?;
        let mut out = applied.source;
        out.insert(applied.caret, '‸');
        Some(out)
    }

    #[test]
    fn return_in_the_source_continues_lists() {
        let cases = [
            ("- un‸", "- un\n- ‸"),
            ("* un‸deux\n", "* un\n* ‸deux\n"),
            ("  9. neuf‸", "  9. neuf\n  10. ‸"),
            ("- [x] fait‸", "- [x] fait\n- [ ] ‸"),
            ("> - cité‸", "> - cité\n> - ‸"),
            ("- un\n- ‸\nfin", "- un\n‸\nfin"),
            ("- [ ] ‸", "‸"),
            ("> 1. ‸", "> ‸"),
        ];
        for (before, after) in cases {
            assert_eq!(enter(before).as_deref(), Some(after), "{before:?}");
        }
    }

    #[test]
    fn return_elsewhere_stays_a_plain_newline() {
        for text in ["texte‸", "‸- un", "-‸ un", "* * *‸", "```\n- a‸\n```\n", "-5 degrés‸"] {
            assert_eq!(enter(text), None, "{text:?}");
        }
    }

    #[test]
    fn deleting_the_paragraph_break_keeps_a_soft_break() {
        let source = "Hello\n\nWorld\n";
        let (_, d) = doc(source);
        let utf16: Vec<u16> = d.text.encode_utf16().collect();
        let nl = utf16.iter().position(|c| *c == u16::from(b'\n')).unwrap();
        let applied = apply(source, &d.text, &d.spans, nl, nl + 1, "");
        let again = render::render(&applied.source);
        assert_eq!(again.text, "Hello World\n");
    }

    #[test]
    fn typing_next_to_a_decoration_keeps_the_syntax() {
        let insert = |source: &str, at: usize| {
            let (_, d) = doc(source);
            apply(source, &d.text, &d.spans, at, at, "x").source
        };
        assert_eq!(insert("- un\n", 0), "- xun\n");
        assert_eq!(insert("- [ ] faire\n", 0), "- [ ] xfaire\n");
        assert_eq!(insert("```rust\nfn a() {}\n```\n", 0), "```rust\nxfn a() {}\n```\n");
        assert_eq!(insert("a\n\n---\n\nfin\n", 2), "a\n\n---\n\nxfin\n");
    }

    #[test]
    fn deleting_a_decoration_removes_its_syntax_or_nothing() {
        let erase = |source: &str, at: usize| {
            let (_, d) = doc(source);
            apply(source, &d.text, &d.spans, at, at + 1, "").source
        };
        // La tabulation après la puce : ce qu'efface Retour arrière en début d'élément.
        assert_eq!(erase("- un\n", 1), "un\n");
        let code = "```rust\nfn a() {}\n```\n";
        assert_eq!(erase(code, 1), code);
    }

    #[test]
    fn typing_lands_where_the_caret_is() {
        assert_eq!(type_at("avant\n\n    x = 1\n    y = 2\n", "= 2", "z"), "avant\n\n    x = 1\n    y z= 2\n");
        assert_eq!(type_at("- a\n\n  ```\n  let b;\n  ```\n", "b;", "z"), "- a\n\n  ```\n  let zb;\n  ```\n");
        assert_eq!(type_at("<div>bloc</div>\n", "oc", "z"), "<div>blzoc</div>\n");
        assert_eq!(type_at("a \\* b\n", "* b", "x"), "a x\\* b\n");
        assert_eq!(type_at("| a |\n|---|\n| x\\|y |\n", "|y", "z"), "| a |\n|---|\n| xz\\|y |\n");
    }

    #[test]
    fn typing_after_the_last_line_starts_a_new_block() {
        for source in ["Hello\n", "| a |\n|---|\n| 1 |\n"] {
            let (_, d) = doc(source);
            let end = d.text.encode_utf16().count();
            assert_eq!(apply(source, &d.text, &d.spans, end, end, "x").source, format!("{source}\nx"));
        }
    }

    #[test]
    fn splice_bounds_are_char_aligned() {
        assert_eq!(splice_bounds("été", "éta"), (3, 5, 4));
        assert_eq!(splice_bounds("abc", "abc"), (3, 3, 3));
        assert_eq!(splice_bounds("abc", "aXc"), (1, 2, 2));
    }
}
