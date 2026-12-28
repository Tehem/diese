//! Fenêtres, menus, édition et rechargement.
//!
//! La source Markdown est le document. Le rendu est une projection : une frappe
//! y est refusée, traduite vers la source, puis le rendu est recalculé. La vue
//! source porte la pile d'annulation, commune aux trois modes.

use crate::drafts::{self, Draft};
use crate::minimap::{self, Minimap};
use crate::positions;
use crate::scroll::{self, Place};
use crate::toc::{self, Toc};
use diese::render::{self, Document, Span};
use diese::format::{self, Emphasis, Formatted};
use diese::{edit, html, outline, percent_decode, source, style, table};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

const BUNDLE_ID: &str = "net.tehem.diese";
const SCALE_KEY: &str = "scale";
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const COLUMN: f64 = 780.0;
const MINIMAP_KEY: &str = "hideMinimap";
const STATUS_KEY: &str = "hideStatusBar";
const OUTLINE_KEY: &str = "hideOutline";
const STATUS_HEIGHT: f64 = 24.0;
/// Délai minimal entre deux écritures d'un brouillon de secours.
const DRAFT_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preview = 0,
    Split = 1,
    Raw = 2,
}

/// Où poser le curseur du rendu après un recalcul.
enum Caret {
    /// Garder la sélection affichée (zoom, rechargement).
    Keep,
    /// Sélection correspondant à cette plage d'octets de la source.
    Source(usize, usize),
}

fn mode_from(segment: isize) -> Mode {
    match segment {
        1 => Mode::Split,
        2 => Mode::Raw,
        _ => Mode::Preview,
    }
}

struct Doc {
    path: RefCell<Option<PathBuf>>,
    window: Retained<NSWindow>,
    preview: Retained<NSTextView>,
    preview_scroll: Retained<NSScrollView>,
    source_view: Retained<NSTextView>,
    source_scroll: Retained<NSScrollView>,
    divider: Retained<NSBox>,
    minimap: Retained<Minimap>,
    toc: Retained<Toc>,
    separator: Retained<NSBox>,
    status: Retained<NSView>,
    position: Retained<NSTextField>,
    details: Retained<NSTextField>,
    anchors: RefCell<HashMap<String, usize>>,
    info: RefCell<Info>,
    /// La dernière action est un clic ou une sélection (et non un défilement).
    cursor: Cell<bool>,
    mode: Cell<Mode>,
    modes: Retained<NSSegmentedControl>,
    stamp: Cell<Option<(SystemTime, u64)>>,
    /// Source normalisée (LF). C'est le fichier.
    source: RefCell<String>,
    saved: RefCell<String>,
    encoding: RefCell<String>,
    ending: RefCell<String>,
    spans: RefCell<Vec<Span>>,
    rendered: RefCell<String>,
    /// Un recalcul est en cours : ignorer les notifications qu'il provoque.
    updating: Cell<bool>,
    /// `arrange` est réentrant quand une vue notifie son redimensionnement.
    laying_out: Cell<bool>,
    /// Le fichier a changé sur le disque pendant que le document était modifié.
    disk: Cell<bool>,
    /// Brouillon de secours en cours : fichier, texte écrit et moment.
    draft: RefCell<Option<(PathBuf, String, Instant)>>,
}

/// Données de la barre d'état, calculées à chaque rendu.
#[derive(Default)]
struct Info {
    /// Lignes du rendu : (position UTF-16, ligne source).
    lines: Vec<(usize, u32)>,
    source_lines: Vec<(usize, u32)>,
    total_lines: usize,
    summary: String,
}

/// 12345 -> « 12 345 ».
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

fn human_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} o"),
        1024..1_048_576 => format!("{} Ko", bytes / 1024),
        _ => format!("{:.1} Mo", bytes as f64 / 1_048_576.0).replace('.', ","),
    }
}

fn word_count(text: &str) -> usize {
    text.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

fn hidden(key: &str) -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(key))
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn read(path: &Path) -> Result<source::Source, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Ce n'est pas un fichier.".into());
    }
    if meta.len() > MAX_BYTES {
        return Err("Fichier trop volumineux (plus de 32 Mo).".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(source::decode(bytes))
}

/// Remplace le fichier d'un coup, pour que le rechargement n'en voie pas un morceau.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!("{file_name}.diese-{}", std::process::id()));
    // Partir d'une copie : elle garde les droits et les attributs étendus
    // (étiquettes du Finder), qu'un fichier neuf perdrait.
    let written = if path.exists() { std::fs::copy(path, &tmp).map(drop) } else { Ok(()) }
        .and_then(|()| std::fs::write(&tmp, bytes))
        .and_then(|()| std::fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

fn same(a: &NSTextView, b: &NSTextView) -> bool {
    let a: &AnyObject = a;
    let b: &AnyObject = b;
    std::ptr::eq(a, b)
}

fn same_obj(view: &NSTextView, object: &AnyObject) -> bool {
    let view: &AnyObject = view;
    std::ptr::eq(view, object)
}

/// Plage de caractères visible, mesurée aux deux extrémités de la zone affichée.
fn visible_chars(text: &NSTextView, scroll: &NSScrollView) -> NSRange {
    let rect = scroll.documentVisibleRect();
    let side = text.textContainerInset().width;
    let top = NSPoint::new(side + 1.0, rect.origin.y + 1.0);
    let bottom_x = (rect.size.width - side - 1.0).max(side + 1.0);
    let bottom = NSPoint::new(bottom_x, rect.origin.y + rect.size.height - 1.0);
    let start = text.characterIndexForInsertionAtPoint(top);
    let end = text.characterIndexForInsertionAtPoint(bottom);
    NSRange::new(start, end.saturating_sub(start))
}

impl Doc {
    fn name(&self) -> String {
        self.path
            .borrow()
            .as_ref()
            .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Sans titre".into())
    }

    fn retitle(&self) {
        self.window.setTitle(&NSString::from_str(&self.name()));
        match self.path.borrow().as_ref() {
            Some(path) => self.window.setRepresentedFilename(&NSString::from_str(&path.to_string_lossy())),
            None => self.window.setRepresentedFilename(ns_string!("")),
        }
    }

    fn base(&self) -> PathBuf {
        self.path
            .borrow()
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn dirty(&self) -> bool {
        *self.source.borrow() != *self.saved.borrow()
    }

    /// Recopie les modifications non enregistrées, sans le faire à chaque frappe.
    fn keep_draft(&self) {
        if !self.dirty() {
            self.drop_draft();
            return;
        }
        let text = self.source.borrow();
        let file = match self.draft.borrow().as_ref() {
            Some((_, written, at)) if *written == *text || at.elapsed() < DRAFT_EVERY => return,
            Some((file, ..)) => file.clone(),
            None => match drafts::directory() {
                Some(dir) => drafts::new_file(&dir),
                None => return,
            },
        };
        let draft = Draft {
            path: self.path.borrow().clone(),
            base: self.stamp.get(),
            encoding: self.encoding.borrow().clone(),
            ending: self.ending.borrow().clone(),
            text: text.clone(),
        };
        // Un échec sera retenté au prochain passage.
        if drafts::write(&file, &draft).is_ok() {
            *self.draft.borrow_mut() = Some((file, draft.text, Instant::now()));
        }
    }

    /// Les modifications sont enregistrées ou abandonnées : plus rien à sauver.
    fn drop_draft(&self) {
        if let Some((file, ..)) = self.draft.borrow_mut().take() {
            let _ = std::fs::remove_file(file);
        }
    }

    fn touch(&self) {
        self.window.setDocumentEdited(self.dirty());
    }

    fn shows_source(&self) -> bool {
        self.mode.get() != Mode::Preview
    }

    fn focus_is_source(&self) -> bool {
        match self.mode.get() {
            Mode::Raw => true,
            Mode::Preview => false,
            Mode::Split => self.window.firstResponder().is_some_and(|responder| {
                let view: &AnyObject = &self.source_view;
                let responder: &AnyObject = &responder;
                std::ptr::eq(view, responder)
            }),
        }
    }

    /// Vue suivie par le sommaire et la minimap.
    fn nav(&self) -> (&NSTextView, &NSScrollView) {
        if self.mode.get() == Mode::Raw {
            (&self.source_view, &self.source_scroll)
        } else {
            (&self.preview, &self.preview_scroll)
        }
    }

    fn apply_source_font(&self, scale: f64) {
        let font = NSFont::monospacedSystemFontOfSize_weight(14.0 * scale, unsafe { NSFontWeightRegular });
        self.source_view.setFont(Some(&font));
        self.source_view.setTextColor(Some(&NSColor::labelColor()));
    }

    /// (Re)charge le fichier. La position de lecture est rétablie par l'appelant.
    fn load(&self, scale: f64) -> Result<(), String> {
        let path = self.path.borrow().clone().ok_or_else(|| "Pas de fichier.".to_string())?;
        let started = Instant::now();
        let decoded = read(&path)?;
        let read_at = started.elapsed();
        let text = source::normalize(&decoded.text);
        *self.source.borrow_mut() = text.clone();
        *self.saved.borrow_mut() = text.clone();
        *self.encoding.borrow_mut() = decoded.encoding.to_owned();
        *self.ending.borrow_mut() = decoded.line_ending.to_owned();
        self.disk.set(false);
        self.stamp.set(stamp(&path));
        self.drop_draft();
        self.updating.set(true);
        self.source_view.setString(&NSString::from_str(&text));
        self.apply_source_font(scale);
        if let Some(undo) = self.source_view.undoManager() {
            undo.removeAllActions();
        }
        self.updating.set(false);
        self.window.setDocumentEdited(false);
        self.present(scale, Caret::Keep);
        self.cursor.set(false);
        if std::env::var_os("DIESE_TIMING").is_some() {
            eprintln!(
                "{} : {} Ko, lecture {:.1?}, total {:.1?}",
                path.display(),
                text.len() / 1024,
                read_at,
                started.elapsed()
            );
        }
        Ok(())
    }

    fn write(&self) -> Result<(), String> {
        let path = self.path.borrow().clone().ok_or_else(|| "Pas de chemin.".to_string())?;
        let text = self.source.borrow().clone();
        let (bytes, encoding) = source::encode(&text, &self.encoding.borrow(), &self.ending.borrow());
        if encoding != self.encoding.borrow().as_str() {
            *self.encoding.borrow_mut() = encoding.to_owned();
        }
        write_atomic(&path, &bytes)?;
        *self.saved.borrow_mut() = text;
        self.disk.set(false);
        self.stamp.set(stamp(&path));
        self.window.setDocumentEdited(false);
        self.drop_draft();
        Ok(())
    }

    /// Recalcule le rendu à partir de la source et met à jour les vues visibles.
    fn present(&self, scale: f64, caret: Caret) {
        let source = self.source.borrow().clone();
        let rendered = render::render(&source);
        let words = word_count(&rendered.text);
        let raw_doc = render::raw(&source, &rendered);
        let mode = self.mode.get();
        let was = self.updating.replace(true);
        if mode != Mode::Raw {
            let origin = self.preview_scroll.documentVisibleRect().origin;
            let keep = NSText::selectedRange(&self.preview);
            if let Some(layout) = unsafe { self.preview.layoutManager() } {
                let plain = rendered.paras.iter().all(|p| p.blocks.is_empty());
                layout.setAllowsNonContiguousLayout(plain && rendered.text.len() > 500_000);
            }
            let content = style::attributed(&rendered, &self.base(), scale);
            if let Some(storage) = unsafe { self.preview.textStorage() } {
                storage.setAttributedString(&content);
            }
            self.preview.scrollPoint(origin);
            match caret {
                Caret::Keep => {
                    let len = self.preview.string().length();
                    let loc = keep.location.min(len);
                    self.preview.setSelectedRange(NSRange::new(loc, keep.length.min(len - loc)));
                }
                Caret::Source(start, end) => {
                    let start = edit::caret_utf16(&source, &rendered.spans, start);
                    let end = edit::caret_utf16(&source, &rendered.spans, end);
                    let range = NSRange::new(start, end.saturating_sub(start));
                    self.preview.setSelectedRange(range);
                    self.preview.scrollRangeToVisible(range);
                }
            }
        }
        let nav = if mode == Mode::Raw { self.source_view.clone() } else { self.preview.clone() };
        let headings = if mode == Mode::Raw {
            self.minimap.set_rows(outline::rows(&raw_doc));
            raw_doc.headings
        } else {
            self.minimap.set_rows(outline::rows(&rendered));
            rendered.headings
        };
        self.toc.set_headings(headings);
        self.minimap.set_text(nav.clone());
        self.toc.set_text(nav);
        let total = raw_doc.lines.last().map(|&(_, line)| line as usize).unwrap_or(0);
        let size = if self.dirty() {
            source.len() as u64
        } else {
            self.stamp.get().map_or(source.len() as u64, |(_, n)| n)
        };
        let minutes = if words == 0 { 0 } else { words.div_ceil(230) };
        let summary = [
            format!("{} mots", grouped(words)),
            format!("{minutes} min de lecture"),
            human_size(size),
            self.encoding.borrow().clone(),
            self.ending.borrow().clone(),
            format!("{:.0} %", scale * 100.0),
        ]
        .join("   ·   ");
        *self.info.borrow_mut() = Info {
            total_lines: total,
            summary,
            lines: rendered.lines,
            source_lines: raw_doc.lines,
        };
        *self.anchors.borrow_mut() = rendered.anchors;
        *self.rendered.borrow_mut() = rendered.text;
        *self.spans.borrow_mut() = rendered.spans;
        self.arrange();
        self.refresh();
        self.updating.set(was);
    }

    fn caret_byte(&self) -> usize {
        if self.focus_is_source() {
            let sel = NSText::selectedRange(&self.source_view);
            edit::utf16_to_byte(&self.source.borrow(), sel.location)
        } else {
            let sel = NSText::selectedRange(&self.preview);
            edit::source_byte(&self.source.borrow(), &self.spans.borrow(), sel.location)
        }
    }

    fn place_caret(&self, byte: usize) {
        let was = self.updating.replace(true);
        let source = self.source.borrow().clone();
        let utf16 = edit::byte_to_utf16(&source, byte);
        self.source_view.setSelectedRange(NSRange::new(utf16, 0));
        let preview = edit::caret_utf16(&source, &self.spans.borrow(), byte);
        self.preview.setSelectedRange(NSRange::new(preview, 0));
        self.updating.set(was);
    }

    /// Aligne l'autre volet sur la sélection, sans relancer le rendu.
    fn sync_selection(&self, from_source: bool) {
        if self.updating.get() {
            return;
        }
        let was = self.updating.replace(true);
        let source = self.source.borrow().clone();
        if from_source && self.mode.get() != Mode::Raw {
            let sel = NSText::selectedRange(&self.source_view);
            let start = edit::utf16_to_byte(&source, sel.location);
            let end = edit::utf16_to_byte(&source, sel.location + sel.length);
            let spans = self.spans.borrow();
            let start = edit::caret_utf16(&source, &spans, start);
            let end = edit::caret_utf16(&source, &spans, end);
            drop(spans);
            let range = NSRange::new(start, end.saturating_sub(start));
            if NSText::selectedRange(&self.preview) != range {
                self.preview.setSelectedRange(range);
            }
        } else if !from_source && self.mode.get() != Mode::Preview {
            let sel = NSText::selectedRange(&self.preview);
            let range = preview_to_source_range(&source, &self.spans.borrow(), sel);
            if NSText::selectedRange(&self.source_view) != range {
                self.source_view.setSelectedRange(range);
            }
        }
        self.updating.set(was);
    }

    fn top_line(&self) -> u32 {
        let (view, scroll) = self.nav();
        let pos = visible_chars(view, scroll).location;
        let info = self.info.borrow();
        let lines = if self.mode.get() == Mode::Raw { &info.source_lines } else { &info.lines };
        Document::line_at(lines, pos)
    }

    fn scroll_to_line(&self, line: u32) {
        // Le défilement est à nous : il ne doit pas faire passer la barre
        // d'état de la ligne du caret à celle du haut de la fenêtre.
        let was = self.updating.replace(true);
        if self.mode.get() != Mode::Raw {
            let pos = Document::pos_of_line(&self.info.borrow().lines, line);
            scroll::reveal(&self.preview, pos, Place::Top);
        }
        if self.mode.get() != Mode::Preview {
            let pos = Document::pos_of_line(&self.info.borrow().source_lines, line);
            scroll::reveal(&self.source_view, pos, Place::Top);
        }
        self.updating.set(was);
    }

    fn remember(&self) {
        let Some(path) = self.path.borrow().clone() else { return };
        positions::save(&path.to_string_lossy(), self.top_line());
    }

    fn resume(&self) {
        let Some(path) = self.path.borrow().clone() else { return };
        let Some(line) = positions::saved(&path.to_string_lossy()) else { return };
        self.scroll_to_line(line);
    }

    /// Met à jour la minimap et la barre d'état.
    fn refresh(&self) {
        let (nav, nav_scroll) = self.nav();
        let visible = visible_chars(nav, nav_scroll);
        self.minimap.set_visible(visible.location, visible.location + visible.length);
        let rect = nav_scroll.documentVisibleRect();
        let probe = NSPoint::new(nav.textContainerInset().width + 1.0, rect.origin.y + 40.0);
        self.toc.follow(nav.characterIndexForInsertionAtPoint(probe), rect.origin.y);

        let source_focus = self.focus_is_source();
        let (view, scroll) = if source_focus {
            (&*self.source_view, &*self.source_scroll)
        } else {
            (&*self.preview, &*self.preview_scroll)
        };
        let visible = visible_chars(view, scroll);
        let end = visible.location + visible.length;
        let info = self.info.borrow();
        let lines = if source_focus { &info.source_lines } else { &info.lines };
        let selection = NSText::selectedRange(view);
        let anchor = if self.cursor.get() { selection.location } else { visible.location };
        let line = Document::line_at(lines, anchor);
        let length = view.string().length();
        let percent = if end >= length && visible.location == 0 {
            100
        } else {
            let hidden_count = length.saturating_sub(visible.length).max(1);
            (visible.location * 100 / hidden_count).min(100)
        };
        let mut position = format!(
            "Ligne {} sur {}   ·   {percent} %",
            grouped(line as usize),
            grouped(info.total_lines)
        );
        if selection.length > 0 && selection.location + selection.length <= length {
            let selected = view.string().substringWithRange(selection).to_string().chars().count();
            position += &format!("   ·   {} caractères sélectionnés", grouped(selected));
        }
        let mut summary = info.summary.clone();
        drop(info);
        if self.disk.get() {
            summary.push_str("   ·   modifié sur le disque");
        }
        self.position.setStringValue(&NSString::from_str(&position));
        self.details.setStringValue(&NSString::from_str(&summary));
    }

    /// Place les volets, le sommaire, la minimap et la barre d'état.
    fn arrange(&self) {
        if self.laying_out.replace(true) {
            return;
        }
        let Some(content) = self.window.contentView() else {
            self.laying_out.set(false);
            return;
        };
        let size = content.bounds().size;
        let mode = self.mode.get();
        let (no_map, no_status) = (hidden(MINIMAP_KEY), hidden(STATUS_KEY));
        let bottom = if no_status { 0.0 } else { STATUS_HEIGHT };
        let right = if no_map { 0.0 } else { minimap::WIDTH };
        self.status.setHidden(no_status);
        self.minimap.setHidden(no_map);
        let height = (size.height - bottom).max(0.0);
        let no_toc = hidden(OUTLINE_KEY) || self.toc.is_empty();
        let left = if no_toc { 0.0 } else { toc::WIDTH + 1.0 };
        self.toc.view().setHidden(no_toc);
        self.separator.setHidden(no_toc);
        self.toc.view().setFrame(NSRect::new(NSPoint::new(0.0, bottom), NSSize::new(toc::WIDTH, height)));
        self.separator.setFrame(NSRect::new(NSPoint::new(toc::WIDTH, bottom), NSSize::new(1.0, height)));
        self.minimap.setFrame(NSRect::new(
            NSPoint::new(size.width - minimap::WIDTH, bottom),
            NSSize::new(minimap::WIDTH, height),
        ));
        let width = (size.width - left - right).max(0.0);
        let show_source = mode != Mode::Preview;
        let show_preview = mode != Mode::Raw;
        self.source_scroll.setHidden(!show_source);
        self.preview_scroll.setHidden(!show_preview);
        self.divider.setHidden(mode != Mode::Split);
        if mode == Mode::Split {
            let half = ((width - 1.0) / 2.0).max(0.0);
            self.source_scroll.setFrame(NSRect::new(NSPoint::new(left, bottom), NSSize::new(half, height)));
            self.divider.setFrame(NSRect::new(NSPoint::new(left + half, bottom), NSSize::new(1.0, height)));
            self.preview_scroll.setFrame(NSRect::new(
                NSPoint::new(left + half + 1.0, bottom),
                NSSize::new((width - half - 1.0).max(0.0), height),
            ));
        } else if show_source {
            self.source_scroll.setFrame(NSRect::new(NSPoint::new(left, bottom), NSSize::new(width, height)));
        } else {
            self.preview_scroll.setFrame(NSRect::new(NSPoint::new(left, bottom), NSSize::new(width, height)));
        }
        // Ne pas ramener la hauteur au viewport : ça ferait sauter le texte à chaque frappe.
        if show_source {
            fit_width(&self.source_view, &self.source_scroll);
        }
        if show_preview {
            fit_width(&self.preview, &self.preview_scroll);
        }
        self.laying_out.set(false);
    }
}

/// Vrai pour une molette, un glisser, ou un clic sur la minimap ou l'ascenseur.
fn user_scroll(doc: &Doc, event: &NSEvent, mtm: MainThreadMarker) -> bool {
    let kind = event.r#type();
    if kind == NSEventType::ScrollWheel {
        return true;
    }
    // Un glisser sur le texte sélectionne ; seul l'ascenseur et la minimap défilent.
    if kind != NSEventType::LeftMouseDown && kind != NSEventType::LeftMouseDragged {
        return false;
    }
    let Some(hit) = event
        .window(mtm)
        .and_then(|window| window.contentView())
        .and_then(|content| content.hitTest(event.locationInWindow()))
    else {
        return false;
    };
    if hit.isDescendantOf(&doc.minimap) {
        return true;
    }
    let mut current = Some(hit);
    while let Some(view) = current {
        if view.isKindOfClass(NSScroller::class()) {
            return true;
        }
        current = unsafe { view.superview() };
    }
    false
}

/// Ajuste la largeur du texte à la vue, en conservant la hauteur déjà mise en page.
fn fit_width(text: &NSTextView, scroll: &NSScrollView) {
    let visible = scroll.contentSize();
    let frame = text.frame().size;
    let height = frame.height.max(visible.height);
    if (frame.width - visible.width).abs() > 0.5 || frame.height + 0.5 < visible.height {
        text.setFrameSize(NSSize::new(visible.width, height));
    }
}

fn preview_to_source_range(source: &str, spans: &[Span], sel: NSRange) -> NSRange {
    let start = edit::source_byte(source, spans, sel.location);
    let end = edit::source_byte(source, spans, sel.location + sel.length);
    let lo = edit::byte_to_utf16(source, start.min(end));
    let hi = edit::byte_to_utf16(source, start.max(end));
    NSRange::new(lo, hi.saturating_sub(lo))
}

#[derive(Default)]
struct State {
    docs: RefCell<Vec<Rc<Doc>>>,
    scale: Cell<f64>,
    recent: RefCell<Option<Retained<NSMenu>>>,
}

define_class!(
    /// Vue texte : colonne de lecture centrée et glisser-déposer de fichiers.
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DieseTextView"]
    struct TextView;

    impl TextView {
        /// Un clic simple sur une case à cocher la bascule au lieu de placer le curseur.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let modified = event.modifierFlags().intersects(
                NSEventModifierFlags::Shift | NSEventModifierFlags::Control | NSEventModifierFlags::Command,
            );
            if !modified
                && let Some(index) = self.glyph_under(event)
                && let Some(delegate) = self.delegate()
            {
                let toggled: bool = unsafe { msg_send![&*delegate, toggleTaskIn: self, at: index] };
                if toggled {
                    return;
                }
            }
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            let side = ((size.width - COLUMN) / 2.0).max(28.0).floor();
            if self.textContainerInset().width != side {
                self.setTextContainerInset(NSSize::new(side, 28.0));
            }
        }

        #[unsafe(method(updateDragTypeRegistration))]
        fn update_drag_types(&self) {
            let types = NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]);
            self.registerForDraggedTypes(&types);
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _info: &AnyObject) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, _info: &AnyObject) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_drag(&self, _info: &AnyObject) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let board = info.draggingPasteboard();
            let Some(items) = board.pasteboardItems() else { return false.into() };
            let urls: Vec<_> = items
                .iter()
                .filter_map(|i| i.stringForType(unsafe { NSPasteboardTypeFileURL }))
                .filter_map(|s| NSURL::URLWithString(&s))
                .collect();
            if let Some(delegate) = NSApplication::sharedApplication(self.mtm()).delegate() {
                let app = NSApplication::sharedApplication(self.mtm());
                delegate.application_openURLs(&app, &NSArray::from_retained_slice(&urls));
            }
            !urls.is_empty()
        }

        #[unsafe(method(concludeDragOperation:))]
        fn conclude_drag(&self, _info: Option<&AnyObject>) {}
    }
);

impl TextView {
    /// Index du caractère dessiné sous le pointeur. L'index d'insertion ne suffit
    /// pas : il désigne aussi le voisin quand le clic tombe dans la marge.
    fn glyph_under(&self, event: &NSEvent) -> Option<usize> {
        let layout = unsafe { self.layoutManager() }?;
        let container = unsafe { self.textContainer() }?;
        let view = self.convertPoint_fromView(event.locationInWindow(), None);
        let origin = self.textContainerOrigin();
        let point = NSPoint::new(view.x - origin.x, view.y - origin.y);
        if layout.numberOfGlyphs() == 0 {
            return None;
        }
        let glyph = layout.glyphIndexForPoint_inTextContainer(point, &container);
        let rect = layout.boundingRectForGlyphRange_inTextContainer(NSRange::new(glyph, 1), &container);
        // Quelques points de tolérance : la case est petite.
        let inside = point.x >= rect.origin.x - 3.0
            && point.x <= rect.origin.x + rect.size.width + 3.0
            && point.y >= rect.origin.y
            && point.y <= rect.origin.y + rect.size.height;
        inside.then(|| layout.characterIndexForGlyphAtIndex(glyph))
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DieseDelegate"]
    #[ivars = State]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            let target: &AnyObject = self;
            let timer = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                    0.5,
                    target,
                    sel!(poll:),
                    None,
                    true,
                )
            };
            timer.setTolerance(0.2);
            NSApplication::sharedApplication(self.mtm()).activate();
            // Fichiers passés en ligne de commande (`open` passe, lui, par `openURLs`).
            for arg in std::env::args_os().skip(1) {
                let path = Path::new(&arg);
                if path.is_file() {
                    self.open(path);
                }
            }
            self.recover();
            if self.ivars().docs.borrow().is_empty() {
                self.choose_file();
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            for url in urls {
                if let Some(path) = url.path() {
                    self.open(Path::new(&path.to_string()));
                }
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, visible: bool) -> bool {
            if !visible && self.ivars().docs.borrow().is_empty() {
                self.choose_file();
            }
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            let docs = self.ivars().docs.borrow().clone();
            for doc in docs {
                if !self.confirm_close(&doc) {
                    return NSApplicationTerminateReply::TerminateCancel;
                }
            }
            NSApplicationTerminateReply::TerminateNow
        }

        // Quitter ne ferme pas les fenêtres une à une.
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            for doc in self.ivars().docs.borrow().clone() {
                doc.remember();
                doc.drop_draft();
            }
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restore(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, sender: &NSWindow) -> bool {
            let doc = {
                let docs = self.ivars().docs.borrow();
                docs.iter().find(|d| {
                    let window: &AnyObject = &d.window;
                    let sender: &AnyObject = sender;
                    std::ptr::eq(window, sender)
                }).cloned()
            };
            doc.is_none_or(|doc| self.confirm_close(&doc))
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, n: &NSNotification) {
            let Some(closed) = n.object() else { return };
            let is_closed = |d: &Rc<Doc>| {
                let w: &AnyObject = &d.window;
                std::ptr::eq(w, &*closed)
            };
            let doc = self.ivars().docs.borrow().iter().find(|d| is_closed(d)).cloned();
            if let Some(doc) = doc {
                doc.remember();
                doc.drop_draft();
            }
            self.ivars().docs.borrow_mut().retain(|d| !is_closed(d));
        }
    }

    unsafe impl NSTextDelegate for Delegate {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            let Some(doc) = self.doc_for_object(&object) else { return };
            if doc.updating.get() {
                return;
            }
            if same_obj(&doc.source_view, &object) {
                self.source_edited(&doc);
            } else if same_obj(&doc.preview, &object) {
                self.reconcile_preview(&doc);
            }
        }
    }

    unsafe impl NSTextViewDelegate for Delegate {
        #[unsafe(method(textViewDidChangeSelection:))]
        fn selection_changed(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            let Some(doc) = self.doc_for_object(&object) else { return };
            if doc.updating.get() {
                return;
            }
            doc.cursor.set(true);
            doc.sync_selection(same_obj(&doc.source_view, &object));
            doc.refresh();
        }

        /// Entrée dans la source poursuit la liste. ⌥Entrée reste un saut de ligne nu.
        #[unsafe(method(textView:doCommandBySelector:))]
        fn do_command(&self, view: &NSTextView, command: Sel) -> bool {
            if command != sel!(insertNewline:) {
                return false.into();
            }
            let Some(doc) = self.doc_for_view(view) else { return false.into() };
            let selection = NSText::selectedRange(view);
            if !same(&doc.source_view, view) || selection.length > 0 {
                return false.into();
            }
            let applied = {
                let source = doc.source.borrow();
                edit::source_return(&source, edit::utf16_to_byte(&source, selection.location))
            };
            let Some(applied) = applied else { return false.into() };
            let caret = applied.caret;
            self.apply_format(&doc, Formatted { source: applied.source, start: caret, end: caret });
            true
        }

        /// Le rendu n'est pas le document : la frappe est réécrite dans la source.
        #[unsafe(method(textView:shouldChangeTextInRange:replacementString:))]
        fn should_change(
            &self,
            view: &NSTextView,
            range: NSRange,
            replacement: Option<&NSString>,
        ) -> bool {
            let Some(doc) = self.doc_for_view(view) else { return true.into() };
            if doc.updating.get() || same(&doc.source_view, view) {
                return true.into();
            }
            let marked: bool = unsafe { msg_send![view, hasMarkedText] };
            if marked {
                return true.into();
            }
            let repl = replacement.map(|s| s.to_string()).unwrap_or_default();
            let applied = {
                let source = doc.source.borrow();
                let rendered = doc.rendered.borrow();
                let spans = doc.spans.borrow();
                edit::apply(&source, &rendered, &spans, range.location, range.location + range.length, &repl)
            };
            if !self.commit_source(&doc, &applied.source) {
                return false.into();
            }
            *doc.source.borrow_mut() = applied.source;
            doc.present(self.ivars().scale.get(), Caret::Source(applied.caret, applied.caret));
            doc.touch();
            false
        }

        #[unsafe(method(toggleTaskIn:at:))]
        fn toggle_task(&self, view: &NSTextView, index: usize) -> bool {
            let Some(doc) = self.doc_for_view(view) else { return false.into() };
            if same(&doc.source_view, view) {
                return false.into();
            }
            let Some(toggled) = edit::toggle_task(&doc.source.borrow(), &doc.spans.borrow(), index) else {
                return false.into();
            };
            if self.commit_source(&doc, &toggled) {
                *doc.source.borrow_mut() = toggled;
                // La case garde sa largeur : sélection et défilement restent en place.
                doc.present(self.ivars().scale.get(), Caret::Keep);
                doc.touch();
                doc.refresh();
            }
            true
        }

        #[unsafe(method(textView:clickedOnLink:atIndex:))]
        fn clicked_link(&self, view: &NSTextView, link: &AnyObject, index: usize) -> bool {
            let command = NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|event| {
                event.modifierFlags().0 & NSEventModifierFlags::Command.0 != 0
            });
            if !command {
                // Un clic simple place le curseur. Le lien s'ouvre avec ⌘.
                view.setSelectedRange(NSRange::new(index, 0));
                return true.into();
            }
            if let Some(s) = link.downcast_ref::<NSString>() {
                self.follow(view, &s.to_string());
            }
            true
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            if self.ivars().recent.borrow().as_deref() != Some(menu) {
                return;
            }
            let mtm = self.mtm();
            menu.removeAllItems();
            let urls = NSDocumentController::sharedDocumentController(mtm).recentDocumentURLs();
            for url in &urls {
                let Some(path) = url.path() else { continue };
                let name = url.lastPathComponent().unwrap_or_else(|| path.clone());
                let item = self.item(&name.to_string(), sel!(openRecent:), "");
                unsafe { item.setRepresentedObject(Some(&path)) };
                item.setToolTip(Some(&path));
                menu.addItem(&item);
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            menu.addItem(&self.item("Effacer le menu", sel!(clearRecent:), ""));
        }
    }

    impl Delegate {
        #[unsafe(method(newDocument:))]
        fn new_document(&self, _s: Option<&AnyObject>) {
            let doc = self.make_window(None);
            *doc.encoding.borrow_mut() = "UTF-8".into();
            *doc.ending.borrow_mut() = "LF".into();
            doc.present(self.ivars().scale.get(), Caret::Keep);
            self.ivars().docs.borrow_mut().push(doc.clone());
            doc.window.makeKeyAndOrderFront(None);
            doc.window.makeFirstResponder(Some(&doc.preview));
        }

        #[unsafe(method(openDocument:))]
        fn open_document(&self, _s: Option<&AnyObject>) {
            self.choose_file();
        }

        #[unsafe(method(saveDocument:))]
        fn save_document(&self, _s: Option<&AnyObject>) {
            if let Some(doc) = self.key_doc() {
                self.save_doc(&doc);
            }
        }

        #[unsafe(method(saveDocumentAs:))]
        fn save_document_as(&self, _s: Option<&AnyObject>) {
            if let Some(doc) = self.key_doc() {
                self.save_as(&doc);
            }
        }

        #[unsafe(method(openRecent:))]
        fn open_recent(&self, sender: &NSMenuItem) {
            if let Some(o) = sender.representedObject()
                && let Some(path) = o.downcast_ref::<NSString>() {
                    self.open(Path::new(&path.to_string()));
                }
        }

        #[unsafe(method(clearRecent:))]
        fn clear_recent(&self, _s: Option<&AnyObject>) {
            positions::clear();
            unsafe {
                NSDocumentController::sharedDocumentController(self.mtm()).clearRecentDocuments(None)
            };
        }

        #[unsafe(method(toggleBold:))]
        fn toggle_bold(&self, _s: Option<&AnyObject>) {
            self.emphasize(Emphasis::Bold);
        }

        #[unsafe(method(toggleItalic:))]
        fn toggle_italic(&self, _s: Option<&AnyObject>) {
            self.emphasize(Emphasis::Italic);
        }

        #[unsafe(method(alignTable:))]
        fn align_table(&self, _s: Option<&AnyObject>) {
            let Some(doc) = self.key_doc() else { return };
            let at = {
                let source = doc.source.borrow();
                if doc.focus_is_source() {
                    edit::utf16_to_byte(&source, NSText::selectedRange(&doc.source_view).location)
                } else {
                    edit::source_byte(&source, &doc.spans.borrow(), NSText::selectedRange(&doc.preview).location)
                }
            };
            let aligned = table::align(&doc.source.borrow(), at);
            let Some(formatted) = aligned else {
                NSBeep();
                return;
            };
            // Déjà aligné : ne rien marquer comme modifié.
            if formatted.source != *doc.source.borrow() {
                self.apply_format(&doc, formatted);
            }
        }

        #[unsafe(method(copyHtml:))]
        fn copy_html(&self, _s: Option<&AnyObject>) {
            let Some(doc) = self.key_doc() else { return };
            let html = {
                let source = doc.source.borrow();
                let selection = if doc.focus_is_source() {
                    let sel = NSText::selectedRange(&doc.source_view);
                    (sel.length > 0).then(|| {
                        let end = edit::utf16_to_byte(&source, sel.location + sel.length);
                        edit::utf16_to_byte(&source, sel.location)..end
                    })
                } else {
                    let sel = NSText::selectedRange(&doc.preview);
                    (sel.length > 0).then(|| {
                        let end = sel.location + sel.length;
                        let (lo, hi) = edit::selection_bytes(&source, &doc.spans.borrow(), sel.location, end);
                        // Une puce ou une image seule ne couvre aucun texte : viser son bloc.
                        lo..hi.max(lo + 1)
                    })
                };
                html::convert(&source, selection)
            };
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            // Une messagerie prend la version mise en forme (sans `charset`, les accents
            // se perdent), un champ de texte le code HTML.
            let rich = format!("<meta charset=\"utf-8\">{html}");
            board.setString_forType(&NSString::from_str(&rich), unsafe { NSPasteboardTypeHTML });
            board.setString_forType(&NSString::from_str(&html), unsafe { NSPasteboardTypeString });
        }

        #[unsafe(method(editLink:))]
        fn edit_link(&self, _s: Option<&AnyObject>) {
            let Some(doc) = self.key_doc() else { return };
            let Some((start, end)) = self.format_range(&doc) else { return };
            let unlinked = format::unlink(&doc.source.borrow(), start, end);
            let formatted = match unlinked {
                Some(formatted) => formatted,
                None => {
                    let Some(url) = self.ask_url() else { return };
                    format::link(&doc.source.borrow(), start, end, &url)
                }
            };
            self.apply_format(&doc, formatted);
        }

        #[unsafe(method(undo:))]
        fn undo_edit(&self, _s: Option<&AnyObject>) {
            if let Some(doc) = self.key_doc()
                && let Some(undo) = doc.source_view.undoManager() {
                    undo.undo();
                }
        }

        #[unsafe(method(redo:))]
        fn redo_edit(&self, _s: Option<&AnyObject>) {
            if let Some(doc) = self.key_doc()
                && let Some(undo) = doc.source_view.undoManager() {
                    undo.redo();
                }
        }

        /// Défilement ou redimensionnement d'une vue.
        #[unsafe(method(viewMoved:))]
        fn view_moved(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            let matches = |d: &Doc| {
                let preview: &AnyObject = &d.preview_scroll.contentView();
                let source: &AnyObject = &d.source_scroll.contentView();
                std::ptr::eq(preview, &*object) || std::ptr::eq(source, &*object)
            };
            let Ok(docs) = self.ivars().docs.try_borrow() else { return };
            let doc = docs.iter().find(|d| matches(d)).cloned();
            drop(docs);
            let Some(doc) = doc else { return };
            // La mise en page notifie aussi. Seul un geste de défilement
            // abandonne la ligne du caret pour celle du haut de la fenêtre.
            let scrolling = NSApplication::sharedApplication(self.mtm())
                .currentEvent()
                .is_some_and(|event| user_scroll(&doc, &event, self.mtm()));
            if scrolling && !doc.updating.get() && !doc.laying_out.get() {
                doc.cursor.set(false);
            }
            doc.refresh();
        }

        #[unsafe(method(contentResized:))]
        fn content_resized(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            let doc = {
                let Ok(docs) = self.ivars().docs.try_borrow() else { return };
                docs.iter().find(|d| {
                    d.window.contentView().is_some_and(|view| {
                        let view: &AnyObject = &view;
                        std::ptr::eq(view, &*object)
                    })
                }).cloned()
            };
            if let Some(doc) = doc {
                doc.arrange();
                doc.refresh();
            }
        }

        #[unsafe(method(showMode:))]
        fn show_mode_action(&self, sender: &NSMenuItem) {
            if let Some(doc) = self.key_doc() {
                self.apply_mode(&doc, mode_from(sender.tag()));
            }
        }

        #[unsafe(method(cycleMode:))]
        fn cycle_mode(&self, _s: Option<&AnyObject>) {
            if let Some(doc) = self.key_doc() {
                let next = match doc.mode.get() {
                    Mode::Preview => Mode::Split,
                    Mode::Split => Mode::Raw,
                    Mode::Raw => Mode::Preview,
                };
                self.apply_mode(&doc, next);
            }
        }

        /// Sélecteur « Rendu / Scindé / Brut » de la barre de titre.
        #[unsafe(method(modeChanged:))]
        fn mode_changed(&self, sender: &NSSegmentedControl) {
            let doc = self.ivars().docs.borrow().iter().find(|d| &*d.modes == sender).cloned();
            if let Some(doc) = doc {
                self.apply_mode(&doc, mode_from(sender.selectedSegment()));
            }
        }

        #[unsafe(method(toggleOutline:))]
        fn toggle_outline(&self, _s: Option<&AnyObject>) {
            self.toggle(OUTLINE_KEY);
        }

        #[unsafe(method(toggleMinimap:))]
        fn toggle_minimap(&self, _s: Option<&AnyObject>) {
            self.toggle(MINIMAP_KEY);
        }

        #[unsafe(method(toggleStatusBar:))]
        fn toggle_status_bar(&self, _s: Option<&AnyObject>) {
            self.toggle(STATUS_KEY);
        }

        #[unsafe(method(reload:))]
        fn reload(&self, _s: Option<&AnyObject>) {
            let Some(doc) = self.key_doc() else { return };
            if doc.path.borrow().is_none() {
                return;
            }
            if doc.dirty() {
                let discard = self.ask(
                    &format!("Recharger « {} » ?", doc.name()),
                    "Les modifications non enregistrées seront perdues.",
                    "Recharger",
                );
                if !discard {
                    return;
                }
            }
            let line = doc.top_line();
            if let Err(e) = doc.load(self.ivars().scale.get()) {
                self.alert(&format!("Impossible d'ouvrir « {} »", doc.name()), &e);
                return;
            }
            doc.scroll_to_line(line);
        }

        #[unsafe(method(zoomIn:))]
        fn zoom_in(&self, _s: Option<&AnyObject>) {
            self.set_scale(self.ivars().scale.get() * 1.1);
        }

        #[unsafe(method(zoomOut:))]
        fn zoom_out(&self, _s: Option<&AnyObject>) {
            self.set_scale(self.ivars().scale.get() / 1.1);
        }

        #[unsafe(method(zoomReset:))]
        fn zoom_reset(&self, _s: Option<&AnyObject>) {
            self.set_scale(1.0);
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu(&self, item: &NSMenuItem) -> bool {
            let action = item.action();
            let doc = self.key_doc();
            if action == Some(sel!(showMode:)) {
                let mode = doc.as_ref().map(|d| d.mode.get() as NSInteger).unwrap_or(0);
                item.setState(if item.tag() == mode { NSControlStateValueOn } else { NSControlStateValueOff });
                return doc.is_some().into();
            }
            let format = [sel!(toggleBold:), sel!(toggleItalic:), sel!(editLink:), sel!(alignTable:), sel!(copyHtml:)];
            if format.map(Some).contains(&action) {
                return doc.is_some().into();
            }
            if action == Some(sel!(undo:)) {
                return doc.is_some_and(|d| d.source_view.undoManager().is_some_and(|u| u.canUndo())).into();
            }
            if action == Some(sel!(redo:)) {
                return doc.is_some_and(|d| d.source_view.undoManager().is_some_and(|u| u.canRedo())).into();
            }
            if action == Some(sel!(saveDocument:)) || action == Some(sel!(saveDocumentAs:)) || action == Some(sel!(cycleMode:)) {
                return doc.is_some().into();
            }
            true
        }

        /// Recharge les fichiers modifiés sur le disque, sauf s'ils ont des changements locaux.
        #[unsafe(method(poll:))]
        fn poll(&self, _t: &NSTimer) {
            let scale = self.ivars().scale.get();
            for doc in self.ivars().docs.borrow().clone() {
                doc.keep_draft();
                let Some(path) = doc.path.borrow().clone() else { continue };
                let now = stamp(&path);
                if now.is_some() && now != doc.stamp.get() {
                    if doc.dirty() {
                        if !doc.disk.replace(true) {
                            doc.refresh();
                        }
                    } else if doc.load(scale).is_err() {
                        doc.stamp.set(now);
                    }
                }
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        unsafe { msg_send![super(this), init] }
    }

    /// Propose les brouillons laissés par une session interrompue.
    fn recover(&self) {
        let Some(dir) = drafts::directory() else { return };
        for (file, draft) in drafts::list(&dir) {
            // Une autre instance ouverte s'occupe encore du sien.
            let alive = drafts::owner(&file)
                .and_then(|pid| i32::try_from(pid).ok())
                .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
                .is_some_and(|app| app.bundleIdentifier().is_some_and(|id| id.to_string() == BUNDLE_ID));
            if alive {
                continue;
            }
            let name = draft
                .path
                .as_ref()
                .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "Sans titre".into());
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&NSString::from_str(&format!("Restaurer « {name} » ?")));
            alert.setInformativeText(ns_string!(
                "Dièse s'est arrêtée avant que vos modifications soient enregistrées."
            ));
            alert.addButtonWithTitle(ns_string!("Restaurer"));
            alert.addButtonWithTitle(ns_string!("Supprimer"));
            let later = alert.addButtonWithTitle(ns_string!("Plus tard"));
            later.setKeyEquivalent(&NSString::from_str("\u{1b}"));
            let response = alert.runModal();
            if response == NSAlertFirstButtonReturn {
                self.restore(&file, draft);
            } else if response == NSAlertSecondButtonReturn {
                let _ = std::fs::remove_file(&file);
            }
        }
    }

    /// Rouvre le document et y remet le texte du brouillon, comme une édition
    /// non enregistrée : Annuler revient au fichier du disque.
    fn restore(&self, file: &Path, draft: Draft) {
        let scale = self.ivars().scale.get();
        let doc = match draft.path.as_deref() {
            Some(path) if path.exists() => {
                self.open(path);
                let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
                let found = self.ivars().docs.borrow().iter().find(|d| d.path.borrow().as_ref() == Some(&path)).cloned();
                // Illisible pour l'instant : le brouillon reste pour plus tard.
                let Some(doc) = found else { return };
                if draft.text == *doc.source.borrow() {
                    let _ = std::fs::remove_file(file);
                    return;
                }
                // Modifié depuis : enregistrer demandera confirmation.
                doc.disk.set(draft.base != doc.stamp.get());
                doc
            }
            // Jamais enregistré, ou fichier disparu depuis.
            _ => {
                let doc = self.make_window(draft.path.clone());
                *doc.encoding.borrow_mut() = draft.encoding.clone();
                *doc.ending.borrow_mut() = draft.ending.clone();
                doc.present(scale, Caret::Keep);
                self.ivars().docs.borrow_mut().push(doc.clone());
                doc.window.makeKeyAndOrderFront(None);
                doc.window.makeFirstResponder(Some(&doc.preview));
                doc
            }
        };
        if !self.commit_source(&doc, &draft.text) {
            return;
        }
        *doc.source.borrow_mut() = draft.text;
        doc.present(scale, Caret::Keep);
        doc.touch();
        // L'ancien n'est retiré qu'une fois le nouveau écrit.
        doc.keep_draft();
        if doc.draft.borrow().is_some() || !doc.dirty() {
            let _ = std::fs::remove_file(file);
        }
    }

    fn key_doc(&self) -> Option<Rc<Doc>> {
        let app = NSApplication::sharedApplication(self.mtm());
        let window = app.keyWindow().or_else(|| app.mainWindow());
        self.ivars().docs.borrow().iter().find(|d| Some(&d.window) == window.as_ref()).cloned()
    }

    fn doc_for_view(&self, view: &NSTextView) -> Option<Rc<Doc>> {
        self.ivars().docs.borrow().iter().find(|d| same(&d.preview, view) || same(&d.source_view, view)).cloned()
    }

    fn doc_for_object(&self, object: &AnyObject) -> Option<Rc<Doc>> {
        self.ivars().docs.borrow().iter().find(|d| same_obj(&d.preview, object) || same_obj(&d.source_view, object)).cloned()
    }

    /// Applique le texte à la vue source pour qu'Annuler s'y enregistre.
    fn commit_source(&self, doc: &Doc, new_text: &str) -> bool {
        let current = doc.source_view.string().to_string();
        if current == new_text {
            return true;
        }
        let (start, old_end, new_end) = edit::splice_bounds(&current, new_text);
        let loc = edit::byte_to_utf16(&current, start);
        let len = edit::byte_to_utf16(&current, old_end) - loc;
        let repl = &new_text[start..new_end];
        let ns = NSString::from_str(repl);
        let range = NSRange::new(loc, len);
        let was = doc.updating.replace(true);
        let ok = doc.source_view.shouldChangeTextInRange_replacementString(range, Some(&ns));
        if ok {
            if let Some(storage) = unsafe { doc.source_view.textStorage() } {
                storage.replaceCharactersInRange_withString(range, &ns);
            }
            doc.source_view.didChangeText();
            let caret = edit::byte_to_utf16(new_text, start + repl.len());
            let caret_range = NSRange::new(caret, 0);
            doc.source_view.setSelectedRange(caret_range);
            if doc.shows_source() {
                doc.source_view.scrollRangeToVisible(caret_range);
            }
        }
        doc.updating.set(was);
        ok
    }

    fn source_edited(&self, doc: &Doc) {
        let mut text = doc.source_view.string().to_string();
        if text.contains('\r') {
            let sel = NSText::selectedRange(&doc.source_view);
            text = source::normalize(&text);
            doc.updating.set(true);
            doc.source_view.setString(&NSString::from_str(&text));
            doc.apply_source_font(self.ivars().scale.get());
            doc.source_view.setSelectedRange(sel);
            doc.updating.set(false);
        }
        let sel = NSText::selectedRange(&doc.source_view);
        let start = edit::utf16_to_byte(&text, sel.location);
        let end = edit::utf16_to_byte(&text, sel.location + sel.length);
        *doc.source.borrow_mut() = text;
        doc.present(self.ivars().scale.get(), Caret::Source(start, end));
        doc.touch();
    }

    /// Fin de saisie marquée : le rendu a changé sans passer par `shouldChange`.
    fn reconcile_preview(&self, doc: &Doc) {
        let marked: bool = unsafe { msg_send![&*doc.preview, hasMarkedText] };
        if marked || doc.updating.get() {
            return;
        }
        let current = doc.preview.string().to_string();
        let previous = doc.rendered.borrow().clone();
        if current == previous {
            return;
        }
        let (start, old_end, new_end) = edit::splice_bounds(&previous, &current);
        let a = edit::byte_to_utf16(&previous, start);
        let b = edit::byte_to_utf16(&previous, old_end);
        let repl = current[start..new_end].to_owned();
        let applied = {
            let source = doc.source.borrow();
            let spans = doc.spans.borrow();
            edit::apply(&source, &previous, &spans, a, b, &repl)
        };
        if self.commit_source(doc, &applied.source) {
            *doc.source.borrow_mut() = applied.source;
            doc.present(self.ivars().scale.get(), Caret::Source(applied.caret, applied.caret));
            doc.touch();
        }
    }

    /// Sélection à mettre en forme, en octets de la source. Dans le code, les
    /// marques s'écriraient telles quelles : rien à faire.
    fn format_range(&self, doc: &Doc) -> Option<(usize, usize)> {
        let source = doc.source.borrow();
        let (start, end) = if doc.focus_is_source() {
            let sel = NSText::selectedRange(&doc.source_view);
            (edit::utf16_to_byte(&source, sel.location), edit::utf16_to_byte(&source, sel.location + sel.length))
        } else {
            let sel = NSText::selectedRange(&doc.preview);
            edit::selection_bytes(&source, &doc.spans.borrow(), sel.location, sel.location + sel.length)
        };
        let in_code = doc.spans.borrow().iter().any(|s| s.code && s.direct && s.src <= start && start <= s.src + s.src_len);
        if in_code {
            NSBeep();
            return None;
        }
        Some((start, end))
    }

    fn emphasize(&self, style: Emphasis) {
        let Some(doc) = self.key_doc() else { return };
        let Some((start, end)) = self.format_range(&doc) else { return };
        let formatted = format::toggle(&doc.source.borrow(), start, end, style);
        // Une paire vide ne se voit pas dans le rendu (`****` y devient un filet).
        if start == end && formatted.start == formatted.end && !doc.focus_is_source() {
            NSBeep();
            return;
        }
        self.apply_format(&doc, formatted);
    }

    /// Écrit la mise en forme comme une édition, et garde le passage sélectionné.
    fn apply_format(&self, doc: &Doc, formatted: Formatted) {
        let Formatted { source, start, end } = formatted;
        if !self.commit_source(doc, &source) {
            return;
        }
        let range = {
            let lo = edit::byte_to_utf16(&source, start);
            NSRange::new(lo, edit::byte_to_utf16(&source, end) - lo)
        };
        *doc.source.borrow_mut() = source;
        doc.present(self.ivars().scale.get(), Caret::Source(start, end));
        let was = doc.updating.replace(true);
        doc.source_view.setSelectedRange(range);
        doc.updating.set(was);
        doc.cursor.set(true);
        doc.touch();
        doc.refresh();
    }

    /// Demande l'adresse d'un lien, préremplie avec celle du presse-papiers.
    fn ask_url(&self) -> Option<String> {
        let mtm = self.mtm();
        let copied = NSPasteboard::generalPasteboard()
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|s| s.to_string().trim().to_owned())
            .filter(|s| {
                ["http://", "https://", "mailto:"].iter().any(|p| s.starts_with(p)) && !s.contains('\n')
            });
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(260.0, 24.0)),
        );
        field.setStringValue(&NSString::from_str(copied.as_deref().unwrap_or("")));
        field.setPlaceholderString(Some(ns_string!("https://… ou fichier.md")));
        let alert = NSAlert::new(mtm);
        alert.setMessageText(ns_string!("Adresse du lien"));
        alert.setAccessoryView(Some(&field));
        alert.addButtonWithTitle(ns_string!("Ajouter"));
        let cancel = alert.addButtonWithTitle(ns_string!("Annuler"));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        alert.window().setInitialFirstResponder(Some(&field));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        Some(field.stringValue().to_string().trim().to_owned()).filter(|s| !s.is_empty())
    }

    fn apply_mode(&self, doc: &Doc, mode: Mode) {
        doc.modes.setSelectedSegment(mode as isize);
        if doc.mode.get() == mode {
            return;
        }
        let line = doc.top_line();
        let caret = doc.caret_byte();
        doc.mode.set(mode);
        doc.arrange();
        doc.present(self.ivars().scale.get(), Caret::Keep);
        doc.place_caret(caret);
        doc.scroll_to_line(line);
        let focus: &NSTextView = if mode == Mode::Raw { &doc.source_view } else { &doc.preview };
        doc.window.makeFirstResponder(Some(focus));
        doc.refresh();
    }

    fn confirm_close(&self, doc: &Doc) -> bool {
        if !doc.dirty() {
            return true;
        }
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("Enregistrer « {} » ?", doc.name())));
        alert.setInformativeText(ns_string!("Les modifications seront perdues si vous ne les enregistrez pas."));
        alert.addButtonWithTitle(ns_string!("Enregistrer"));
        alert.addButtonWithTitle(ns_string!("Ne pas enregistrer"));
        let cancel = alert.addButtonWithTitle(ns_string!("Annuler"));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        let response = alert.runModal();
        if response == NSAlertFirstButtonReturn {
            self.save_doc(doc)
        } else {
            response == NSAlertSecondButtonReturn
        }
    }

    fn confirm_overwrite(&self, doc: &Doc) -> bool {
        self.ask(
            &format!("« {} » a changé sur le disque", doc.name()),
            "L'enregistrer remplacera ces changements.",
            "Enregistrer",
        )
    }

    fn ask(&self, title: &str, message: &str, confirm: &str) -> bool {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str(confirm));
        let cancel = alert.addButtonWithTitle(ns_string!("Annuler"));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        alert.runModal() == NSAlertFirstButtonReturn
    }

    fn save_doc(&self, doc: &Doc) -> bool {
        if doc.path.borrow().is_none() {
            return self.save_as(doc);
        }
        // Comparer aussi maintenant : la surveillance peut avoir un temps de retard.
        let moved = doc.path.borrow().as_deref().and_then(stamp).is_some_and(|now| Some(now) != doc.stamp.get());
        if (doc.disk.get() || moved) && !self.confirm_overwrite(doc) {
            return false;
        }
        self.finish_save(doc)
    }

    fn save_as(&self, doc: &Doc) -> bool {
        let mtm = self.mtm();
        let panel = NSSavePanel::savePanel(mtm);
        let types = NSArray::from_retained_slice(&[
            NSString::from_str("md"),
            NSString::from_str("markdown"),
            NSString::from_str("txt"),
        ]);
        // `allowedContentTypes` passe par UTType, qui n'est pas une dépendance du projet.
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&types));
        panel.setCanCreateDirectories(true);
        let suggested = doc
            .path
            .borrow()
            .as_ref()
            .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Sans titre.md".into());
        panel.setNameFieldStringValue(&NSString::from_str(&suggested));
        if let Some(dir) = doc.path.borrow().as_ref().and_then(|p| p.parent()).and_then(|p| p.to_str()) {
            panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(dir))));
        }
        if panel.runModal() != NSModalResponseOK {
            return false;
        }
        let Some(url) = panel.URL() else { return false };
        let Some(path) = url.path() else { return false };
        *doc.path.borrow_mut() = Some(PathBuf::from(path.to_string()));
        doc.retitle();
        doc.disk.set(false);
        self.finish_save(doc)
    }

    fn finish_save(&self, doc: &Doc) -> bool {
        match doc.write() {
            Ok(()) => {
                self.note_recent(doc);
                doc.present(self.ivars().scale.get(), Caret::Keep);
                true
            }
            Err(e) => {
                self.alert(&format!("Impossible d'enregistrer « {} »", doc.name()), &e);
                false
            }
        }
    }

    fn note_recent(&self, doc: &Doc) {
        let Some(path) = doc.path.borrow().clone() else { return };
        let Some(path) = path.to_str() else { return };
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        NSDocumentController::sharedDocumentController(self.mtm()).noteNewRecentDocumentURL(&url);
    }

    /// Ajoute le sélecteur de mode à droite de la barre de titre.
    fn mode_control(&self, window: &NSWindow) -> Retained<NSSegmentedControl> {
        let mtm = self.mtm();
        let labels = NSArray::from_retained_slice(&[
            NSString::from_str("Rendu"),
            NSString::from_str("Scindé"),
            NSString::from_str("Brut"),
        ]);
        let target: &AnyObject = self;
        let control = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &labels,
                NSSegmentSwitchTracking::SelectOne,
                Some(target),
                Some(sel!(modeChanged:)),
                mtm,
            )
        };
        control.setSelectedSegment(0);
        control.setControlSize(NSControlSize::Small);
        control.setRefusesFirstResponder(true);
        control.sizeToFit();

        let size = control.frame().size;
        let holder = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width + 10.0, size.height + 8.0)),
        );
        control.setFrameOrigin(NSPoint::new(0.0, 4.0));
        holder.addSubview(&control);
        let accessory = NSTitlebarAccessoryViewController::new(mtm);
        accessory.setView(&holder);
        accessory.setLayoutAttribute(NSLayoutAttribute::Right);
        window.addTitlebarAccessoryViewController(&accessory);
        control
    }

    fn toggle(&self, key: &str) {
        NSUserDefaults::standardUserDefaults().setBool_forKey(!hidden(key), &NSString::from_str(key));
        for doc in self.ivars().docs.borrow().clone() {
            let line = doc.top_line();
            doc.arrange();
            doc.scroll_to_line(line);
            doc.refresh();
        }
    }

    fn alert(&self, title: &str, message: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.runModal();
    }

    fn choose_file(&self) {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setAllowsMultipleSelection(true);
        panel.setCanChooseDirectories(false);
        if panel.runModal() == NSModalResponseOK {
            for url in &panel.URLs() {
                if let Some(path) = url.path() {
                    self.open(Path::new(&path.to_string()));
                }
            }
        }
    }

    fn open(&self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let existing = self
            .ivars()
            .docs
            .borrow()
            .iter()
            .find(|d| d.path.borrow().as_deref() == Some(path.as_path()))
            .cloned();
        if let Some(doc) = existing {
            doc.window.makeKeyAndOrderFront(None);
            return;
        }
        let doc = self.make_window(Some(path));
        if let Err(e) = doc.load(self.ivars().scale.get()) {
            let name = doc.name();
            doc.window.close();
            self.alert(&format!("Impossible d'ouvrir « {name} »"), &e);
            return;
        }
        self.ivars().docs.borrow_mut().push(doc.clone());
        doc.window.makeKeyAndOrderFront(None);
        doc.window.makeFirstResponder(Some(&doc.preview));
        doc.resume();
        doc.refresh();
        self.note_recent(&doc);
    }

    fn make_window(&self, path: Option<PathBuf>) -> Rc<Doc> {
        let mtm = self.mtm();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1100.0, 780.0));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let title = match &path {
            Some(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            None => {
                let n = self.ivars().docs.borrow().iter().filter(|d| d.path.borrow().is_none()).count();
                if n == 0 {
                    "Sans titre".into()
                } else {
                    format!("Sans titre {}", n + 1)
                }
            }
        };
        window.setTitle(&NSString::from_str(&title));
        if let Some(path) = &path {
            window.setRepresentedFilename(&NSString::from_str(&path.to_string_lossy()));
        }
        window.setTabbingIdentifier(ns_string!("diese"));
        window.setMinSize(NSSize::new(360.0, 240.0));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.center();
        if let Some(last) = self.ivars().docs.borrow().last() {
            let o = last.window.frame().origin;
            window.setFrameOrigin(NSPoint::new(o.x + 24.0, o.y - 24.0));
        }

        let (preview, preview_scroll) = self.editor(frame);
        preview.setRichText(true);
        preview.setAllowsUndo(false);
        let (source_view, source_scroll) = self.editor(frame);
        source_view.setRichText(false);
        source_view.setAllowsUndo(true);

        let minimap = Minimap::new(mtm, frame, preview.clone());
        minimap.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewHeightSizable);
        let (status, position, details) = self.status_bar(frame.size.width);
        let toc = Toc::new(mtm, frame, preview.clone());
        toc.view().setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        let separator = self.separator(frame.size.height);
        let divider = self.separator(frame.size.height);

        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        content.addSubview(toc.view());
        content.addSubview(&separator);
        content.addSubview(&source_scroll);
        content.addSubview(&divider);
        content.addSubview(&preview_scroll);
        content.addSubview(&minimap);
        content.addSubview(&status);
        window.setContentView(Some(&content));

        let center = NSNotificationCenter::defaultCenter();
        let observer: &AnyObject = self;
        for scroll in [&preview_scroll, &source_scroll] {
            let clip = scroll.contentView();
            clip.setPostsBoundsChangedNotifications(true);
            clip.setPostsFrameChangedNotifications(true);
            for name in unsafe { [NSViewBoundsDidChangeNotification, NSViewFrameDidChangeNotification] } {
                unsafe { center.addObserver_selector_name_object(observer, sel!(viewMoved:), Some(name), Some(&clip)) };
            }
        }
        content.setPostsFrameChangedNotifications(true);
        content.setPostsBoundsChangedNotifications(true);
        for name in unsafe { [NSViewBoundsDidChangeNotification, NSViewFrameDidChangeNotification] } {
            unsafe { center.addObserver_selector_name_object(observer, sel!(contentResized:), Some(name), Some(&content)) };
        }

        let modes = self.mode_control(&window);
        let doc = Rc::new(Doc {
            path: RefCell::new(path),
            window,
            preview,
            preview_scroll,
            source_view,
            source_scroll,
            divider,
            minimap,
            toc,
            separator,
            status,
            position,
            details,
            anchors: RefCell::default(),
            info: RefCell::default(),
            cursor: Cell::new(false),
            mode: Cell::new(Mode::Preview),
            modes,
            stamp: Cell::new(None),
            source: RefCell::default(),
            saved: RefCell::default(),
            encoding: RefCell::new("UTF-8".into()),
            ending: RefCell::new("LF".into()),
            spans: RefCell::default(),
            rendered: RefCell::default(),
            updating: Cell::new(false),
            laying_out: Cell::new(false),
            disk: Cell::new(false),
            draft: RefCell::default(),
        });
        doc.apply_source_font(self.ivars().scale.get());
        doc.arrange();
        doc.preview.updateDragTypeRegistration();
        doc.source_view.updateDragTypeRegistration();
        doc
    }

    /// Les deux volets éditent. Les substitutions automatiques casseraient le Markdown.
    fn editor(&self, frame: NSRect) -> (Retained<NSTextView>, Retained<NSScrollView>) {
        let mtm = self.mtm();
        // TextKit 1 : nécessaire pour les tableaux (`NSTextTable`).
        let text: Retained<TextView> = unsafe { msg_send![TextView::alloc(mtm), initUsingTextLayoutManager: false] };
        let text: Retained<NSTextView> = Retained::into_super(text);
        text.setFrame(frame);
        text.setEditable(true);
        text.setSelectable(true);
        text.setImportsGraphics(false);
        text.setUsesFindBar(true);
        text.setUsesFontPanel(false);
        text.setIncrementalSearchingEnabled(true);
        text.setDrawsBackground(true);
        text.setBackgroundColor(&NSColor::textBackgroundColor());
        text.setTextColor(Some(&NSColor::labelColor()));
        text.setInsertionPointColor(Some(&NSColor::labelColor()));
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setMinSize(NSSize::new(0.0, 0.0));
        text.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        text.setAutomaticQuoteSubstitutionEnabled(false);
        text.setAutomaticDashSubstitutionEnabled(false);
        text.setAutomaticTextReplacementEnabled(false);
        text.setAutomaticSpellingCorrectionEnabled(false);
        text.setContinuousSpellCheckingEnabled(false);
        text.setGrammarCheckingEnabled(false);
        text.setAutomaticLinkDetectionEnabled(false);
        text.setSmartInsertDeleteEnabled(false);
        if let Some(container) = unsafe { text.textContainer() } {
            container.setWidthTracksTextView(true);
        }
        text.setDelegate(Some(ProtocolObject::from_ref(self)));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setDocumentView(Some(&text));
        (text, scroll)
    }

    fn separator(&self, height: f64) -> Retained<NSBox> {
        let separator = NSBox::initWithFrame(
            NSBox::alloc(self.mtm()),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, height)),
        );
        separator.setBoxType(NSBoxType::Separator);
        separator.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        separator
    }

    /// Barre d'état : position à gauche, informations du fichier à droite.
    fn status_bar(&self, width: f64) -> (Retained<NSView>, Retained<NSTextField>, Retained<NSTextField>) {
        let mtm = self.mtm();
        let rect = |x: f64, y: f64, w: f64, h: f64| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let bar = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, width, STATUS_HEIGHT));
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        let line = NSBox::initWithFrame(NSBox::alloc(mtm), rect(0.0, STATUS_HEIGHT - 1.0, width, 1.0));
        line.setBoxType(NSBoxType::Separator);
        line.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        bar.addSubview(&line);

        let label = |x: f64, w: f64| {
            let field = NSTextField::labelWithString(ns_string!(""), mtm);
            field.setFrame(rect(x, 3.0, w, 16.0));
            field.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightRegular })));
            field.setTextColor(Some(&NSColor::secondaryLabelColor()));
            field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            bar.addSubview(&field);
            field
        };
        let split = (width * 0.4).floor();
        let position = label(10.0, split - 10.0);
        position.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMaxXMargin);
        let details = label(split, width - split - 10.0);
        details.setAlignment(NSTextAlignment::Right);
        details.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinXMargin);
        (bar, position, details)
    }

    /// Liens : web et courriel vers le système, Markdown local dans l'appli,
    /// tout autre fichier est seulement montré dans le Finder.
    fn follow(&self, view: &NSTextView, link: &str) {
        let Some(doc) = self.doc_for_view(view) else { return };
        if let Some(anchor) = link.strip_prefix('#') {
            let anchor = percent_decode(anchor).to_lowercase();
            if let Some(pos) = doc.anchors.borrow().get(&anchor).copied() {
                scroll::reveal(&doc.preview, pos, Place::Top);
            }
            return;
        }
        let lower = link.to_ascii_lowercase();
        let workspace = NSWorkspace::sharedWorkspace();
        if ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) {
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(link)) {
                workspace.openURL(&url);
            }
            return;
        }
        let local = link.strip_prefix("file://").unwrap_or(link);
        let local = local.split(['#', '?']).next().unwrap_or("");
        if local.split('/').next().is_some_and(|s| s.contains(':')) {
            return;
        }
        let target = doc.base().join(percent_decode(local));
        if !target.exists() {
            return;
        }
        let markdown = target
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["md", "markdown", "mdown", "mkd", "txt"].contains(&e.to_ascii_lowercase().as_str()));
        if markdown {
            self.open(&target);
        } else if let Some(p) = target.to_str() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(p));
            workspace.activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        }
    }

    fn set_scale(&self, scale: f64) {
        let scale = scale.clamp(0.6, 2.5);
        self.ivars().scale.set(scale);
        NSUserDefaults::standardUserDefaults().setDouble_forKey(scale, &NSString::from_str(SCALE_KEY));
        for doc in self.ivars().docs.borrow().iter() {
            doc.apply_source_font(scale);
            doc.present(scale, Caret::Keep);
        }
    }

    fn item(&self, title: &str, action: Sel, key: &str) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
        // Les actions propres à l'appli visent le délégué ; les autres suivent
        // la chaîne des répondeurs (couper, copier, coller, chercher).
        let own = [
            sel!(newDocument:),
            sel!(openDocument:),
            sel!(saveDocument:),
            sel!(saveDocumentAs:),
            sel!(openRecent:),
            sel!(clearRecent:),
            sel!(undo:),
            sel!(redo:),
            sel!(toggleBold:),
            sel!(toggleItalic:),
            sel!(editLink:),
            sel!(alignTable:),
            sel!(copyHtml:),
            sel!(reload:),
            sel!(zoomIn:),
            sel!(zoomOut:),
            sel!(zoomReset:),
            sel!(showMode:),
            sel!(cycleMode:),
            sel!(toggleOutline:),
            sel!(toggleMinimap:),
            sel!(toggleStatusBar:),
        ];
        if own.contains(&action) {
            let target: &AnyObject = self;
            unsafe { item.setTarget(Some(target)) };
        }
        item
    }

    fn build_menus(&self, app: &NSApplication) {
        let mtm = self.mtm();
        let main = NSMenu::new(mtm);
        let menu = |title: &str| {
            let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
            let holder = NSMenuItem::new(mtm);
            holder.setSubmenu(Some(&sub));
            main.addItem(&holder);
            sub
        };
        let add = |m: &NSMenu, title: &str, action: Sel, key: &str| {
            let item = self.item(title, action, key);
            m.addItem(&item);
            item
        };
        let separator = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));
        let find = |m: &NSMenu, title: &str, key: &str, action: NSTextFinderAction| {
            add(m, title, sel!(performTextFinderAction:), key).setTag(action.0);
        };
        let mode_item = |m: &NSMenu, title: &str, key: &str, tag: NSInteger| {
            let item = add(m, title, sel!(showMode:), key);
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
            item.setTag(tag);
        };

        let m = menu("Dièse");
        add(&m, "À propos de Dièse", sel!(orderFrontStandardAboutPanel:), "");
        separator(&m);
        add(&m, "Masquer Dièse", sel!(hide:), "h");
        add(&m, "Masquer les autres", sel!(hideOtherApplications:), "h")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        add(&m, "Tout afficher", sel!(unhideAllApplications:), "");
        separator(&m);
        add(&m, "Quitter Dièse", sel!(terminate:), "q");

        let m = menu("Fichier");
        add(&m, "Nouveau", sel!(newDocument:), "n");
        add(&m, "Ouvrir…", sel!(openDocument:), "o");
        let holder = NSMenuItem::new(mtm);
        holder.setTitle(ns_string!("Ouvrir l'élément récent"));
        let recent = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Récents"));
        recent.setDelegate(Some(ProtocolObject::from_ref(self)));
        holder.setSubmenu(Some(&recent));
        m.addItem(&holder);
        *self.ivars().recent.borrow_mut() = Some(recent);
        separator(&m);
        add(&m, "Enregistrer", sel!(saveDocument:), "s");
        add(&m, "Enregistrer sous…", sel!(saveDocumentAs:), "S");
        add(&m, "Recharger", sel!(reload:), "r");
        separator(&m);
        add(&m, "Imprimer…", sel!(printView:), "p");
        add(&m, "Fermer", sel!(performClose:), "w");

        let m = menu("Édition");
        add(&m, "Annuler", sel!(undo:), "z");
        add(&m, "Rétablir", sel!(redo:), "Z");
        separator(&m);
        add(&m, "Couper", sel!(cut:), "x");
        add(&m, "Copier", sel!(copy:), "c");
        add(&m, "Copier en HTML", sel!(copyHtml:), "c")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        add(&m, "Coller", sel!(paste:), "v");
        add(&m, "Tout sélectionner", sel!(selectAll:), "a");
        separator(&m);
        find(&m, "Rechercher…", "f", NSTextFinderAction::ShowFindInterface);
        find(&m, "Rechercher le suivant", "g", NSTextFinderAction::NextMatch);
        find(&m, "Rechercher le précédent", "G", NSTextFinderAction::PreviousMatch);
        find(&m, "Rechercher la sélection", "e", NSTextFinderAction::SetSearchString);

        let m = menu("Format");
        add(&m, "Gras", sel!(toggleBold:), "b");
        add(&m, "Italique", sel!(toggleItalic:), "i");
        add(&m, "Lien…", sel!(editLink:), "k");
        separator(&m);
        add(&m, "Aligner le tableau", sel!(alignTable:), "t")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);

        let m = menu("Présentation");
        add(&m, "Agrandir le texte", sel!(zoomIn:), "+");
        add(&m, "Réduire le texte", sel!(zoomOut:), "-");
        add(&m, "Taille réelle", sel!(zoomReset:), "0");
        separator(&m);
        mode_item(&m, "Rendu", "1", 0);
        mode_item(&m, "Scindé", "2", 1);
        mode_item(&m, "Brut", "3", 2);
        add(&m, "Mode suivant", sel!(cycleMode:), "u")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        separator(&m);
        add(&m, "Afficher/masquer le sommaire", sel!(toggleOutline:), "s")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
        add(&m, "Afficher/masquer la minimap", sel!(toggleMinimap:), "m")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
        add(&m, "Afficher/masquer la barre d'état", sel!(toggleStatusBar:), "/");
        separator(&m);
        add(&m, "Plein écran", sel!(toggleFullScreen:), "f")
            .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);

        let m = menu("Fenêtre");
        add(&m, "Placer dans le Dock", sel!(performMiniaturize:), "m");
        add(&m, "Réduire/agrandir", sel!(performZoom:), "");

        app.setMainMenu(Some(&main));
        app.setWindowsMenu(Some(&m));
    }
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("thread principal");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = Delegate::new(mtm);
    let saved = NSUserDefaults::standardUserDefaults().doubleForKey(&NSString::from_str(SCALE_KEY));
    delegate.ivars().scale.set(if saved > 0.0 { saved.clamp(0.6, 2.5) } else { 1.0 });
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    delegate.build_menus(&app);
    app.run();
}
