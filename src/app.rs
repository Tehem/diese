//! Fenêtres, menus, ouverture de fichiers et rechargement automatique.

use crate::{percent_decode, render, style};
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

struct Doc {
    path: PathBuf,
    window: Retained<NSWindow>,
    text: Retained<NSTextView>,
    anchors: RefCell<HashMap<String, usize>>,
    stamp: Cell<Option<(SystemTime, u64)>>,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn read(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Ce n'est pas un fichier.".into());
    }
    if meta.len() > MAX_BYTES {
        return Err("Fichier trop volumineux (plus de 32 Mo).".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    if s.starts_with('\u{feff}') {
        s.remove(0);
    }
    Ok(s)
}

impl Doc {
    /// (Re)charge le fichier en conservant la position de lecture.
    fn load(&self, scale: f64) -> Result<(), String> {
        let started = Instant::now();
        let now = stamp(&self.path);
        let source = read(&self.path)?;
        let doc = render::render(&source);
        let parsed = started.elapsed();
        let base = self.path.parent().unwrap_or(Path::new("/"));
        let content = style::attributed(&doc, base, scale);
        let styled = started.elapsed();

        let origin = self.text.visibleRect().origin;
        if let Some(storage) = unsafe { self.text.textStorage() } {
            storage.setAttributedString(&content);
        }
        self.text.scrollPoint(origin);
        *self.anchors.borrow_mut() = doc.anchors;
        self.stamp.set(now);

        if std::env::var_os("DIESE_TIMING").is_some() {
            eprintln!(
                "{} : {} Ko, analyse {:.1?}, styles {:.1?}, total {:.1?}",
                self.path.display(),
                source.len() / 1024,
                parsed,
                styled - parsed,
                started.elapsed()
            );
        }
        Ok(())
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

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restore(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, n: &NSNotification) {
            let Some(closed) = n.object() else { return };
            self.ivars().docs.borrow_mut().retain(|d| {
                let w: &AnyObject = &d.window;
                !std::ptr::eq(w, &*closed)
            });
        }
    }

    unsafe impl NSTextDelegate for Delegate {}

    unsafe impl NSTextViewDelegate for Delegate {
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
            unsafe {
                NSDocumentController::sharedDocumentController(self.mtm()).clearRecentDocuments(None)
            };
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
        if let Some(p) = doc.path.to_str() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(p));
            NSDocumentController::sharedDocumentController(self.mtm()).noteNewRecentDocumentURL(&url);
        }
    }

    fn make_window(&self, path: PathBuf) -> Rc<Doc> {
        let mtm = self.mtm();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(900.0, 780.0));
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
        // Mise en page paresseuse : seul le texte visible est calculé.
        if let Some(layout) = unsafe { text.layoutManager() } {
            layout.setAllowsNonContiguousLayout(true);
        }
        text.setDelegate(Some(ProtocolObject::from_ref(self)));

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setDocumentView(Some(&text));
        window.setContentView(Some(&scroll));
        text.setFrameSize(scroll.contentSize());
        text.updateDragTypeRegistration();

        Rc::new(Doc {
            path,
            window,
            text,
            anchors: RefCell::default(),
            stamp: Cell::new(None),
        })
    }

    /// Liens : web et courriel vers le système, Markdown local dans l'appli,
    /// tout autre fichier est seulement montré dans le Finder.
    fn follow(&self, view: &NSTextView, link: &str) {
        let doc = self.ivars().docs.borrow().iter().find(|d| *d.text == *view).cloned();
        let Some(doc) = doc else { return };

        if let Some(anchor) = link.strip_prefix('#') {
            let anchor = percent_decode(anchor).to_lowercase();
            if let Some(&pos) = doc.anchors.borrow().get(&anchor) {
                view.scrollRangeToVisible(NSRange::new(view.string().length().saturating_sub(1), 0));
                view.scrollRangeToVisible(NSRange::new(pos, 0));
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
