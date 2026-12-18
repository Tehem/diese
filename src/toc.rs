//! Sommaire à gauche de la fenêtre : l'arborescence des titres.

use diese::render::Heading;
use crate::scroll::{self, Place};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};

pub const WIDTH: f64 = 220.0;
const INDENT: f64 = 12.0;

pub struct Ivars {
    text: RefCell<Retained<NSTextView>>,
    view: Retained<NSScrollView>,
    table: Retained<NSTableView>,
    headings: RefCell<Vec<Heading>>,
    /// Ligne cliquée et position de défilement obtenue : en fin de document,
    /// le titre visé ne peut pas atteindre le haut mais reste surligné.
    pinned: Cell<Option<(usize, f64)>>,
    /// Sélection en cours de mise à jour par le défilement (et non par l'utilisateur).
    syncing: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DieseOutline"]
    #[ivars = Ivars]
    pub struct Toc;

    unsafe impl NSObjectProtocol for Toc {}

    unsafe impl NSTableViewDataSource for Toc {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self, _table: &NSTableView) -> isize {
            self.ivars().headings.borrow().len() as isize
        }
    }

    unsafe impl NSControlTextEditingDelegate for Toc {}

    unsafe impl NSTableViewDelegate for Toc {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self,
            _table: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: isize,
        ) -> Option<Retained<NSView>> {
            self.cell(row)
        }

        // Couvre aussi VoiceOver, qui sélectionne sans cliquer.
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _n: &NSNotification) {
            if !self.ivars().syncing.get() {
                self.go(self.ivars().table.selectedRow());
            }
        }
    }

    impl Toc {
        /// Clic sur la ligne déjà sélectionnée : revenir à son titre.
        #[unsafe(method(headingClicked:))]
        fn clicked(&self, _sender: Option<&AnyObject>) {
            self.go(self.ivars().table.clickedRow());
        }
    }
);

impl Toc {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, text: Retained<NSTextView>) -> Retained<Self> {
        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), frame);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("titre"));
        column.setWidth(WIDTH - 24.0);
        table.addTableColumn(&column);
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::SourceList);
        table.setRowHeight(22.0);
        // Le clavier reste au texte (⌘C, ⌘F, défilement).
        table.setRefusesFirstResponder(true);

        let view = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        view.setHasVerticalScroller(true);
        view.setAutohidesScrollers(true);
        view.setDocumentView(Some(&table));

        let this = Self::alloc(mtm).set_ivars(Ivars {
            text: RefCell::new(text),
            view,
            table,
            headings: RefCell::default(),
            pinned: Cell::new(None),
            syncing: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let table = &this.ivars().table;
        // Ces références sont faibles : `Doc` garde le sommaire en vie.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*this)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*this)));
            table.setTarget(Some(&this));
            table.setAction(Some(sel!(headingClicked:)));
        }
        this
    }

    /// Vue d'une ligne : le titre, indenté selon son niveau.
    fn cell(&self, row: isize) -> Option<Retained<NSView>> {
        let headings = self.ivars().headings.borrow();
        let heading = headings.get(usize::try_from(row).ok()?)?;
        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
        let mtm = self.mtm();

        let title = NSString::from_str(&heading.title);
        let label = NSTextField::labelWithString(&title, mtm);
        let weight = unsafe {
            if heading.level == top {
                NSFontWeightSemibold
            } else {
                NSFontWeightRegular
            }
        };
        label.setFont(Some(&NSFont::systemFontOfSize_weight(12.0, weight)));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label.setToolTip(Some(&title));
        let indent = f64::from(heading.level - top) * INDENT;
        label.setFrame(NSRect::new(
            NSPoint::new(indent, 3.0),
            NSSize::new((WIDTH - 36.0 - indent).max(20.0), 16.0),
        ));

        let cell = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, 22.0)),
        );
        cell.addSubview(&label);
        Some(cell)
    }

    fn go(&self, row: isize) {
        let Ok(row) = usize::try_from(row) else { return };
        let Some(pos) = self.ivars().headings.borrow().get(row).map(|h| h.pos) else { return };
        // Épinglé avant de défiler : le défilement ne doit pas changer la ligne.
        self.ivars().syncing.set(true);
        let text = self.ivars().text.borrow().clone();
        let y = scroll::reveal(&text, pos, Place::Top);
        self.ivars().syncing.set(false);
        self.ivars().pinned.set(Some((row, y)));
        self.select(Some(row));
    }

    pub fn view(&self) -> &NSScrollView {
        &self.ivars().view
    }

    /// Le sommaire suit le rendu, ou la source en mode brut.
    pub fn set_text(&self, text: Retained<NSTextView>) {
        *self.ivars().text.borrow_mut() = text;
    }

    pub fn is_empty(&self) -> bool {
        self.ivars().headings.borrow().is_empty()
    }

    pub fn set_headings(&self, headings: Vec<Heading>) {
        *self.ivars().headings.borrow_mut() = headings;
        self.ivars().pinned.set(None);
        self.ivars().syncing.set(true);
        self.ivars().table.reloadData();
        self.ivars().syncing.set(false);
    }

    /// Surligne la section en cours. `probe` est la position du texte située
    /// juste sous le haut de la zone visible, `y` le défilement.
    pub fn follow(&self, probe: usize, y: f64) {
        if self.ivars().syncing.get() {
            return;
        }
        let row = match self.ivars().pinned.get() {
            Some((row, at)) if (at - y).abs() < 1.0 => Some(row),
            _ => {
                self.ivars().pinned.set(None);
                let headings = self.ivars().headings.borrow();
                headings.partition_point(|h| h.pos <= probe).checked_sub(1)
            }
        };
        self.select(row);
    }

    fn select(&self, row: Option<usize>) {
        let table = &self.ivars().table;
        let current = usize::try_from(table.selectedRow()).ok();
        if current == row {
            return;
        }
        let was = self.ivars().syncing.replace(true);
        match row {
            Some(row) => {
                let set = NSIndexSet::indexSetWithIndex(row);
                table.selectRowIndexes_byExtendingSelection(&set, false);
                table.scrollRowToVisible(row as isize);
            }
            None => unsafe { table.deselectAll(None) },
        }
        self.ivars().syncing.set(was);
    }
}
