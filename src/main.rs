//! Dièse : lecteur Markdown natif pour macOS (AppKit, sans webview).

mod app;
mod highlight;
mod minimap;
mod outline;
mod render;
mod scroll;
mod source;
mod style;
mod toc;

/// Décode les `%xx` d'un chemin ou d'une ancre.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |j: usize| b.get(j).and_then(|&c| (c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn main() {
    app::run();
}
