//! Dièse : lecteur Markdown natif pour macOS (AppKit, sans webview).

mod app;
mod minimap;
mod scroll;
mod toc;

fn main() {
    app::run();
}
