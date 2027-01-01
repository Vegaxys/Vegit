//! Vegit: a friendly desktop git client.
//!
//! Usage: `vegit [repository-folder]` or `vegit --screenshot <file.png>` (draws about
//! 120 frames of the sample project, saves the window as a PNG and exits).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod access;
mod app;
mod avatars;
mod conflict;
mod demo;
mod diff;
mod extras;
mod filelist;
mod forge;
mod git;
mod graph;
mod icons;
mod lfs;
mod overlay;
mod pr;
mod preview;
mod rewrite;
mod safety;
mod worktree;
#[cfg(test)]
mod tests;
mod theme;
mod ui;
mod ui_big;
mod ui_detail;
mod ui_extra;
mod ui_graph;
mod ui_pr;
mod ui_pr_review;
mod ui_quick;
mod ui_side;
mod update;
mod util;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Hidden mode for history edits: git calls Vegit as its sequence editor to receive the
    // prepared todo list (see rewrite.rs). No window opens.
    let raw: Vec<String> = std::env::args().collect();
    if let Some(code) = rewrite::sequence_editor_main(&raw) {
        std::process::exit(code);
    }
    #[cfg(target_os = "macos")]
    add_homebrew_to_path();
    let mut screenshot: Option<PathBuf> = None;
    let mut open: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            screenshot = Some(PathBuf::from(p));
        } else if !a.starts_with("--") {
            open = Some(PathBuf::from(a));
        }
    }

    let viewport = egui::ViewportBuilder::default()
        .with_title("Vegit")
        .with_inner_size([1440.0, 880.0])
        .with_min_inner_size([900.0, 560.0])
        .with_icon(icons::app_icon(256));
    // macOS keeps its own window (rounded corners, shadow, traffic lights, native resizing)
    // with a transparent title bar, so the tab strip is drawn under the traffic lights.
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    // Elsewhere the theme draws the whole window, title bar included.
    #[cfg(not(target_os = "macos"))]
    let viewport = viewport.with_decorations(false);
    let options = eframe::NativeOptions {
        viewport,
        persist_window: screenshot.is_none(),
        ..Default::default()
    };

    eframe::run_native(
        "Vegit",
        options,
        Box::new(move |cc| {
            let mut app = app::VegitApp::new(cc, screenshot);
            if let Some(p) = open {
                if let Err(e) = app.open_repo(&p, true) {
                    eprintln!("{e}");
                }
            }
            Ok(Box::new(app))
        }),
    )
}

/// An app opened from the Dock or the Finder only gets `/usr/bin:/bin:/usr/sbin:/sbin`, so
/// git could not find tools installed with Homebrew (git-lfs above all). Put the Homebrew
/// folders first, as `brew shellenv` does in a terminal, so Vegit sees what the terminal sees.
#[cfg(target_os = "macos")]
fn add_homebrew_to_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"]
        .iter()
        .map(PathBuf::from)
        .filter(|d| d.is_dir() && !std::env::split_paths(&current).any(|p| &p == d))
        .collect();
    if dirs.is_empty() {
        return;
    }
    dirs.extend(std::env::split_paths(&current));
    if let Ok(path) = std::env::join_paths(dirs) {
        // SAFETY: called at the very start of main, before any other thread exists.
        unsafe { std::env::set_var("PATH", path) };
    }
}
