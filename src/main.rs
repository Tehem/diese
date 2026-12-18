//! Dièse : lecteur et éditeur Markdown natif pour macOS (AppKit, sans webview).

mod app;
mod minimap;
mod positions;
mod scroll;
mod toc;

fn main() {
    app::run();
}
