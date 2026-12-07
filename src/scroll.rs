//! Défilement jusqu'à une position du texte.

use objc2_app_kit::NSTextView;
use objc2_foundation::{NSPoint, NSRange};

pub enum Place {
    Top,
    Middle,
}

/// Amène le caractère `pos` en haut ou au milieu de la vue ; rend la position
/// de défilement obtenue.
pub fn reveal(text: &NSTextView, pos: usize, place: Place) -> f64 {
    let length = text.string().length();
    let range = NSRange::new(pos.min(length), usize::from(pos < length));
    // Juste après un chargement, la hauteur de la vue n'est pas encore connue :
    // mettre en page jusqu'à un écran au-delà de la cible avant de mesurer.
    if let Some(layout) = unsafe { text.layoutManager() } {
        layout.ensureLayoutForCharacterRange(NSRange::new(0, pos.saturating_add(5_000).min(length)));
        text.sizeToFit();
    }
    text.scrollRangeToVisible(range);
    let Some(view) = text.enclosingScrollView() else { return 0.0 };
    let (Some(layout), Some(container)) =
        (unsafe { text.layoutManager() }, unsafe { text.textContainer() })
    else {
        return 0.0;
    };
    let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut()) };
    let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
    let y = rect.origin.y + text.textContainerOrigin().y;
    let height = view.documentVisibleRect().size.height;
    let above = match place {
        Place::Top => 12.0,
        Place::Middle => height / 2.0,
    };
    let bottom = (text.frame().size.height - height).max(0.0);
    text.scrollPoint(NSPoint::new(0.0, (y - above).clamp(0.0, bottom)));
    view.documentVisibleRect().origin.y
}
