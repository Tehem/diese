//! Markdown -> texte plat + plages de style, en une seule passe.
//! Aucune dépendance à AppKit : testable et mesurable isolément.

use crate::highlight::{self, Token};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::ops::Range;

/// Conteneur visuel (devient un `NSTextBlock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Block {
    Quote(u32),
    Code(u32),
    Rule(u32),
    Cell { table: u32, row: u32, col: u16, cols: u16, header: bool },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Style de paragraphe.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Para {
    /// 0 = texte courant, 1..=6 = titre.
    pub heading: u8,
    pub code: bool,
    /// Texte source affiché tel quel.
    pub raw: bool,
    /// Profondeur de liste.
    pub list: u8,
    /// Premier paragraphe d'un élément de liste (porte la puce).
    pub marker: bool,
    pub tight: bool,
    pub align: Align,
    pub blocks: Vec<Block>,
}

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
pub const CODE: u8 = 8;
pub const DIM: u8 = 16;
pub const SUPER: u8 = 32;

/// Nature d'une plage, pour l'édition dans le rendu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Puce, case ou filet : y taper écrit après, l'effacer retire la syntaxe.
    Marker,
    /// Étiquette calculée (langage, note) : on ne la modifie pas depuis le rendu.
    Label,
}

/// Correspondance entre le texte affiché et la source Markdown.
/// Les positions affichées sont en UTF-16, les positions source en octets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub out: usize,
    pub out_len: usize,
    pub src: usize,
    pub src_len: usize,
    /// Le texte affiché est exactement `source[src..src + src_len]`.
    pub direct: bool,
    /// À l'intérieur d'un bloc de code : Entrée insère un seul saut de ligne.
    pub code: bool,
    pub kind: Kind,
}

/// Plage de texte homogène. Les longueurs sont en unités UTF-16 (celles de `NSString`).
#[derive(Debug)]
pub struct Run {
    pub start: usize,
    pub len: usize,
    pub para: u32,
    pub flags: u8,
    /// Couleur syntaxique, dans les blocs de code.
    pub token: Token,
    pub link: Option<u32>,
    pub image: Option<u32>,
}

/// Entrée du sommaire.
#[derive(Debug)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    /// Position UTF-16 dans le texte affiché.
    pub pos: usize,
}

#[derive(Default)]
pub struct Document {
    pub headings: Vec<Heading>,
    pub text: String,
    pub runs: Vec<Run>,
    pub paras: Vec<Para>,
    pub links: Vec<String>,
    pub images: Vec<String>,
    /// Couverture de la source, dans l'ordre. Vide pour le texte brut.
    pub spans: Vec<Span>,
    /// (position UTF-16, ligne du fichier source), par positions croissantes.
    pub lines: Vec<(usize, u32)>,
    /// Ancre -> position UTF-16 du titre.
    pub anchors: HashMap<String, usize>,
}

struct List {
    next: Option<u64>,
    tight: bool,
}

struct CodeBuf {
    lang: String,
    text: String,
    /// Morceaux livrés par l'analyseur : (début dans `text`, plage source).
    /// L'indentation d'un bloc en retrait ou imbriqué tombe entre eux.
    pieces: Vec<(usize, Range<usize>)>,
    line: u32,
    src_start: usize,
    src_end: usize,
}

struct Builder<'a> {
    source: &'a str,
    doc: Document,
    para_ids: HashMap<Para, u32>,
    len16: usize,
    /// Le paragraphe courant a du contenu non terminé par '\n'.
    open: bool,
    para: Para,
    blocks: Vec<Block>,
    lists: Vec<List>,
    marker: Option<String>,
    /// Début de l'élément de liste courant (`- `, `1. `), pas encore émis.
    item_at: Option<usize>,
    /// Fin connue de la puce (début d'un bloc de code dans l'élément).
    marker_limit: Option<usize>,
    /// Marqueur ou ligne de langage dont la fin source sera connue plus tard.
    patch: Option<usize>,
    /// Octets de source déjà couverts par `spans`.
    covered: usize,
    /// Fin de l'événement `End` en cours, pour rattacher le saut de ligne.
    closing: Option<usize>,
    /// Plage source de l'événement en cours.
    src: Range<usize>,
    bold: u32,
    italic: u32,
    strike: u32,
    dim: u32,
    link: Option<u32>,
    next_block: u32,
    heading: Option<(usize, usize)>,
    slugs: HashMap<String, u32>,
    aligns: Vec<Alignment>,
    table: u32,
    row: u32,
    col: u16,
    in_head: bool,
    in_code: bool,
    in_meta: bool,
    /// Bloc HTML en cours : il arrive ligne par ligne.
    html: Option<String>,
    html_at: Range<usize>,
    html_line: u32,
    /// Bloc de code en cours. Il est coloré en une fois : un commentaire
    /// peut courir sur plusieurs lignes.
    code: Option<CodeBuf>,
    /// Début de la balise ouvrante (```` ``` ````), pour la ligne de langage.
    fence_at: usize,
    token: Token,
    /// Ligne source de l'événement en cours (à partir de 1).
    line: u32,
    /// Image en cours : url, texte alternatif, plage source.
    image: Option<(String, String, Range<usize>)>,
}

impl Builder<'_> {
    fn id(&mut self) -> u32 {
        self.next_block += 1;
        self.next_block
    }

    fn intern(&mut self, para: Para) -> u32 {
        if let Some(&i) = self.para_ids.get(&para) {
            return i;
        }
        let i = self.doc.paras.len() as u32;
        self.doc.paras.push(para.clone());
        self.para_ids.insert(para, i);
        i
    }

    fn flags(&self) -> u8 {
        let mut f = 0;
        if self.bold > 0 || self.in_head {
            f |= BOLD;
        }
        if self.italic > 0 {
            f |= ITALIC;
        }
        if self.strike > 0 {
            f |= STRIKE;
        }
        if self.dim > 0 {
            f |= DIM;
        }
        f
    }

    fn raw(&mut self, s: &str, flags: u8, link: Option<u32>, image: Option<u32>) {
        if s.is_empty() {
            return;
        }
        let n: usize = s.chars().map(char::len_utf16).sum();
        let para = self.intern(self.para.clone());
        match self.doc.runs.last_mut() {
            Some(r) if r.para == para && r.flags == flags && r.token == self.token && r.link == link && r.image.is_none() && image.is_none() => {
                r.len += n
            }
            _ => self.doc.runs.push(Run { start: self.len16, len: n, para, flags, token: self.token, link, image }),
        }
        self.doc.text.push_str(s);
        self.map_line(self.len16, self.line);
        // Un bloc de code peut livrer plusieurs lignes d'un coup.
        if self.in_code || self.in_meta {
            let mut pos = self.len16;
            let mut line = self.line;
            for piece in s.split_inclusive('\n') {
                self.map_line(pos, line);
                pos += piece.chars().map(char::len_utf16).sum::<usize>();
                line += u32::from(piece.ends_with('\n'));
            }
        }
        self.len16 += n;
        self.open = !s.ends_with('\n');
    }

    fn add_span(&mut self, out: usize, out_len: usize, src: usize, src_len: usize, direct: bool) {
        if out_len == 0 && src_len == 0 {
            return;
        }
        self.doc.spans.push(Span { out, out_len, src, src_len, direct, code: self.in_code, kind: Kind::Text });
    }

    /// Texte produit par Dièse, sans équivalent mot pour mot dans la source.
    fn decoration(&mut self, out_len: usize, src: usize, src_len: usize, kind: Kind) {
        self.add_span(self.len16, out_len, src, src_len, false);
        if let Some(span) = self.doc.spans.last_mut() {
            span.kind = kind;
        }
    }

    /// Complète le marqueur ou la ligne de langage dont la fin vient d'être connue.
    fn patch_to(&mut self, until: usize) {
        let Some(i) = self.patch.take() else { return };
        let span = &mut self.doc.spans[i];
        if until >= span.src {
            span.src_len = until - span.src;
            self.covered = self.covered.max(until);
        }
    }

    /// Source non affichée (balises, `**`, `|`) : elle reste au curseur courant.
    fn hole(&mut self, until: usize) {
        self.patch_to(until);
        if until <= self.covered {
            return;
        }
        let len = until - self.covered;
        if let Some(last) = self.doc.spans.last_mut()
            && last.out_len == 0
            && last.out == self.len16
            && last.src + last.src_len == self.covered
        {
            last.src_len += len;
        } else {
            self.add_span(self.len16, 0, self.covered, len, false);
        }
        self.covered = until;
    }

    /// Écrit `s` en le rattachant à `range`. Les échappements restent éditables.
    fn mapped(&mut self, s: &str, flags: u8, link: Option<u32>, image: Option<u32>, range: Range<usize>) {
        if range.start > self.covered {
            self.hole(range.start);
        } else {
            self.patch_to(range.start);
        }
        let slice = &self.source[range.start..range.end.min(self.source.len())];
        if slice == s {
            self.add_span(self.len16, utf16_len(s), range.start, slice.len(), true);
        } else if !s.is_empty() && slice.match_indices(s).nth(1).is_none() && let Some(at) = slice.find(s) {
            // La plage de l'événement déborde (`code`, balise) : la syntaxe
            // autour du texte reste invisible et le texte, lui, est direct.
            if at > 0 {
                self.add_span(self.len16, 0, range.start, at, false);
            }
            let u = utf16_len(s);
            self.add_span(self.len16, u, range.start + at, s.len(), true);
            let after = slice.len() - at - s.len();
            if after > 0 {
                self.add_span(self.len16 + u, 0, range.start + at + s.len(), after, false);
            }
        } else {
            self.align(s, range.start, slice);
        }
        self.raw(s, flags, link, image);
        self.covered = self.covered.max(range.end);
    }

    fn align(&mut self, rendered: &str, base: usize, slice: &str) {
        let mut out = self.len16;
        let mut si = 0usize;
        let mut ri = 0usize;
        while ri < rendered.len() && si < slice.len() {
            let rc = rendered[ri..].chars().next().unwrap_or('\0');
            let rlen = rc.len_utf8().max(1);
            if slice[si..].starts_with(rc) {
                let (start_si, start_out) = (si, out);
                while ri < rendered.len() && si < slice.len() {
                    let c = rendered[ri..].chars().next().unwrap_or('\0');
                    if !slice[si..].starts_with(c) {
                        break;
                    }
                    si += c.len_utf8();
                    ri += c.len_utf8();
                    out += c.len_utf16();
                }
                self.add_span(start_out, out - start_out, base + start_si, si - start_si, true);
                continue;
            }
            if slice.as_bytes()[si] == b'\\' && slice[si + 1..].starts_with(rc) {
                let slen = 1 + rc.len_utf8();
                let u = rc.len_utf16();
                self.add_span(out, u, base + si, slen, false);
                si += slen;
                ri += rlen;
                out += u;
                continue;
            }
            if let Some((se, produced)) = html_entity(&slice[si..])
                && rendered[ri..].starts_with(produced)
            {
                let u = utf16_len(produced);
                self.add_span(out, u, base + si, se, false);
                si += se;
                ri += produced.len();
                out += u;
                continue;
            }
            break;
        }
        if ri < rendered.len() || si < slice.len() {
            self.add_span(out, utf16_len(&rendered[ri..]), base + si, slice.len() - si, false);
        }
    }

    fn map_line(&mut self, pos: usize, line: u32) {
        if self.doc.lines.last().is_none_or(|&(p, l)| p < pos && l != line) {
            self.doc.lines.push((pos, line));
        }
    }

    /// Ouvre un nouveau paragraphe (termine le précédent).
    fn start_para(&mut self, heading: u8, code: bool) {
        self.end_para();
        let marker = self.marker.take();
        self.para = Para {
            heading,
            code,
            raw: false,
            list: self.lists.len().min(12) as u8,
            marker: marker.is_some(),
            tight: self.lists.last().is_some_and(|l| l.tight),
            align: Align::Left,
            blocks: self.blocks.clone(),
        };
        if let Some(m) = marker {
            let start = self.item_at.take().unwrap_or(self.covered);
            if start > self.covered {
                self.hole(start);
            }
            let flags = if m.starts_with(['☐', '☑']) { 0 } else { DIM };
            let text = format!("{m}\t");
            let end = self.marker_limit.take().filter(|&e| e >= start);
            let src_len = end.map_or(0, |e| e - start);
            self.decoration(utf16_len(&text), start, src_len, Kind::Marker);
            if src_len == 0 {
                self.patch = Some(self.doc.spans.len() - 1);
            } else {
                self.covered = start + src_len;
            }
            self.raw(&text, flags, None, None);
        }
        self.marker_limit = None;
        // Ouvert même sans contenu : le texte qui suit garde ce style.
        self.open = true;
    }

    fn end_para(&mut self) {
        if !self.open {
            return;
        }
        // La puce d'un élément vide s'arrête avant le saut de ligne final.
        if let Some(end) = self.closing {
            let end = end.min(self.source.len());
            let nl = self.source[..end].bytes().rev().take_while(|&b| b == b'\n').count();
            self.patch_to(end.saturating_sub(nl));
        }
        let end = self.closing.filter(|&e| e > self.covered && e <= self.source.len());
        if let Some(end) = end {
            let hole = &self.source[self.covered..end];
            if !hole.is_empty() && hole.bytes().all(|b| b == b'\n') {
                self.add_span(self.len16, 1, self.covered, hole.len(), hole == "\n");
                self.covered = end;
            } else {
                self.add_span(self.len16, 1, self.covered, 0, false);
            }
        } else {
            self.add_span(self.len16, 1, self.covered, 0, false);
        }
        self.raw("\n", 0, None, None);
    }

    fn inline_at(&mut self, s: &str, extra: u8, range: Range<usize>) {
        if !self.open {
            self.start_para(0, false);
        }
        let flags = self.flags() | extra;
        if range.is_empty() {
            self.raw(s, flags, self.link, None);
        } else {
            self.mapped(s, flags, self.link, None, range);
        }
    }

    fn link_id(&mut self, url: &str) -> u32 {
        self.doc.links.push(url.to_owned());
        (self.doc.links.len() - 1) as u32
    }

    /// Écrit le bloc de code, jeton par jeton. Chaque ligne est un paragraphe.
    fn flush_code(&mut self) {
        let Some(buf) = self.code.take() else { return };
        self.line = buf.line;
        if buf.text.is_empty() {
            return;
        }
        self.hole(buf.src_start);
        let aligned = buf.pieces.iter().enumerate().all(|(i, (at, range))| {
            let end = buf.pieces.get(i + 1).map_or(buf.text.len(), |p| p.0);
            self.source.get(range.clone()) == buf.text.get(*at..end)
        });
        if !aligned {
            self.add_span(self.len16, utf16_len(&buf.text), buf.src_start, buf.src_end.saturating_sub(buf.src_start), false);
            self.covered = self.covered.max(buf.src_end);
        }
        let mut done = 0;
        for (start, end, token) in highlight::highlight(&buf.lang, &buf.text) {
            self.code_piece(&buf, done..start, Token::Plain, aligned);
            self.code_piece(&buf, start..end, token, aligned);
            done = end;
        }
        self.code_piece(&buf, done..buf.text.len(), Token::Plain, aligned);
    }

    fn code_piece(&mut self, buf: &CodeBuf, part: Range<usize>, token: Token, aligned: bool) {
        let piece = &buf.text[part.clone()];
        self.token = token;
        if aligned {
            for (at, range) in &buf.pieces {
                let lo = part.start.max(*at);
                let hi = part.end.min(at + range.len());
                if lo >= hi {
                    continue;
                }
                let out = self.len16 + utf16_len(&buf.text[part.start..lo]);
                let src = range.start + (lo - at);
                if src > self.covered {
                    self.add_span(out, 0, self.covered, src - self.covered, false);
                }
                self.add_span(out, utf16_len(&buf.text[lo..hi]), src, hi - lo, true);
                self.covered = src + (hi - lo);
            }
        }
        self.raw(piece, CODE, None, None);
        self.token = Token::Plain;
        self.line += piece.matches('\n').count() as u32;
    }

    fn start_code(&mut self) {
        let id = self.id();
        self.blocks.push(Block::Code(id));
        // La puce, s'il y en a une, s'arrête où le bloc commence.
        self.marker_limit = Some(self.fence_at);
        self.start_para(0, true);
        self.in_code = true;
    }

    fn end_code(&mut self) {
        self.flush_code();
        // La dernière ligne doit être terminée pour appartenir au bloc.
        if !self.doc.text.ends_with('\n') || self.doc.runs.last().is_none_or(|r| r.flags & CODE == 0) {
            self.add_span(self.len16, 1, self.covered, 0, false);
            self.raw("\n", CODE, None, None);
        }
        self.open = false;
        self.in_code = false;
        self.blocks.pop();
    }

    fn html_block(&mut self, html: &str, block: bool, range: Range<usize>) {
        let owned = strip_html(html);
        let text = if block { owned.trim() } else { owned.as_str() };
        if text.is_empty() {
            self.hole(range.end.min(self.source.len()));
            return;
        }
        if !self.open {
            self.start_para(0, false);
        }
        let text = text.replace('\n', "\u{2028}");
        let range = range.start..range.end.min(self.source.len());
        self.mapped(&text, self.flags(), self.link, None, range);
        if block {
            self.end_para();
        }
    }

    fn event(&mut self, event: Event) {
        let range = self.src.clone();
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                if let Some((_, alt, _)) = &mut self.image {
                    alt.push_str(&t);
                } else if self.in_code || self.in_meta {
                    let line = self.line;
                    let lang = if self.in_meta { "yaml" } else { "" };
                    let fresh = self.code.is_none();
                    let buf = self.code.get_or_insert_with(|| CodeBuf {
                        lang: lang.to_owned(),
                        text: String::new(),
                        pieces: Vec::new(),
                        line,
                        src_start: range.start,
                        src_end: range.start,
                    });
                    let empty = buf.text.is_empty();
                    if empty {
                        buf.src_start = range.start;
                    }
                    buf.pieces.push((buf.text.len(), range.clone()));
                    buf.text.push_str(&t);
                    buf.src_end = range.end;
                    if fresh || empty {
                        // La ligne de langage couvre la balise ouvrante, jusqu'au code.
                        self.patch_to(range.start);
                    }
                } else {
                    self.inline_at(&t, 0, range);
                }
            }
            Event::Code(t) => match &mut self.image {
                Some((_, alt, _)) => alt.push_str(&t),
                None => self.inline_at(&t, CODE, range),
            },
            Event::InlineMath(t) | Event::DisplayMath(t) => self.inline_at(&t, CODE, range),
            Event::Html(h) => {
                if let Some(buffer) = self.html.as_mut() {
                    buffer.push_str(&h);
                } else {
                    self.html_block(&h, true, range);
                }
            }
            Event::InlineHtml(h) => self.html_block(&h, false, range.clone()),
            Event::SoftBreak => {
                if !self.open {
                    self.start_para(0, false);
                }
                self.mapped(" ", self.flags(), self.link, None, range);
            }
            Event::HardBreak => {
                if !self.open {
                    self.start_para(0, false);
                }
                self.mapped("\u{2028}", self.flags(), self.link, None, range);
            }
            Event::Rule => {
                let id = self.id();
                self.blocks.push(Block::Rule(id));
                self.start_para(0, false);
                let text = "\u{00a0}\n";
                self.hole(range.start);
                self.decoration(utf16_len(text), range.start, range.len(), Kind::Marker);
                self.raw(text, 0, None, None);
                self.covered = self.covered.max(range.end);
                self.blocks.pop();
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "☑" } else { "☐" };
                // Liste aérée : la puce est déjà écrite, la case suit.
                if self.open {
                    let text = format!("{mark} ");
                    self.hole(range.start);
                    self.decoration(utf16_len(&text), range.start, range.len(), Kind::Marker);
                    self.raw(&text, 0, None, None);
                    self.covered = self.covered.max(range.end);
                } else {
                    self.marker = Some(mark.into());
                }
            }
            Event::FootnoteReference(name) => {
                let text = format!("[{name}]");
                if !self.open {
                    self.start_para(0, false);
                }
                self.hole(range.start);
                self.add_span(self.len16, utf16_len(&text), range.start, range.len(), false);
                self.raw(&text, SUPER | DIM, None, None);
                self.covered = self.covered.max(range.end);
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.start_para(0, false),
            Tag::Heading { level, .. } => {
                self.start_para(heading_level(level), false);
                self.heading = Some((self.len16, self.doc.text.len()));
            }
            Tag::BlockQuote(_) => {
                self.end_para();
                let id = self.id();
                self.blocks.push(Block::Quote(id));
                self.dim += 1;
            }
            Tag::CodeBlock(kind) => {
                self.fence_at = self.src.start;
                self.start_code();
                if let CodeBlockKind::Fenced(lang) = kind {
                    let lang = lang.split([' ', ',']).next().unwrap_or("");
                    if !lang.is_empty() {
                        let text = format!("{lang}\n");
                        // Complétée au premier morceau de code : elle couvre ```lang\n.
                        self.hole(self.fence_at);
                        self.decoration(utf16_len(&text), self.fence_at, 0, Kind::Label);
                        self.patch = Some(self.doc.spans.len() - 1);
                        self.raw(&text, CODE | DIM, None, None);
                        self.code = Some(CodeBuf {
                            lang: lang.to_owned(),
                            text: String::new(),
                            pieces: Vec::new(),
                            line: self.line + 1,
                            src_start: self.src.end,
                            src_end: self.src.end,
                        });
                    }
                }
            }
            Tag::MetadataBlock(_) => {
                self.fence_at = self.src.start;
                self.start_code();
                self.in_meta = true;
            }
            Tag::HtmlBlock => {
                self.end_para();
                self.html = Some(String::new());
                self.html_at = self.src.clone();
                self.html_line = self.line;
            }
            Tag::List(start) => {
                self.end_para();
                self.marker = None;
                self.lists.push(List { next: start, tight: true });
            }
            Tag::Item => {
                self.end_para();
                self.item_at = Some(self.src.start);
                let depth = self.lists.len();
                self.marker = Some(match self.lists.last_mut() {
                    Some(List { next: Some(n), .. }) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ => ["•", "◦", "▪"][(depth.max(1) - 1) % 3].to_owned(),
                });
            }
            Tag::Table(aligns) => {
                self.end_para();
                self.aligns = aligns;
                self.table = self.id();
                self.row = 0;
            }
            Tag::TableHead => {
                self.in_head = true;
                self.col = 0;
            }
            Tag::TableRow => self.col = 0,
            Tag::TableCell => {
                if self.source[self.src.start..].starts_with(' ') {
                    self.hole(self.src.start + 1);
                }
                self.blocks.push(Block::Cell {
                    table: self.table,
                    row: self.row,
                    col: self.col,
                    cols: self.aligns.len() as u16,
                    header: self.in_head,
                });
                self.start_para(0, false);
                self.para.list = 0;
                self.para.align = match self.aligns.get(self.col as usize) {
                    Some(Alignment::Center) => Align::Center,
                    Some(Alignment::Right) => Align::Right,
                    _ => Align::Left,
                };
                self.open = true;
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link = Some(self.link_id(&dest_url)),
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.into_string(), String::new(), self.src.clone()))
            }
            Tag::FootnoteDefinition(name) => {
                self.start_para(0, false);
                let text = format!("[{name}] ");
                let at = self.src.start;
                let head = &self.source[at..self.src.end.min(self.source.len())];
                let len = head.find("]:").map_or(0, |i| {
                    i + 2 + head[i + 2..].bytes().take_while(|&b| b == b' ').count()
                });
                self.hole(at);
                self.decoration(utf16_len(&text), at, len, Kind::Label);
                self.covered = self.covered.max(at + len);
                self.raw(&text, DIM, None, None);
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        self.closing = Some(self.src.end);
        match tag {
            TagEnd::Paragraph => {
                // Un paragraphe explicite dans une liste la rend « aérée ».
                self.end_para();
            }
            TagEnd::Heading(_) => {
                if let Some((pos, byte)) = self.heading.take() {
                    let title = self.doc.text[byte..].replace(['\u{fffc}', '\u{2028}', '\n'], " ");
                    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !title.is_empty() {
                        self.doc.headings.push(Heading { level: self.para.heading, title, pos });
                    }
                    let base = slug(&self.doc.text[byte..]);
                    let n = self.slugs.entry(base.clone()).or_insert(0);
                    let key = if *n == 0 { base } else { format!("{base}-{n}") };
                    *n += 1;
                    self.doc.anchors.insert(key, pos);
                }
                self.end_para();
            }
            TagEnd::BlockQuote(_) => {
                self.end_para();
                self.blocks.pop();
                self.dim -= 1;
            }
            TagEnd::CodeBlock => self.end_code(),
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take() {
                    self.line = self.html_line;
                    let range = std::mem::replace(&mut self.html_at, 0..0);
                    self.html_block(&html, true, range);
                }
            }
            TagEnd::MetadataBlock(_) => {
                self.in_meta = false;
                self.end_code();
            }
            TagEnd::List(_) => {
                self.end_para();
                self.lists.pop();
            }
            TagEnd::Item => {
                if self.marker.is_some() {
                    self.start_para(0, false);
                    self.open = true;
                }
                self.end_para();
            }
            TagEnd::TableHead => {
                self.in_head = false;
                self.row += 1;
            }
            TagEnd::TableRow => self.row += 1,
            TagEnd::TableCell => {
                self.add_span(self.len16, 1, self.covered, 0, false);
                self.raw("\n", self.flags(), None, None);
                self.blocks.pop();
                self.col += 1;
            }
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some((url, alt, range)) = self.image.take() {
                    self.image_run(url, &alt, range);
                }
            }
            _ => {}
        }
        let end = self.src.end;
        self.closing = None;
        // Ce que l'événement couvre et que le texte n'a pas pris (``` fermant, `**`).
        if end > self.covered && end <= self.source.len() {
            self.hole(end);
        }
    }

    fn image_run(&mut self, url: String, alt: &str, range: Range<usize>) {
        if !self.open {
            self.start_para(0, false);
        }
        self.hole(range.start);
        // Les images distantes ne sont jamais téléchargées : on affiche un lien.
        let emitted = if url.contains("://") && !url.starts_with("file://") || url.starts_with("data:") {
            let link = self.link.or_else(|| Some(self.link_id(&url)));
            let label = if alt.is_empty() { "image" } else { alt };
            let flags = self.flags();
            let text = format!("🖼 {label}");
            self.raw(&text, flags, link, None);
            text
        } else {
            let id = self.doc.images.len() as u32;
            self.doc.images.push(url);
            self.raw("\u{fffc}", 0, self.link, Some(id));
            "\u{fffc}".to_owned()
        };
        // Le caractère est déjà écrit : la plage commence avant lui.
        let out_len = utf16_len(&emitted);
        let out = self.len16 - out_len;
        self.add_span(out, out_len, range.start, range.end.saturating_sub(range.start), false);
        self.covered = self.covered.max(range.end);
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    level as u8
}

/// Ancre façon GitHub.
pub fn slug(title: &str) -> String {
    title
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// Retire les balises et commentaires HTML ; seul le texte est conservé.
fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let (end, width) = if rest.starts_with("<!--") {
            (rest.find("-->"), 3)
        } else {
            (rest.find('>'), 1)
        };
        let Some(end) = end else {
            // Balise ou commentaire à cheval sur plusieurs événements.
            return out;
        };
        let tag = rest[1..end].trim_start_matches('/').to_ascii_lowercase();
        if tag == "br" || tag.starts_with("br ") || tag.starts_with("br/") {
            out.push('\n');
        }
        rest = &rest[end + width..];
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

impl Document {
    /// Position du texte affiché où commence la ligne source (ou la suivante).
    pub fn pos_of_line(lines: &[(usize, u32)], line: u32) -> usize {
        let i = lines.partition_point(|&(_, l)| l < line);
        lines.get(i).or(lines.last()).map_or(0, |&(pos, _)| pos)
    }

    /// Ligne du fichier source correspondant à une position du texte affiché.
    pub fn line_at(lines: &[(usize, u32)], pos: usize) -> u32 {
        let i = lines.partition_point(|&(p, _)| p <= pos);
        lines.get(i.saturating_sub(1)).map_or(1, |&(_, line)| line)
    }
}

/// Le fichier tel quel, avec les mêmes repères (lignes, sommaire) que le rendu.
pub fn raw(source: &str, rendered: &Document) -> Document {
    let text = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut doc = Document {
        paras: vec![Para { code: true, raw: true, ..Para::default() }],
        ..Document::default()
    };
    let mut pos = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        doc.lines.push((pos, i as u32 + 1));
        pos += line.encode_utf16().count();
    }
    if pos > 0 {
        doc.runs.push(Run { start: 0, len: pos, para: 0, flags: 0, token: Token::Plain, link: None, image: None });
    }
    doc.headings = rendered
        .headings
        .iter()
        .map(|h| Heading {
            level: h.level,
            title: h.title.clone(),
            pos: Document::pos_of_line(&doc.lines, Document::line_at(&rendered.lines, h.pos)),
        })
        .collect();
    doc.text = text;
    doc
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `&amp;` et voisins, tels que pulldown-cmark peut les laisser dans la source
/// tout en rendant le caractère.
fn html_entity(s: &str) -> Option<(usize, &'static str)> {
    const NAMED: &[(&str, &str)] = &[
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&nbsp;", " "),
    ];
    for (entity, produced) in NAMED {
        if s.starts_with(entity) {
            return Some((entity.len(), produced));
        }
    }
    None
}

pub fn render(markdown: &str) -> Document {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut b = Builder {
        source: markdown,
        doc: Document::default(),
        para_ids: HashMap::new(),
        len16: 0,
        open: false,
        para: Para::default(),
        blocks: Vec::new(),
        lists: Vec::new(),
        marker: None,
        item_at: None,
        marker_limit: None,
        patch: None,
        covered: 0,
        closing: None,
        src: 0..0,
        bold: 0,
        italic: 0,
        strike: 0,
        dim: 0,
        link: None,
        next_block: 0,
        heading: None,
        slugs: HashMap::new(),
        aligns: Vec::new(),
        table: 0,
        row: 0,
        col: 0,
        in_head: false,
        in_code: false,
        in_meta: false,
        html: None,
        html_at: 0..0,
        html_line: 0,
        code: None,
        fence_at: 0,
        token: Token::Plain,
        line: 0,
        image: None,
    };
    b.doc.text.reserve(markdown.len());

    // Une liste est « aérée » si ses éléments contiennent des paragraphes explicites :
    // on le sait à la première balise suivant le premier élément.
    let newlines: Vec<usize> = markdown.match_indices('\n').map(|(i, _)| i).collect();
    let mut events = Parser::new_ext(markdown, options).into_offset_iter().peekable();
    while let Some((event, range)) = events.next() {
        if !matches!(event, Event::End(_)) {
            b.line = newlines.partition_point(|&i| i < range.start) as u32 + 1;
        }
        b.src = range;
        let item = matches!(event, Event::Start(Tag::Item));
        b.event(event);
        if item && matches!(events.peek(), Some((Event::Start(Tag::Paragraph), _)))
            && let Some(list) = b.lists.last_mut() {
                list.tight = false;
            }
            // La puce est portée par le paragraphe qui arrive.
    }
    b.closing = None;
    b.end_para();
    b.hole(markdown.len());
    b.doc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(doc: &Document) {
        let units = doc.text.encode_utf16().count();
        let mut pos = 0;
        for r in &doc.runs {
            assert_eq!(r.start, pos, "plages contiguës");
            pos += r.len;
        }
        assert_eq!(pos, units, "plages couvrant tout le texte");
    }

    #[test]
    fn blocks_and_inline() {
        let d = render("# Été 🚀\n\nUn **gras** et `code`.\n\n- a\n- b\n  1. c\n\n> cite\n\n```rs\nfn x() {}\n```\n\n---\n");
        check(&d);
        assert_eq!(
            d.text,
            "Été 🚀\nUn gras et code.\n•\ta\n•\tb\n1.\tc\ncite\nrs\nfn x() {}\n\u{a0}\n"
        );
        assert!(d.anchors.contains_key("été-"));
    }

    #[test]
    fn tables_tasks_links_images() {
        let d = render("|a|b|\n|-|:-:|\n|1||\n\n- [x] fait\n- [ ] non\n\n[l](#a) ![i](p.png) ![r](https://x/y.png)\n");
        check(&d);
        assert_eq!(d.text, "a\nb\n1\n\n☑\tfait\n☐\tnon\nl \u{fffc} 🖼 r\n");
        assert_eq!(d.images, ["p.png"]);
        assert_eq!(d.links.len(), 2);
    }

    #[test]
    fn html_and_front_matter() {
        let d = render("---\ntitle: x\n---\n\n<!-- non -->\n<p align=\"center\">oui</p>\n");
        check(&d);
        assert_eq!(d.text, "title: x\noui\n");
    }

    #[test]
    fn loose_tasks_and_multiline_comments() {
        let d = render("- [x] a\n\n- [ ] b\n\n<!--\ncaché\n-->\n");
        check(&d);
        assert_eq!(d.text, "•\t☑ a\n•\t☐ b\n");
    }

    #[test]
    fn text_keeps_its_block_style() {
        let d = render("# Titre\n\ntexte\n\n## **Sous**-titre\n\n```\nlet\n```\n");
        check(&d);
        let styles: Vec<_> = d.runs.iter().map(|r| &d.paras[r.para as usize]).collect();
        let level = |word: &str| {
            let pos = d.text[..d.text.find(word).unwrap()].encode_utf16().count();
            let i = d.runs.iter().position(|r| r.start <= pos && pos < r.start + r.len).unwrap();
            (styles[i].heading, styles[i].code)
        };
        assert_eq!(level("Titre"), (1, false));
        assert_eq!(level("texte"), (0, false));
        assert_eq!(level("Sous"), (2, false));
        assert_eq!(level("-titre"), (2, false));
        assert_eq!(level("let"), (0, true));
        assert_eq!(d.text, "Titre\ntexte\nSous-titre\nlet\n");
    }

    #[test]
    fn source_lines() {
        let d = render("# T\n\nun\ndeux\n\n```\na\nb\n```\n\n<p>h</p>\n");
        let line = |word: &str| {
            let pos = d.text[..d.text.find(word).unwrap()].encode_utf16().count();
            Document::line_at(&d.lines, pos)
        };
        assert_eq!(["T", "un", "deux", "a\n", "b\n", "h"].map(line), [1, 3, 4, 7, 8, 11]);
    }

    #[test]
    fn headings_for_the_outline() {
        let d = render("# Un 🚀\n\ntexte\n\n### **Deux** `x`\n\n#\n\n![i](a.png)\n===\n");
        let found: Vec<_> = d.headings.iter().map(|h| (h.level, h.title.as_str(), h.pos)).collect();
        assert_eq!(found, [(1, "Un 🚀", 0), (3, "Deux x", 12)]);
    }

    #[test]
    fn code_is_highlighted() {
        let d = render("```rust\n/* a\nb */\nlet x;\n```\n\n```\nlet y;\n```\n");
        check(&d);
        assert_eq!(d.text, "rust\n/* a\nb */\nlet x;\nlet y;\n");
        let colored: Vec<_> = d
            .runs
            .iter()
            .filter(|r| r.token != Token::Plain)
            .map(|r| (r.start, r.len, r.token))
            .collect();
        assert_eq!(colored, [(5, 9, Token::Comment), (15, 3, Token::Keyword)]);
        assert_eq!(Document::line_at(&d.lines, 15), 4);
        assert_eq!(Document::line_at(&d.lines, 22), 8);
    }

    #[test]
    fn raw_view_keeps_landmarks() {
        let source = "# Été 🚀\r\n\r\n**gras**\r\n\r\n## Deux\r\n";
        let raw = raw(source, &render(source));
        check(&raw);
        assert_eq!(raw.text, source.replace('\r', ""));
        let found: Vec<_> = raw.headings.iter().map(|h| (h.title.as_str(), h.pos)).collect();
        assert_eq!(found, [("Été 🚀", 0), ("Deux", 20)]);
        assert_eq!(Document::line_at(&raw.lines, 20), 5);
        assert_eq!(Document::pos_of_line(&raw.lines, 3), 10);
        check(&super::raw("", &render("")));
    }

    fn assert_map(source: &str, doc: &Document) {
        let mut out = 0usize;
        let mut src = 0usize;
        for (i, span) in doc.spans.iter().enumerate() {
            assert_eq!(span.out, out, "sortie {i} de {source:?}");
            assert_eq!(span.src, src, "source {i} de {source:?}");
            if span.direct {
                let slice = &source[span.src..span.src + span.src_len];
                assert_eq!(slice.encode_utf16().count(), span.out_len, "{source:?}");
                let shown = String::from_utf16(
                    &doc.text.encode_utf16().skip(span.out).take(span.out_len).collect::<Vec<_>>(),
                )
                .unwrap();
                assert_eq!(shown, slice, "{source:?}");
            }
            out += span.out_len;
            src += span.src_len;
        }
        assert_eq!(out, doc.text.encode_utf16().count(), "texte couvert {source:?}");
        assert_eq!(src, source.len(), "source couverte {source:?}");
    }

    #[test]
    fn source_map_covers_the_document() {
        let samples = [
            "",
            "Hello\n\nWorld\n",
            "Hello",
            "# Title\n\ntext\n",
            "a **bold** and *i*.\n",
            "- a\n- b\n",
            "- [x] fait\n- [ ] non\n",
            "- [x] a\n\n- [ ] b\n\n",
            "```rust\nfn x() {}\n```\n",
            "```\nlet y;\n```\n",
            "para\n\n---\n\n[l](u) ![i](p.png)\n",
            "un\ndeux\n",
            "|a|b|\n|-|-|\n|1|2|\n",
            "mot `code` fin\n",
            "a \\* b\n",
            "# Été 🚀\n\nUn **gras** et `code`.\n\n- a\n- b\n  1. c\n\n> cite\n\n```rs\nfn x() {}\n```\n\n---\n",
        ];
        for source in samples {
            let doc = render(source);
            check(&doc);
            assert_map(source, &doc);
        }
    }

    #[test]
    fn malformed_input_does_not_panic() {
        for s in ["", "- ", "- [ ]", "|a|\n|-|", "```", "> - > ```\n", "<!--", "![](", "[^1]\n\n[^1]: x"] {
            let doc = render(s);
            check(&doc);
            assert_map(s, &doc);
        }
    }
}
