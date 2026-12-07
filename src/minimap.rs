//! Aperçu du document à droite de la fenêtre : clic ou glissement pour naviguer.

use crate::outline::{self, Kind, Row};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};

pub const WIDTH: f64 = 100.0;
const PITCH: f64 = 3.0;
const MARGIN: f64 = 5.0;

pub struct Ivars {
    text: Retained<NSTextView>,
    rows: RefCell<Vec<Row>>,
    /// Plage de caractères visible dans le document.
    visible: Cell<(usize, usize)>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DieseMinimap"]
    #[ivars = Ivars]
    pub struct Minimap;

    impl Minimap {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            NSColor::textBackgroundColor().setFill();
            NSRectFill(bounds);
            NSColor::separatorColor().setFill();
            NSRectFill(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, bounds.size.height)));

            let rows = self.ivars().rows.borrow();
            let offset = self.offset(&rows);
            let (first, last) = self.visible_rows(&rows);

            // Zone actuellement affichée.
            NSColor::quaternaryLabelColor().setFill();
            NSRectFillUsingOperation(
                NSRect::new(
                    NSPoint::new(1.0, first as f64 * PITCH - offset),
                    NSSize::new(bounds.size.width - 1.0, (last - first + 1) as f64 * PITCH),
                ),
                NSCompositingOperation::SourceOver,
            );

            let colors = [
                NSColor::tertiaryLabelColor(),
                NSColor::labelColor(),
                NSColor::systemPurpleColor(),
                NSColor::linkColor(),
                NSColor::quaternaryLabelColor(),
            ];
            let unit = (bounds.size.width - 2.0 * MARGIN) / outline::COLUMNS as f64;
            let from = (offset / PITCH) as usize;
            let count = (bounds.size.height / PITCH) as usize + 2;
            for (i, row) in rows.iter().enumerate().skip(from).take(count) {
                let y = i as f64 * PITCH - offset;
                for &(col, len, kind) in &row.words {
                    let color = match kind {
                        Kind::Text => 0,
                        Kind::Heading => 1,
                        Kind::Code => 2,
                        Kind::Link => 3,
                        Kind::Dim => 4,
                    };
                    colors[color].setFill();
                    let x = MARGIN + f64::from(col) * unit;
                    let width = (f64::from(len) * unit).min(bounds.size.width - x);
                    let height = if kind == Kind::Heading { 2.5 } else { 2.0 };
                    NSRectFillUsingOperation(
                        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)),
                        NSCompositingOperation::SourceOver,
                    );
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.jump(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.jump(event);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.ivars().text.scrollWheel(event);
        }
    }
);

impl Minimap {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, text: Retained<NSTextView>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            text,
            rows: RefCell::default(),
            visible: Cell::new((0, 0)),
        });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // Sans cela, depuis macOS 14, le dessin peut déborder sur le texte.
        view.setClipsToBounds(true);
        view
    }

    pub fn set_rows(&self, rows: Vec<Row>) {
        *self.ivars().rows.borrow_mut() = rows;
        self.setNeedsDisplay(true);
    }

    pub fn set_visible(&self, start: usize, end: usize) {
        if self.ivars().visible.replace((start, end)) != (start, end) {
            self.setNeedsDisplay(true);
        }
    }

    fn visible_rows(&self, rows: &[Row]) -> (usize, usize) {
        let (start, end) = self.ivars().visible.get();
        let first = outline::row_at(rows, start);
        (first, outline::row_at(rows, end.saturating_sub(1)).max(first))
    }

    /// Comme dans Sublime Text : un long document fait défiler la minimap
    /// proportionnellement à la position de lecture.
    fn offset(&self, rows: &[Row]) -> f64 {
        let height = self.bounds().size.height;
        let total = rows.len() as f64 * PITCH;
        if total <= height {
            return 0.0;
        }
        let (first, last) = self.visible_rows(rows);
        let hidden = rows.len().saturating_sub(last - first + 1).max(1);
        (total - height) * (first as f64 / hidden as f64).min(1.0)
    }

    /// Amène la rangée cliquée au milieu du document.
    fn jump(&self, event: &NSEvent) {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let target = {
            let rows = self.ivars().rows.borrow();
            let row = ((point.y + self.offset(&rows)) / PITCH).max(0.0) as usize;
            rows.get(row.min(rows.len().saturating_sub(1))).map(|r| r.start)
        };
        let Some(pos) = target else { return };
        let text = &self.ivars().text;
        let length = text.string().length();
        let range = NSRange::new(pos.min(length), usize::from(pos < length));
        // Forcer la mise en page autour de la cible avant de mesurer.
        text.scrollRangeToVisible(range);
        let (Some(layout), Some(container)) =
            (unsafe { text.layoutManager() }, unsafe { text.textContainer() })
        else {
            return;
        };
        let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut()) };
        let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
        let y = rect.origin.y + text.textContainerOrigin().y;
        let half = text.enclosingScrollView().map_or(0.0, |s| s.documentVisibleRect().size.height / 2.0);
        let bottom = (text.frame().size.height - 2.0 * half).max(0.0);
        text.scrollPoint(NSPoint::new(0.0, (y - half).clamp(0.0, bottom)));
    }
}
