//! HTML propre à partir de la source, pour « Copier en HTML ». Écrit ici plutôt
//! qu'avec la fonction `html` de `pulldown-cmark`, qui ajoute une dépendance.
//! Les positions sont en octets.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Tout le document, ou les blocs de premier niveau que touche `selection` :
/// un morceau de liste ou de tableau n'aurait pas de sens seul.
pub fn convert(source: &str, selection: Option<Range<usize>>) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;

    // Découpe en blocs de premier niveau. Les références (`[a]: url`) sont déjà
    // résolues par l'analyse du document entier.
    let mut blocks: Vec<(Range<usize>, Vec<Event>)> = Vec::new();
    let mut depth = 0usize;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        if depth == 0 {
            blocks.push((range, Vec::new()));
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        if let Some(block) = blocks.last_mut() {
            block.1.push(event);
        }
    }

    let footnote = |events: &[Event]| match events.first() {
        Some(Event::Start(Tag::FootnoteDefinition(name))) => Some(name.to_string()),
        _ => None,
    };
    let mut wanted: Vec<bool> = blocks
        .iter()
        .map(|(range, _)| {
            let end = range.start + source[range.clone()].trim_end().len();
            selection.as_ref().is_none_or(|s| range.start < s.end && s.start < end)
        })
        .collect();
    // Une note appelée par un passage choisi le suit.
    let mut notes: Vec<String> = Vec::new();
    for (i, (_, events)) in blocks.iter().enumerate() {
        for e in events {
            if wanted[i] && let Event::FootnoteReference(name) = e {
                notes.push(name.to_string());
            }
        }
    }
    for (i, (_, events)) in blocks.iter().enumerate() {
        wanted[i] |= footnote(events).is_some_and(|n| notes.contains(&n));
    }

    let mut w = Writer::default();
    for ((_, events), wanted) in blocks.into_iter().zip(wanted) {
        if wanted {
            events.into_iter().for_each(|e| w.event(e));
        }
    }
    w.out
}

#[derive(Default)]
struct Writer {
    out: String,
    aligns: Vec<Alignment>,
    column: usize,
    head: bool,
    /// Numéros des notes, dans l'ordre de leur premier appel.
    notes: Vec<String>,
    /// Texte alternatif de l'image en cours.
    image: Option<(String, String, String)>,
    metadata: bool,
}

impl Writer {
    fn push(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn text(&mut self, s: &str) {
        escape(&mut self.out, s);
    }

    /// Une balise de bloc commence sur sa propre ligne.
    fn line(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn block(&mut self, s: &str) {
        self.line();
        self.push(s);
    }

    fn note(&mut self, name: &str) -> usize {
        let at = self.notes.iter().position(|n| n == name).unwrap_or_else(|| {
            self.notes.push(name.to_owned());
            self.notes.len() - 1
        });
        at + 1
    }

    fn event(&mut self, event: Event) {
        // L'en-tête YAML n'est pas du contenu.
        match &event {
            Event::Start(Tag::MetadataBlock(_)) => return self.metadata = true,
            Event::End(TagEnd::MetadataBlock(_)) => return self.metadata = false,
            _ if self.metadata => return,
            _ => {}
        }
        if let Some((_, _, alt)) = &mut self.image {
            match event {
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                Event::End(TagEnd::Image) => self.end_image(),
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => self.text(&t),
            Event::Code(t) => {
                self.push("<code>");
                self.text(&t);
                self.push("</code>");
            }
            Event::Html(h) | Event::InlineHtml(h) => self.push(&h),
            Event::SoftBreak => self.push("\n"),
            Event::HardBreak => self.push("<br>\n"),
            Event::Rule => self.block("<hr>\n"),
            // Des caractères, comme dans le rendu : les messageries retirent les `<input>`.
            Event::TaskListMarker(done) => self.push(if done { "☑ " } else { "☐ " }),
            Event::FootnoteReference(name) => {
                let n = self.note(&name);
                self.push("<sup><a href=\"#fn-");
                self.text(&name);
                self.push(&format!("\">{n}</a></sup>"));
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => self.text(&t),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.block("<p>"),
            Tag::Heading { level, .. } => self.block(&format!("<{level}>")),
            Tag::BlockQuote(_) => self.block("<blockquote>\n"),
            Tag::CodeBlock(kind) => {
                self.block("<pre><code");
                if let CodeBlockKind::Fenced(info) = kind
                    && let Some(lang) = info.split_whitespace().next()
                {
                    self.push(" class=\"language-");
                    self.text(lang);
                    self.push("\"");
                }
                self.push(">");
            }
            Tag::List(None) => self.block("<ul>\n"),
            Tag::List(Some(1)) => self.block("<ol>\n"),
            Tag::List(Some(n)) => self.block(&format!("<ol start=\"{n}\">\n")),
            Tag::Item => self.block("<li>"),
            Tag::Table(aligns) => {
                self.aligns = aligns;
                self.block("<table>\n");
            }
            Tag::TableHead => {
                self.head = true;
                self.column = 0;
                self.block("<thead>\n<tr>");
            }
            Tag::TableRow => {
                self.column = 0;
                self.block("<tr>");
            }
            Tag::TableCell => {
                let align = match self.aligns.get(self.column) {
                    Some(Alignment::Left) => " style=\"text-align: left\"",
                    Some(Alignment::Center) => " style=\"text-align: center\"",
                    Some(Alignment::Right) => " style=\"text-align: right\"",
                    _ => "",
                };
                let name = if self.head { "th" } else { "td" };
                self.push(&format!("<{name}{align}>"));
            }
            Tag::Emphasis => self.push("<em>"),
            Tag::Strong => self.push("<strong>"),
            Tag::Strikethrough => self.push("<del>"),
            Tag::Link { link_type, dest_url, title, .. } => {
                let mail = if link_type == LinkType::Email { "mailto:" } else { "" };
                self.push("<a href=\"");
                self.text(mail);
                self.text(safe(&dest_url));
                self.title(&title);
                self.push("\">");
            }
            Tag::Image { dest_url, title, .. } => {
                self.image = Some((dest_url.into_string(), title.into_string(), String::new()))
            }
            Tag::FootnoteDefinition(name) => {
                let n = self.note(&name);
                self.block("<div id=\"fn-");
                self.text(&name);
                self.push(&format!("\">\n<sup>{n}</sup>\n"));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.push("</p>\n"),
            TagEnd::Heading(level) => self.push(&format!("</{level}>\n")),
            TagEnd::BlockQuote(_) => self.block("</blockquote>\n"),
            TagEnd::CodeBlock => self.push("</code></pre>\n"),
            TagEnd::List(ordered) => self.block(if ordered { "</ol>\n" } else { "</ul>\n" }),
            TagEnd::Item => self.push("</li>\n"),
            TagEnd::Table => self.block("</tbody>\n</table>\n"),
            TagEnd::TableHead => {
                self.head = false;
                self.push("</tr>\n</thead>\n<tbody>\n");
            }
            TagEnd::TableRow => self.push("</tr>\n"),
            TagEnd::TableCell => {
                self.push(if self.head { "</th>" } else { "</td>" });
                self.column += 1;
            }
            TagEnd::Emphasis => self.push("</em>"),
            TagEnd::Strong => self.push("</strong>"),
            TagEnd::Strikethrough => self.push("</del>"),
            TagEnd::Link => self.push("</a>"),
            TagEnd::FootnoteDefinition => self.block("</div>\n"),
            _ => {}
        }
    }

    /// Ferme `href` ou `src`, puis ajoute le titre s'il y en a un.
    fn title(&mut self, title: &str) {
        if !title.is_empty() {
            self.push("\" title=\"");
            self.text(title);
        }
    }

    fn end_image(&mut self) {
        let Some((url, title, alt)) = self.image.take() else { return };
        self.push("<img src=\"");
        self.text(safe(&url));
        self.push("\" alt=\"");
        self.text(&alt);
        self.title(&title);
        self.push("\">");
    }
}

/// Une adresse qui exécuterait du code là où on la colle est vidée.
fn safe(url: &str) -> &str {
    let scheme = url.split_once(':').map_or("", |(s, _)| s);
    let runs = ["javascript", "vbscript", "data"].iter().any(|s| scheme.trim().eq_ignore_ascii_case(s));
    if runs { "" } else { url }
}

fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &str) -> String {
        convert(s, None)
    }

    #[test]
    fn inline_styles_and_escapes() {
        assert_eq!(
            all("## A & <b\n\n**g** *i* ~~b~~ `<x>`\n"),
            "<h2>A &amp; &lt;b</h2>\n<p><strong>g</strong> <em>i</em> <del>b</del> <code>&lt;x&gt;</code></p>\n"
        );
    }

    #[test]
    fn lists_tasks_quotes_and_code() {
        assert_eq!(
            all("- [x] a\n- b\n\n> c\n\n```rust\n1 < 2\n```\n"),
            "<ul>\n<li>☑ a</li>\n<li>b</li>\n</ul>\n<blockquote>\n<p>c</p>\n</blockquote>\n\
             <pre><code class=\"language-rust\">1 &lt; 2\n</code></pre>\n"
        );
    }

    #[test]
    fn tables_keep_their_alignment() {
        assert_eq!(
            all("|a|b|\n|:-|--:|\n|1|2|\n"),
            "<table>\n<thead>\n<tr><th style=\"text-align: left\">a</th><th style=\"text-align: right\">b</th></tr>\n\
             </thead>\n<tbody>\n<tr><td style=\"text-align: left\">1</td><td style=\"text-align: right\">2</td></tr>\n\
             </tbody>\n</table>\n"
        );
    }

    #[test]
    fn links_images_and_front_matter() {
        assert_eq!(
            all("---\nt: 1\n---\n\n[a](u \"T\") ![i *j*](p.png) [k](JavaScript:x) <m@n.fr>\n"),
            "<p><a href=\"u\" title=\"T\">a</a> <img src=\"p.png\" alt=\"i j\"> <a href=\"\">k</a> \
             <a href=\"mailto:m@n.fr\">m@n.fr</a></p>\n"
        );
    }

    #[test]
    fn a_selection_takes_whole_blocks_with_their_references_and_notes() {
        let s = "un\n\n- [x][r] a[^n]\n- deux\n\ntrois\n\n[r]: /u\n[^n]: note\n";
        let at = s.find("deux").unwrap();
        assert_eq!(convert(s, Some(at..at + 1)), convert(s, Some(at - 2..at + 4)));
        let html = convert(s, Some(at..at + 1));
        assert!(html.starts_with("<ul>\n<li><a href=\"/u\">x</a>"), "{html}");
        assert!(html.contains("<div id=\"fn-n\">\n<sup>1</sup>\n<p>note</p>"), "{html}");
        assert!(!html.contains("un</p>") && !html.contains("trois"), "{html}");
    }
}
