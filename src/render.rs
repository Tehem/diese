//! Markdown -> texte plat + plages de style, en une seule passe.
//! Aucune dépendance à AppKit : testable et mesurable isolément.

use crate::highlight::{self, Token};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;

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
    /// (position UTF-16, ligne du fichier source), par positions croissantes.
    pub lines: Vec<(usize, u32)>,
    /// Ancre -> position UTF-16 du titre.
    pub anchors: HashMap<String, usize>,
}

struct List {
    next: Option<u64>,
    tight: bool,
}

#[derive(Default)]
struct Builder {
    doc: Document,
    para_ids: HashMap<Para, u32>,
    len16: usize,
    /// Le paragraphe courant a du contenu non terminé par '\n'.
    open: bool,
    para: Para,
    blocks: Vec<Block>,
    lists: Vec<List>,
    marker: Option<String>,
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
    html_line: u32,
    /// Bloc de code en cours : (langage, code, première ligne). Il est coloré
    /// en une fois, un commentaire pouvant courir sur plusieurs lignes.
    code: Option<(String, String, u32)>,
    token: Token,
    /// Ligne source de l'événement en cours (à partir de 1).
    line: u32,
    /// Texte alternatif de l'image en cours.
    image: Option<(String, String)>,
}

impl Builder {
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
            let flags = if m.starts_with(['☐', '☑']) { 0 } else { DIM };
            self.raw(&format!("{m}\t"), flags, None, None);
        }
        // Ouvert même sans contenu : le texte qui suit garde ce style.
        self.open = true;
    }

    fn end_para(&mut self) {
        if self.open {
            self.raw("\n", 0, None, None);
        }
    }

    /// Texte en ligne : crée un paragraphe implicite si besoin (listes serrées).
    fn inline(&mut self, s: &str, extra: u8) {
        if !self.open {
            self.start_para(0, false);
        }
        let flags = self.flags() | extra;
        self.raw(s, flags, self.link, None);
    }

    fn link_id(&mut self, url: &str) -> u32 {
        self.doc.links.push(url.to_owned());
        (self.doc.links.len() - 1) as u32
    }

    /// Écrit le bloc de code, jeton par jeton. Chaque ligne est un paragraphe.
    fn flush_code(&mut self) {
        let Some((lang, code, first_line)) = self.code.take() else { return };
        self.line = first_line;
        let mut done = 0;
        for (start, end, token) in highlight::highlight(&lang, &code) {
            self.code_piece(&code[done..start], Token::Plain);
            self.code_piece(&code[start..end], token);
            done = end;
        }
        self.code_piece(&code[done..], Token::Plain);
    }

    fn code_piece(&mut self, piece: &str, token: Token) {
        self.token = token;
        self.raw(piece, CODE, None, None);
        self.token = Token::Plain;
        self.line += piece.matches('\n').count() as u32;
    }

    fn start_code(&mut self) {
        let id = self.id();
        self.blocks.push(Block::Code(id));
        self.start_para(0, true);
        self.in_code = true;
    }

    fn end_code(&mut self) {
        self.flush_code();
        // La dernière ligne doit être terminée pour appartenir au bloc.
        if !self.doc.text.ends_with('\n') || self.doc.runs.last().is_none_or(|r| r.flags & CODE == 0) {
            self.raw("\n", CODE, None, None);
        }
        self.open = false;
        self.in_code = false;
        self.blocks.pop();
    }

    fn html(&mut self, html: &str, block: bool) {
        let text = strip_html(html);
        let text = if block { text.trim() } else { &text };
        if text.is_empty() {
            return;
        }
        if block {
            self.start_para(0, false);
            let text = text.replace('\n', "\u{2028}");
            self.inline(&text, 0);
            self.end_para();
        } else {
            self.inline(&text.replace('\n', "\u{2028}"), 0);
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                if let Some((_, alt)) = &mut self.image {
                    alt.push_str(&t);
                } else if self.in_code || self.in_meta {
                    let line = self.line;
                    let lang = if self.in_meta { "yaml" } else { "" };
                    let (_, code, _) = self.code.get_or_insert_with(|| (lang.to_owned(), String::new(), line));
                    code.push_str(&t);
                } else {
                    self.inline(&t, 0);
                }
            }
            Event::Code(t) => match &mut self.image {
                Some((_, alt)) => alt.push_str(&t),
                None => self.inline(&t, CODE),
            },
            Event::InlineMath(t) | Event::DisplayMath(t) => self.inline(&t, CODE),
            Event::Html(h) => match &mut self.html {
                Some(buffer) => buffer.push_str(&h),
                None => self.html(&h, true),
            },
            Event::InlineHtml(h) => self.html(&h, false),
            Event::SoftBreak => self.inline(" ", 0),
            Event::HardBreak => self.inline("\u{2028}", 0),
            Event::Rule => {
                let id = self.id();
                self.blocks.push(Block::Rule(id));
                self.start_para(0, false);
                self.raw("\u{00a0}\n", 0, None, None);
                self.blocks.pop();
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "☑" } else { "☐" };
                // Liste aérée : la puce est déjà écrite, la case suit.
                if self.open {
                    self.inline(&format!("{mark} "), 0);
                } else {
                    self.marker = Some(mark.into());
                }
            }
            Event::FootnoteReference(name) => self.inline(&format!("[{name}]"), SUPER | DIM),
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
                self.start_code();
                if let CodeBlockKind::Fenced(lang) = kind {
                    let lang = lang.split([' ', ',']).next().unwrap_or("");
                    if !lang.is_empty() {
                        self.raw(&format!("{lang}\n"), CODE | DIM, None, None);
                        // Le code commence à la ligne qui suit la clôture.
                        self.code = Some((lang.to_owned(), String::new(), self.line + 1));
                    }
                }
            }
            Tag::MetadataBlock(_) => {
                self.start_code();
                self.in_meta = true;
            }
            Tag::HtmlBlock => {
                self.end_para();
                self.html = Some(String::new());
                self.html_line = self.line;
            }
            Tag::List(start) => {
                self.end_para();
                self.marker = None;
                self.lists.push(List { next: start, tight: true });
            }
            Tag::Item => {
                self.end_para();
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
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.into_string(), String::new())),
            Tag::FootnoteDefinition(name) => {
                self.start_para(0, false);
                self.raw(&format!("[{name}] "), DIM, None, None);
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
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
                    self.html(&html, true);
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
                self.raw("\n", self.flags(), None, None);
                self.blocks.pop();
                self.col += 1;
            }
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some((url, alt)) = self.image.take() {
                    self.image_run(url, &alt);
                }
            }
            _ => {}
        }
    }

    fn image_run(&mut self, url: String, alt: &str) {
        if !self.open {
            self.start_para(0, false);
        }
        // Les images distantes ne sont jamais téléchargées : on affiche un lien.
        if url.contains("://") && !url.starts_with("file://") || url.starts_with("data:") {
            let link = self.link.or_else(|| Some(self.link_id(&url)));
            let label = if alt.is_empty() { "image" } else { alt };
            let flags = self.flags();
            self.raw(&format!("🖼 {label}"), flags, link, None);
        } else {
            let id = self.doc.images.len() as u32;
            self.doc.images.push(url);
            self.raw("\u{fffc}", 0, self.link, Some(id));
        }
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

pub fn render(markdown: &str) -> Document {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut b = Builder::default();
    b.doc.text.reserve(markdown.len());

    // Une liste est « aérée » si ses éléments contiennent des paragraphes explicites :
    // on le sait à la première balise suivant le premier élément.
    let newlines: Vec<usize> = markdown.match_indices('\n').map(|(i, _)| i).collect();
    let mut events = Parser::new_ext(markdown, options).into_offset_iter().peekable();
    while let Some((event, range)) = events.next() {
        if !matches!(event, Event::End(_)) {
            b.line = newlines.partition_point(|&i| i < range.start) as u32 + 1;
        }
        let item = matches!(event, Event::Start(Tag::Item));
        b.event(event);
        if item && matches!(events.peek(), Some((Event::Start(Tag::Paragraph), _)))
            && let Some(list) = b.lists.last_mut() {
                list.tight = false;
            }
            // La puce est portée par le paragraphe qui arrive.
    }
    b.end_para();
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

    #[test]
    fn malformed_input_does_not_panic() {
        for s in ["", "- ", "- [ ]", "|a|\n|-|", "```", "> - > ```\n", "<!--", "![](", "[^1]\n\n[^1]: x"] {
            check(&render(s));
        }
    }
}
