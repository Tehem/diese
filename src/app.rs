//! Fenêtres, menus, ouverture de fichiers et rechargement automatique.

use crate::minimap::{self, Minimap};
use crate::positions;
use diese::render::{self, Document};
use crate::scroll::{self, Place};
use crate::toc::{self, Toc};
use diese::{outline, percent_decode, source, style};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

const SCALE_KEY: &str = "scale";
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const COLUMN: f64 = 780.0;
const MINIMAP_KEY: &str = "hideMinimap";
const STATUS_KEY: &str = "hideStatusBar";
const OUTLINE_KEY: &str = "hideOutline";
const STATUS_HEIGHT: f64 = 24.0;

struct Doc {
    path: PathBuf,
    window: Retained<NSWindow>,
    text: Retained<NSTextView>,
    scroll: Retained<NSScrollView>,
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
    /// Texte brut plutôt que rendu.
    raw: Cell<bool>,
    mode: Retained<NSSegmentedControl>,
    stamp: Cell<Option<(SystemTime, u64)>>,
}

/// Données de la barre d'état, calculées au chargement.
#[derive(Default)]
struct Info {
    lines: Vec<(usize, u32)>,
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

impl Doc {
    /// (Re)charge le fichier en conservant la position de lecture.
    fn load(&self, scale: f64) -> Result<(), String> {
        let started = Instant::now();
        let now = stamp(&self.path);
        let source = read(&self.path)?;
        let rendered = render::render(&source.text);
        let words = rendered.text.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count();
        let doc = if self.raw.get() { render::raw(&source.text, &rendered) } else { rendered };
        let parsed = started.elapsed();
        let base = self.path.parent().unwrap_or(Path::new("/"));
        let content = style::attributed(&doc, base, scale);
        let styled = started.elapsed();

        // La mise en page paresseuse accélère les très gros fichiers, mais AppKit
        // calcule des positions fausses avec les tableaux et autres blocs.
        if let Some(layout) = unsafe { self.text.layoutManager() } {
            let plain = doc.paras.iter().all(|p| p.blocks.is_empty());
            layout.setAllowsNonContiguousLayout(plain && doc.text.len() > 500_000);
        }
        let origin = self.scroll.documentVisibleRect().origin;
        if let Some(storage) = unsafe { self.text.textStorage() } {
            storage.setAttributedString(&content);
        }
        self.text.scrollPoint(origin);
        self.minimap.set_rows(outline::rows(&doc));
        self.toc.set_headings(doc.headings);
        // Un document sans titre n'a pas de sommaire.
        self.arrange();

        *self.info.borrow_mut() = Info {
            total_lines: source.lines,
            summary: [
                format!("{} mots", grouped(words)),
                format!("{} min de lecture", words.div_ceil(230).max(1)),
                human_size(now.map_or(0, |(_, size)| size)),
                source.encoding.to_owned(),
                source.line_ending.to_owned(),
                format!("{:.0} %", scale * 100.0),
            ]
            .join("   ·   "),
            lines: doc.lines,
        };
        *self.anchors.borrow_mut() = doc.anchors;
        self.stamp.set(now);
        self.cursor.set(false);
        self.refresh();

        if std::env::var_os("DIESE_TIMING").is_some() {
            eprintln!(
                "{} : {} Ko, analyse {:.1?}, styles {:.1?}, total {:.1?}",
                self.path.display(),
                source.text.len() / 1024,
                parsed,
                styled - parsed,
                started.elapsed()
            );
        }
        Ok(())
    }

    /// Passe du rendu au texte brut (ou l'inverse) en gardant le même passage.
    fn set_raw(&self, raw: bool, scale: f64) -> Result<(), String> {
        self.mode.setSelectedSegment(isize::from(raw));
        if self.raw.get() == raw {
            return Ok(());
        }
        let top = self.visible_chars().location;
        let line = Document::line_at(&self.info.borrow().lines, top);
        self.raw.set(raw);
        self.load(scale)?;
        // En haut du document, y rester ; sinon revenir à la même ligne.
        if top == 0 {
            self.text.scrollPoint(NSPoint::new(0.0, 0.0));
        } else {
            let pos = Document::pos_of_line(&self.info.borrow().lines, line);
            scroll::reveal(&self.text, pos, Place::Top);
        }
        self.refresh();
        Ok(())
    }

    /// Retient la ligne en haut de la fenêtre, pour la prochaine ouverture.
    fn remember(&self) {
        let line = Document::line_at(&self.info.borrow().lines, self.visible_chars().location);
        positions::save(&self.path.to_string_lossy(), line);
    }

    /// Revient à la ligne où la lecture s'était arrêtée.
    fn resume(&self) {
        let Some(line) = positions::saved(&self.path.to_string_lossy()) else { return };
        let pos = Document::pos_of_line(&self.info.borrow().lines, line);
        scroll::reveal(&self.text, pos, Place::Top);
    }

    /// Plage de caractères visible, mesurée aux deux extrémités de la zone affichée.
    fn visible_chars(&self) -> NSRange {
        let rect = self.scroll.documentVisibleRect();
        let side = self.text.textContainerInset().width;
        let top = NSPoint::new(side + 1.0, rect.origin.y + 1.0);
        let bottom = NSPoint::new(rect.size.width - side - 1.0, rect.origin.y + rect.size.height - 1.0);
        let start = self.text.characterIndexForInsertionAtPoint(top);
        let end = self.text.characterIndexForInsertionAtPoint(bottom);
        NSRange::new(start, end.saturating_sub(start))
    }

    /// Met à jour la minimap et la barre d'état.
    fn refresh(&self) {
        let visible = self.visible_chars();
        let end = visible.location + visible.length;
        self.minimap.set_visible(visible.location, end);
        let rect = self.scroll.documentVisibleRect();
        let probe = NSPoint::new(self.text.textContainerInset().width + 1.0, rect.origin.y + 40.0);
        self.toc.follow(self.text.characterIndexForInsertionAtPoint(probe), rect.origin.y);

        let info = self.info.borrow();
        let selection = NSText::selectedRange(&self.text);
        let anchor = if self.cursor.get() { selection.location } else { visible.location };
        let line = Document::line_at(&info.lines, anchor);
        let length = self.text.string().length();
        let percent = if end >= length && visible.location == 0 {
            100
        } else {
            let hidden = length.saturating_sub(visible.length).max(1);
            (visible.location * 100 / hidden).min(100)
        };
        let mut position = format!("Ligne {} sur {}   ·   {percent} %", grouped(line as usize), grouped(info.total_lines));
        if selection.length > 0 && selection.location + selection.length <= length {
            let selected = self.text.string().substringWithRange(selection).to_string().chars().count();
            position += &format!("   ·   {} caractères sélectionnés", grouped(selected));
        }
        self.position.setStringValue(&NSString::from_str(&position));
        self.details.setStringValue(&NSString::from_str(&info.summary));
    }

    /// Place le texte, la minimap et la barre d'état selon les réglages.
    fn arrange(&self) {
        let Some(content) = self.window.contentView() else { return };
        let size = content.bounds().size;
        let (no_map, no_status) = (hidden(MINIMAP_KEY), hidden(STATUS_KEY));
        let bottom = if no_status { 0.0 } else { STATUS_HEIGHT };
        let right = if no_map { 0.0 } else { minimap::WIDTH };
        self.status.setHidden(no_status);
        self.minimap.setHidden(no_map);
        let height = size.height - bottom;
        let no_toc = hidden(OUTLINE_KEY) || self.toc.is_empty();
        let left = if no_toc { 0.0 } else { toc::WIDTH + 1.0 };
        self.toc.view().setHidden(no_toc);
        self.separator.setHidden(no_toc);
        self.toc.view().setFrame(NSRect::new(NSPoint::new(0.0, bottom), NSSize::new(toc::WIDTH, height)));
        self.separator.setFrame(NSRect::new(NSPoint::new(toc::WIDTH, bottom), NSSize::new(1.0, height)));
        self.scroll.setFrame(NSRect::new(
            NSPoint::new(left, bottom),
            NSSize::new(size.width - left - right, height),
        ));
        self.minimap.setFrame(NSRect::new(
            NSPoint::new(size.width - minimap::WIDTH, bottom),
            NSSize::new(minimap::WIDTH, height),
        ));
    }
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

        // Quitter ne ferme pas les fenêtres une à une.
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            for doc in self.ivars().docs.borrow().clone() {
                doc.remember();
            }
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restore(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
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
            }
            self.ivars().docs.borrow_mut().retain(|d| !is_closed(d));
        }
    }

    unsafe impl NSTextDelegate for Delegate {}

    unsafe impl NSTextViewDelegate for Delegate {
        #[unsafe(method(textViewDidChangeSelection:))]
        fn selection_changed(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            self.refresh_where(true, |d| {
                let v: &AnyObject = &d.text;
                std::ptr::eq(v, &*object)
            });
        }

        #[unsafe(method(textView:clickedOnLink:atIndex:))]
        fn clicked_link(&self, view: &NSTextView, link: &AnyObject, _index: usize) -> bool {
            if let Some(s) = link.downcast_ref::<NSString>() {
                self.follow(view, &s.to_string());
            }
            // Toujours traité ici : AppKit n'ouvre jamais un lien de lui-même.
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
        #[unsafe(method(openDocument:))]
        fn open_document(&self, _s: Option<&AnyObject>) {
            self.choose_file();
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

        /// Défilement ou redimensionnement d'une vue.
        #[unsafe(method(viewMoved:))]
        fn view_moved(&self, n: &NSNotification) {
            let Some(object) = n.object() else { return };
            self.refresh_where(false, |d| {
                let v: &AnyObject = &d.scroll.contentView();
                std::ptr::eq(v, &*object)
            });
        }

        #[unsafe(method(toggleRaw:))]
        fn toggle_raw(&self, _s: Option<&AnyObject>) {
            let app = NSApplication::sharedApplication(self.mtm());
            let window = app.keyWindow().or_else(|| app.mainWindow());
            let doc = self.ivars().docs.borrow().iter().find(|d| Some(&d.window) == window.as_ref()).cloned();
            if let Some(doc) = doc {
                self.show_raw(&doc, !doc.raw.get());
            }
        }

        /// Sélecteur « Rendu / Brut » de la barre de titre.
        #[unsafe(method(modeChanged:))]
        fn mode_changed(&self, sender: &NSSegmentedControl) {
            let doc = self.ivars().docs.borrow().iter().find(|d| *d.mode == *sender).cloned();
            if let Some(doc) = doc {
                self.show_raw(&doc, sender.selectedSegment() == 1);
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
            let key = NSApplication::sharedApplication(self.mtm()).keyWindow();
            let docs = self.ivars().docs.borrow().clone();
            for doc in docs.iter().filter(|d| Some(&d.window) == key.as_ref()) {
                if let Err(e) = doc.load(self.ivars().scale.get()) {
                    self.alert(&doc.path, &e);
                }
            }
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

        /// Recharge les fichiers modifiés sur le disque.
        #[unsafe(method(poll:))]
        fn poll(&self, _t: &NSTimer) {
            let docs = self.ivars().docs.borrow().clone();
            for doc in docs {
                // Un fichier momentanément absent (sauvegarde atomique) est ignoré.
                let now = stamp(&doc.path);
                if now.is_some() && now != doc.stamp.get() {
                    // En cas d'erreur, l'ancien contenu reste affiché.
                    if doc.load(self.ivars().scale.get()).is_err() {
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

    fn refresh_where(&self, cursor: bool, matches: impl Fn(&Doc) -> bool) {
        // `try_borrow` : AppKit peut notifier pendant la fermeture d'une fenêtre.
        let Ok(docs) = self.ivars().docs.try_borrow() else { return };
        let doc = docs.iter().find(|d| matches(d)).cloned();
        drop(docs);
        if let Some(doc) = doc {
            doc.cursor.set(cursor);
            doc.refresh();
        }
    }

    fn show_raw(&self, doc: &Doc, raw: bool) {
        if let Err(e) = doc.set_raw(raw, self.ivars().scale.get()) {
            self.alert(&doc.path, &e);
        }
    }

    /// Ajoute le sélecteur de mode à droite de la barre de titre.
    fn mode_control(&self, window: &NSWindow) -> Retained<NSSegmentedControl> {
        let mtm = self.mtm();
        let labels = NSArray::from_retained_slice(&[NSString::from_str("Rendu"), NSString::from_str("Brut")]);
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
        let docs = self.ivars().docs.borrow().clone();
        for doc in docs {
            // Le texte se replie autrement : garder le même passage en haut.
            let top = doc.visible_chars().location;
            doc.arrange();
            if top > 0 {
                scroll::reveal(&doc.text, top, Place::Top);
            }
            doc.refresh();
        }
    }

    fn alert(&self, path: &Path, message: &str) {
        let alert = NSAlert::new(self.mtm());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        alert.setMessageText(&NSString::from_str(&format!("Impossible d'ouvrir « {name} »")));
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
        let existing = self.ivars().docs.borrow().iter().find(|d| d.path == path).cloned();
        if let Some(doc) = existing {
            doc.window.makeKeyAndOrderFront(None);
            return;
        }
        let doc = self.make_window(path);
        if let Err(e) = doc.load(self.ivars().scale.get()) {
            doc.window.close();
            self.alert(&doc.path, &e);
            return;
        }
        self.ivars().docs.borrow_mut().push(doc.clone());
        doc.window.makeKeyAndOrderFront(None);
        doc.window.makeFirstResponder(Some(&doc.text));
        doc.resume();
        doc.refresh();
        if let Some(p) = doc.path.to_str() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(p));
            NSDocumentController::sharedDocumentController(self.mtm()).noteNewRecentDocumentURL(&url);
        }
    }

    fn make_window(&self, path: PathBuf) -> Rc<Doc> {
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
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        window.setTitle(&NSString::from_str(&name));
        window.setRepresentedFilename(&NSString::from_str(&path.to_string_lossy()));
        window.setTabbingIdentifier(ns_string!("diese"));
        window.setMinSize(NSSize::new(360.0, 240.0));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.center();
        if let Some(last) = self.ivars().docs.borrow().last() {
            let o = last.window.frame().origin;
            window.setFrameOrigin(NSPoint::new(o.x + 24.0, o.y - 24.0));
        }

        // TextKit 1 : nécessaire pour les tableaux (`NSTextTable`).
        let text: Retained<TextView> = unsafe {
            msg_send![TextView::alloc(mtm), initUsingTextLayoutManager: false]
        };
        let text: Retained<NSTextView> = Retained::into_super(text);
        text.setFrame(frame);
        text.setEditable(false);
        text.setSelectable(true);
        text.setRichText(true);
        text.setImportsGraphics(false);
        text.setUsesFindBar(true);
        text.setIncrementalSearchingEnabled(true);
        text.setDrawsBackground(true);
        text.setBackgroundColor(&NSColor::textBackgroundColor());
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setMinSize(NSSize::new(0.0, 0.0));
        text.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        if let Some(container) = unsafe { text.textContainer() } {
            container.setWidthTracksTextView(true);
        }
        text.setDelegate(Some(ProtocolObject::from_ref(self)));

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setDocumentView(Some(&text));
        scroll.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let minimap = Minimap::new(mtm, frame, text.clone());
        minimap.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let (status, position, details) = self.status_bar(frame.size.width);
        let toc = Toc::new(mtm, frame, text.clone());
        toc.view().setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        let separator = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, frame.size.height)),
        );
        separator.setBoxType(NSBoxType::Separator);
        separator.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);

        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        content.addSubview(toc.view());
        content.addSubview(&separator);
        content.addSubview(&scroll);
        content.addSubview(&minimap);
        content.addSubview(&status);
        window.setContentView(Some(&content));

        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        clip.setPostsFrameChangedNotifications(true);
        let center = NSNotificationCenter::defaultCenter();
        let observer: &AnyObject = self;
        for name in unsafe { [NSViewBoundsDidChangeNotification, NSViewFrameDidChangeNotification] } {
            unsafe { center.addObserver_selector_name_object(observer, sel!(viewMoved:), Some(name), Some(&clip)) };
        }

        let mode = self.mode_control(&window);
        let doc = Rc::new(Doc {
            path,
            window,
            text,
            scroll,
            minimap,
            toc,
            separator,
            status,
            position,
            details,
            anchors: RefCell::default(),
            info: RefCell::default(),
            cursor: Cell::new(false),
            raw: Cell::new(false),
            mode,
            stamp: Cell::new(None),
        });
        doc.arrange();
        doc.text.setFrameSize(doc.scroll.contentSize());
        doc.text.updateDragTypeRegistration();
        doc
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
            field.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe {
                NSFontWeightRegular
            })));
            field.setTextColor(Some(&NSColor::secondaryLabelColor()));
            field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            bar.addSubview(&field);
            field
        };
        let split = (width * 0.4).floor();
        let position = label(10.0, split - 10.0);
        position.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMaxXMargin,
        );
        let details = label(split, width - split - 10.0);
        details.setAlignment(NSTextAlignment::Right);
        details.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinXMargin,
        );
        (bar, position, details)
    }

    /// Liens : web et courriel vers le système, Markdown local dans l'appli,
    /// tout autre fichier est seulement montré dans le Finder.
    fn follow(&self, view: &NSTextView, link: &str) {
        let doc = self.ivars().docs.borrow().iter().find(|d| *d.text == *view).cloned();
        let Some(doc) = doc else { return };

        if let Some(anchor) = link.strip_prefix('#') {
            let anchor = percent_decode(anchor).to_lowercase();
            let target = doc.anchors.borrow().get(&anchor).copied();
            if let Some(pos) = target {
                scroll::reveal(view, pos, Place::Top);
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
        // Un autre schéma (`x-app:`) n'est pas suivi.
        let local = link.strip_prefix("file://").unwrap_or(link);
        let local = local.split(['#', '?']).next().unwrap_or("");
        if local.split('/').next().is_some_and(|s| s.contains(':')) {
            return;
        }
        let base = doc.path.parent().unwrap_or(Path::new("/"));
        let target = base.join(percent_decode(local));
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
            let _ = doc.load(scale);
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
        // la chaîne des répondeurs.
        let own = [
            sel!(openDocument:),
            sel!(openRecent:),
            sel!(clearRecent:),
            sel!(reload:),
            sel!(zoomIn:),
            sel!(zoomOut:),
            sel!(zoomReset:),
            sel!(toggleRaw:),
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
        // Recherche : le numéro d'action est porté par le `tag`.
        let find = |m: &NSMenu, title: &str, key: &str, action: NSTextFinderAction| {
            add(m, title, sel!(performTextFinderAction:), key).setTag(action.0);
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
        add(&m, "Ouvrir…", sel!(openDocument:), "o");
        let holder = NSMenuItem::new(mtm);
        holder.setTitle(ns_string!("Ouvrir l'élément récent"));
        let recent = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Récents"));
        recent.setDelegate(Some(ProtocolObject::from_ref(self)));
        holder.setSubmenu(Some(&recent));
        m.addItem(&holder);
        *self.ivars().recent.borrow_mut() = Some(recent);
        add(&m, "Recharger", sel!(reload:), "r");
        separator(&m);
        add(&m, "Imprimer…", sel!(printView:), "p");
        add(&m, "Fermer", sel!(performClose:), "w");

        let m = menu("Édition");
        add(&m, "Copier", sel!(copy:), "c");
        add(&m, "Tout sélectionner", sel!(selectAll:), "a");
        separator(&m);
        find(&m, "Rechercher…", "f", NSTextFinderAction::ShowFindInterface);
        find(&m, "Rechercher le suivant", "g", NSTextFinderAction::NextMatch);
        find(&m, "Rechercher le précédent", "G", NSTextFinderAction::PreviousMatch);
        find(&m, "Rechercher la sélection", "e", NSTextFinderAction::SetSearchString);

        let m = menu("Présentation");
        add(&m, "Agrandir le texte", sel!(zoomIn:), "+");
        add(&m, "Réduire le texte", sel!(zoomOut:), "-");
        add(&m, "Taille réelle", sel!(zoomReset:), "0");
        separator(&m);
        add(&m, "Basculer texte brut / rendu", sel!(toggleRaw:), "u")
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
