//! Extension Coup d'œil : l'aperçu d'un `.md` dans le Finder (barre d'espace),
//! avec le même moteur de rendu que l'application.

use block2::DynBlock;
use diese::{render, source, style};
use objc2::rc::Retained;
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quick_look_ui::QLPreviewingController;
use std::cell::OnceCell;
use std::ffi::{c_char, c_int};
use std::io::Read;
use std::path::Path;

/// Un aperçu doit rester instantané : au-delà, le document est coupé.
const MAX_BYTES: u64 = 400 * 1024;
const COLUMN: f64 = 780.0;

#[derive(Default)]
struct Ivars {
    text: OnceCell<Retained<NSTextView>>,
}

define_class!(
    #[unsafe(super(NSViewController, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DieseQuickLook"]
    #[ivars = Ivars]
    struct Preview;

    unsafe impl NSObjectProtocol for Preview {}

    impl Preview {
        #[unsafe(method_id(initWithNibName:bundle:))]
        fn init(this: objc2::rc::Allocated<Self>, nib: Option<&NSString>, bundle: Option<&NSBundle>) -> Retained<Self> {
            let this = this.set_ivars(Ivars::default());
            unsafe { msg_send![super(this), initWithNibName: nib, bundle: bundle] }
        }

        #[unsafe(method(loadView))]
        fn load_view(&self) {
            let mtm = self.mtm();
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(820.0, 900.0));
            let scroll = NSTextView::scrollableTextView(mtm);
            scroll.setFrame(frame);
            let Some(text) = scroll.documentView().and_then(|v| v.downcast::<NSTextView>().ok()) else { return };
            // Accéder à `layoutManager` fait passer la vue en TextKit 1 (tableaux).
            let _ = unsafe { text.layoutManager() };
            text.setEditable(false);
            text.setBackgroundColor(&NSColor::textBackgroundColor());
            text.setTextContainerInset(NSSize::new(28.0, 24.0));
            self.setView(&scroll);
            let _ = self.ivars().text.set(text);
        }

        #[unsafe(method(viewDidLayout))]
        fn did_layout(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayout] };
            // Colonne de lecture centrée, comme dans l'application.
            if let Some(text) = self.ivars().text.get() {
                let side = ((self.view().bounds().size.width - COLUMN) / 2.0).max(28.0).floor();
                text.setTextContainerInset(NSSize::new(side, 24.0));
            }
        }
    }

    unsafe impl QLPreviewingController for Preview {
        #[unsafe(method(preparePreviewOfFileAtURL:completionHandler:))]
        fn prepare(&self, url: &NSURL, handler: &DynBlock<dyn Fn(*mut NSError)>) {
            let _ = self.view();
            let shown = url.path().is_some_and(|p| self.show(Path::new(&p.to_string())));
            let error = (!shown).then(|| unsafe {
                NSError::errorWithDomain_code_userInfo(ns_string!("net.tehem.diese.quicklook"), 1, None)
            });
            handler.call((error.as_ref().map_or(std::ptr::null_mut(), |e| Retained::as_ptr(e).cast_mut()),));
        }
    }
);

/// Lit le début du fichier, coupé à la dernière fin de ligne.
fn read(path: &Path) -> Option<String> {
    // `is_file` écarte les tubes et périphériques, qui bloqueraient la lecture.
    if !path.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let cut = bytes.len() as u64 > MAX_BYTES;
    if cut {
        let end = bytes.iter().rposition(|&b| b == b'\n').unwrap_or(0);
        bytes.truncate(end);
    }
    let mut text = source::decode(bytes).text;
    if cut {
        text.push_str("\n\n---\n\n*Aperçu tronqué : ouvrez le fichier dans Dièse pour tout lire.*\n");
    }
    Some(text)
}

impl Preview {
    fn show(&self, path: &Path) -> bool {
        let (Some(text), Some(source)) = (self.ivars().text.get(), read(path)) else { return false };
        let base = path.parent().unwrap_or(Path::new("/"));
        let content = style::attributed(&render::render(&source), base, 1.0);
        let Some(storage) = (unsafe { text.textStorage() }) else { return false };
        storage.setAttributedString(&content);
        true
    }
}

unsafe extern "C" {
    /// Point d'entrée des extensions macOS (Foundation) ; ne revient pas.
    fn NSExtensionMain(argc: c_int, argv: *const *const c_char) -> c_int;
}

fn main() {
    // La classe doit être enregistrée avant que le système la cherche par son nom.
    let _ = Preview::class();
    let args: Vec<std::ffi::CString> =
        std::env::args().filter_map(|a| std::ffi::CString::new(a).ok()).collect();
    let mut argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    unsafe { NSExtensionMain(args.len() as c_int, argv.as_ptr()) };
}
