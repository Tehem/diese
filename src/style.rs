//! Document -> `NSAttributedString`. Les attributs sont mis en cache par style,
//! et toutes les couleurs sont sémantiques (mode clair / sombre automatique).

use crate::highlight::Token;
use crate::render::{self, Align, Block, Document, Para};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::*;
use objc2_foundation::*;
use std::collections::HashMap;
use std::path::Path;

const BODY: f64 = 15.0;
const INDENT: f64 = 26.0;
const MAX_IMAGE: f64 = 760.0;

type Attrs = Retained<NSMutableDictionary<NSString, AnyObject>>;

struct Styler {
    scale: f64,
    blocks: HashMap<Block, Retained<NSTextBlock>>,
    tables: HashMap<u32, Retained<NSTextTable>>,
    paras: HashMap<u32, Retained<NSMutableParagraphStyle>>,
    fonts: HashMap<(u8, bool, u8), Retained<NSFont>>,
    attrs: HashMap<(u32, u8, Token), Attrs>,
}

fn set(attrs: &Attrs, key: &'static NSAttributedStringKey, value: &AnyObject) {
    unsafe { attrs.setObject_forKey(value, objc2::runtime::ProtocolObject::from_ref(key)) };
}

fn pct(block: &NSTextBlock, value: f64, layer: NSTextBlockLayer, edge: Option<NSRectEdge>) {
    let t = NSTextBlockValueType::AbsoluteValueType;
    match edge {
        Some(e) => block.setWidth_type_forLayer_edge(value, t, layer, e),
        None => block.setWidth_type_forLayer(value, t, layer),
    }
}

impl Styler {
    fn block(&mut self, key: Block) -> Retained<NSTextBlock> {
        if let Some(b) = self.blocks.get(&key) {
            return b.clone();
        }
        let full = |b: &NSTextBlock| {
            b.setContentWidth_type(100.0, NSTextBlockValueType::PercentageValueType)
        };
        let block: Retained<NSTextBlock> = match key {
            Block::Code(_) => {
                let b = NSTextBlock::new();
                full(&b);
                b.setBackgroundColor(Some(&NSColor::quaternarySystemFillColor()));
                pct(&b, 12.0, NSTextBlockLayer::Padding, None);
                pct(&b, 6.0, NSTextBlockLayer::Margin, Some(NSRectEdge::MinY));
                pct(&b, 12.0, NSTextBlockLayer::Margin, Some(NSRectEdge::MaxY));
                b
            }
            Block::Quote(_) => {
                let b = NSTextBlock::new();
                full(&b);
                pct(&b, 3.0, NSTextBlockLayer::Border, Some(NSRectEdge::MinX));
                pct(&b, 14.0, NSTextBlockLayer::Padding, Some(NSRectEdge::MinX));
                pct(&b, 6.0, NSTextBlockLayer::Margin, Some(NSRectEdge::MinY));
                pct(&b, 12.0, NSTextBlockLayer::Margin, Some(NSRectEdge::MaxY));
                b.setBorderColor(Some(&NSColor::tertiaryLabelColor()));
                b
            }
            Block::Rule(_) => {
                let b = NSTextBlock::new();
                full(&b);
                pct(&b, 1.0, NSTextBlockLayer::Border, Some(NSRectEdge::MinY));
                pct(&b, 8.0, NSTextBlockLayer::Margin, Some(NSRectEdge::MinY));
                b.setBorderColor(Some(&NSColor::separatorColor()));
                b
            }
            Block::Cell { table, row, col, cols, header } => {
                let t = self
                    .tables
                    .entry(table)
                    .or_insert_with(|| {
                        let t = NSTextTable::new();
                        t.setNumberOfColumns(cols as usize);
                        t.setCollapsesBorders(true);
                        t.setHidesEmptyCells(false);
                        t
                    })
                    .clone();
                let b = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(
                    NSTextTableBlock::alloc(),
                    &t,
                    row as isize,
                    1,
                    col as isize,
                    1,
                );
                pct(&b, 1.0, NSTextBlockLayer::Border, None);
                pct(&b, 6.0, NSTextBlockLayer::Padding, None);
                b.setBorderColor(Some(&NSColor::separatorColor()));
                if header {
                    b.setBackgroundColor(Some(&NSColor::quaternarySystemFillColor()));
                }
                Retained::into_super(b)
            }
        };
        self.blocks.insert(key, block.clone());
        block
    }

    fn paragraph(&mut self, id: u32, para: &Para) -> Retained<NSMutableParagraphStyle> {
        if let Some(p) = self.paras.get(&id) {
            return p.clone();
        }
        let s = self.scale;
        let p = NSMutableParagraphStyle::new();
        p.setLineHeightMultiple(if para.code { 1.1 } else { 1.18 });
        let in_cell = matches!(para.blocks.last(), Some(Block::Cell { .. }));
        let spacing = if para.code || in_cell {
            0.0
        } else if para.tight {
            3.0
        } else {
            11.0
        };
        p.setParagraphSpacing(spacing * s);
        if para.heading > 0 {
            p.setParagraphSpacingBefore(if para.heading <= 2 { 14.0 } else { 8.0 } * s);
            p.setParagraphSpacing(9.0 * s);
        }
        if para.list > 0 {
            let head = f64::from(para.list) * INDENT * s;
            p.setHeadIndent(head);
            p.setFirstLineHeadIndent(if para.marker { head - INDENT * s } else { head });
            let tab = unsafe {
                NSTextTab::initWithTextAlignment_location_options(
                    NSTextTab::alloc(),
                    NSTextAlignment::Left,
                    head,
                    &NSDictionary::new(),
                )
            };
            p.setTabStops(Some(&NSArray::from_retained_slice(&[tab])));
        }
        p.setAlignment(match para.align {
            Align::Left => NSTextAlignment::Natural,
            Align::Center => NSTextAlignment::Center,
            Align::Right => NSTextAlignment::Right,
        });
        if !para.blocks.is_empty() {
            let blocks: Vec<_> = para.blocks.iter().map(|&b| self.block(b)).collect();
            p.setTextBlocks(&NSArray::from_retained_slice(&blocks));
        }
        self.paras.insert(id, p.clone());
        p
    }

    fn font(&mut self, heading: u8, mono: bool, flags: u8) -> Retained<NSFont> {
        let traits = flags & (render::BOLD | render::ITALIC | render::SUPER);
        if let Some(f) = self.fonts.get(&(heading, mono, traits)) {
            return f.clone();
        }
        let base = match heading {
            1 => 28.0,
            2 => 22.0,
            3 => 18.0,
            4 => 16.0,
            _ => BODY,
        };
        let mut size = base * self.scale;
        if mono {
            size *= 0.88;
        }
        if flags & render::SUPER != 0 {
            size *= 0.75;
        }
        let bold = heading > 0 || flags & render::BOLD != 0;
        let weight = unsafe {
            if bold {
                NSFontWeightSemibold
            } else {
                NSFontWeightRegular
            }
        };
        let mut font = if mono {
            NSFont::monospacedSystemFontOfSize_weight(size, weight)
        } else {
            NSFont::systemFontOfSize_weight(size, weight)
        };
        if flags & render::ITALIC != 0 {
            let desc = font.fontDescriptor();
            let desc = desc.fontDescriptorWithSymbolicTraits(
                desc.symbolicTraits() | NSFontDescriptorSymbolicTraits::TraitItalic,
            );
            if let Some(italic) = NSFont::fontWithDescriptor_size(&desc, size) {
                font = italic;
            }
        }
        self.fonts.insert((heading, mono, traits), font.clone());
        font
    }

    fn attributes(&mut self, doc: &Document, para_id: u32, flags: u8, token: Token) -> Attrs {
        if let Some(a) = self.attrs.get(&(para_id, flags, token)) {
            return a.clone();
        }
        let para = &doc.paras[para_id as usize];
        let attrs: Attrs = NSMutableDictionary::new();
        let mono = para.code || flags & render::CODE != 0;
        let font = self.font(para.heading, mono, flags);
        let style = self.paragraph(para_id, para);
        // Couleurs système : elles s'adaptent au mode sombre.
        let color = match token {
            Token::Keyword => NSColor::systemPinkColor(),
            Token::Str => NSColor::systemBrownColor(),
            Token::Comment => NSColor::secondaryLabelColor(),
            Token::Number => NSColor::systemBlueColor(),
            Token::Name => NSColor::systemIndigoColor(),
            Token::Added => NSColor::systemGreenColor(),
            Token::Removed => NSColor::systemRedColor(),
            Token::Plain if flags & render::DIM != 0 || para.heading == 6 => NSColor::secondaryLabelColor(),
            Token::Plain => NSColor::labelColor(),
        };
        unsafe {
            set(&attrs, NSFontAttributeName, &font);
            set(&attrs, NSParagraphStyleAttributeName, &style);
            set(&attrs, NSForegroundColorAttributeName, &color);
            if mono && !para.code {
                set(&attrs, NSBackgroundColorAttributeName, &NSColor::quaternarySystemFillColor());
            }
            if flags & render::STRIKE != 0 {
                set(&attrs, NSStrikethroughStyleAttributeName, &NSNumber::new_isize(1));
            }
            if flags & render::SUPER != 0 {
                set(&attrs, NSBaselineOffsetAttributeName, &NSNumber::new_f64(5.0 * self.scale));
            }
        }
        self.attrs.insert((para_id, flags, token), attrs.clone());
        attrs
    }
}

fn load_image(base: &Path, url: &str) -> Option<Retained<NSTextAttachment>> {
    let path = url.strip_prefix("file://").unwrap_or(url);
    let path = base.join(crate::percent_decode(path));
    // `is_file` écarte les tubes et périphériques, qui bloqueraient la lecture.
    if !path.is_file() {
        return None;
    }
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path.to_str()?))?;
    let size = image.size();
    if size.width <= 0.0 {
        return None;
    }
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&image));
    let width = size.width.min(MAX_IMAGE);
    attachment.setBounds(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width, size.height * width / size.width),
    ));
    Some(attachment)
}

fn missing_image() -> Option<Retained<NSTextAttachment>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        ns_string!("photo"),
        Some(ns_string!("image introuvable")),
    )?;
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&image));
    Some(attachment)
}

pub fn attributed(doc: &Document, base: &Path, scale: f64) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(&doc.text),
    );
    let mut styler = Styler {
        scale,
        blocks: HashMap::new(),
        tables: HashMap::new(),
        paras: HashMap::new(),
        fonts: HashMap::new(),
        attrs: HashMap::new(),
    };
    out.beginEditing();
    for run in &doc.runs {
        let range = NSRange::new(run.start, run.len);
        let attrs = styler.attributes(doc, run.para, run.flags, run.token);
        unsafe { out.setAttributes_range(Some(&attrs), range) };
        if let Some(link) = run.link {
            let url = NSString::from_str(&doc.links[link as usize]);
            unsafe { out.addAttribute_value_range(NSLinkAttributeName, &url, range) };
        }
        if let Some(image) = run.image {
            // Une image introuvable garde sa place (les ancres restent justes).
            if let Some(a) = load_image(base, &doc.images[image as usize]).or_else(missing_image) {
                unsafe { out.addAttribute_value_range(NSAttachmentAttributeName, &a, range) };
            }
        }
    }
    out.endEditing();
    out
}
