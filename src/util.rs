//! Small drawing and formatting helpers shared by the panels.

use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Sense, pos2, vec2};

use crate::git::{FileChange, FileState};
use crate::icons::{self, Icon};
use crate::theme::Palette;

/// Round avatar: the author's profile picture when it is available, otherwise initials
/// on a colour that stays the same for each e-mail address.
pub fn avatar(p: &egui::Painter, c: Pos2, r: f32, name: &str, email: &str) {
    avatar_with(p, c, r, name, email, 2);
}

/// [`avatar`] with at most `letters` initials (a stack has room for one only).
fn avatar_with(p: &egui::Painter, c: Pos2, r: f32, name: &str, email: &str, letters: usize) {
    if let Some(tex) = crate::avatars::texture(p.ctx(), email) {
        let rect = egui::Rect::from_center_size(c, vec2(r * 2.0, r * 2.0));
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // A rounded rectangle as wide as it is round is a circle: the picture gets clipped to it.
        p.add(egui::epaint::RectShape::filled(rect, CornerRadius::same(r.round() as u8), Color32::WHITE).with_texture(tex, uv));
        return;
    }
    // Without an e-mail (GitHub logins, co-author names) the name picks the colour, so
    // different people still get different discs.
    let key = if email.is_empty() { name } else { email };
    let hash = key.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    let hue = (hash % 360) as f32 / 360.0;
    let fill: Color32 = egui::ecolor::Hsva::new(hue, 0.45, 0.78, 1.0).into();
    p.circle_filled(c, r, fill);
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(letters)
        .collect::<String>()
        .to_uppercase();
    p.text(c, Align2::CENTER_CENTER, initials, FontId::proportional(r * 0.95), Color32::from_rgb(0x22, 0x1e, 0x2a));
}

/// How far apart the faces of [`avatar_stack`] sit, in radii: enough of each shows for
/// its initials to stay readable.
pub const STACK_STEP: f32 = 1.6;

/// "Name <email>" split into its name and e-mail; a bare name has no e-mail.
pub fn person(s: &str) -> (&str, &str) {
    match s.split_once('<') {
        Some((name, rest)) => (name.trim(), rest.trim_end().trim_end_matches('>').trim()),
        None => (s.trim(), ""),
    }
}

/// Overlapping avatars, Figma style: each one sits over the one before it, cut out by a
/// ring of `bg` (the colour under the stack). Past `max` faces the rest fold into a "+N" disc.
/// `people` are (name, e-mail) pairs; returns the width the stack takes from `left`.
pub fn avatar_stack(p: &egui::Painter, left: Pos2, r: f32, people: &[(&str, &str)], max: usize, bg: Color32, pal: &Palette) -> f32 {
    let shown = if people.len() > max { max.saturating_sub(1) } else { people.len() };
    let extra = people.len() - shown;
    let slots = shown + usize::from(extra > 0);
    if slots == 0 {
        return 0.0;
    }
    let step = r * STACK_STEP;
    let ring = (r * 0.18).max(1.5);
    let center = |i: usize| pos2(left.x + r + step * i as f32, left.y);
    let letters = if slots == 1 { 2 } else { 1 };
    for (i, (name, email)) in people.iter().take(shown).enumerate() {
        p.circle_filled(center(i), r + ring, bg);
        avatar_with(p, center(i), r, name, email, letters);
    }
    if extra > 0 {
        let c = center(shown);
        p.circle_filled(c, r + ring, bg);
        p.circle_filled(c, r, pal.hover);
        p.text(c, Align2::CENTER_CENTER, format!("+{extra}"), FontId::proportional(r * 0.85), pal.text2());
    }
    2.0 * r + step * (slots - 1) as f32
}

pub fn rel_time(t: i64) -> String {
    let now = chrono::Utc::now().timestamp();
    let d = (now - t).max(0);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=2_591_999 => {
            let n = d / 86_400;
            if n == 1 { "yesterday".into() } else { format!("{n} days ago") }
        }
        _ => Local.timestamp_opt(t, 0).single().map(|dt| dt.format("%d %b %Y").to_string()).unwrap_or_default(),
    }
}

/// Commit date in the history table: 07-11-2026 14:32 (local time).
pub fn short_date_time(t: i64) -> String {
    Local.timestamp_opt(t, 0).single().map(|dt| dt.format("%d-%m-%Y %H:%M").to_string()).unwrap_or_default()
}

pub fn abs_time(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|dt| dt.format("%A %d %B %Y, %H:%M").to_string())
        .unwrap_or_default()
}

pub fn state_color(state: FileState, pal: &Palette) -> Color32 {
    match state {
        FileState::Added | FileState::Untracked => pal.added,
        FileState::Deleted => pal.removed,
        FileState::Conflicted => pal.warn,
        FileState::Renamed | FileState::TypeChange => pal.lane(5),
        FileState::Modified => pal.lane(3),
    }
}

/// Height of a file line; fixed so long lists can be virtualised.
pub const FILE_ROW_H: f32 = 28.0;

/// Small coloured mark for a file's change: pencil (modified), plus (new), minus
/// (deleted), arrow (renamed), exclamation (conflict).
pub fn status_icon(p: &egui::Painter, c: Pos2, state: FileState, color: Color32) {
    let icon = match state {
        FileState::Added | FileState::Untracked => Icon::StatusAdded,
        FileState::Deleted => Icon::StatusDeleted,
        FileState::Renamed | FileState::TypeChange => Icon::StatusRenamed,
        FileState::Conflicted => Icon::StatusConflict,
        FileState::Modified => Icon::StatusModified,
    };
    icons::paint(p, egui::Rect::from_center_size(c, vec2(15.0, 15.0)), icon, color);
}

/// An icon followed by a text, hoverable as one piece (for a tooltip).
pub fn icon_label(ui: &mut egui::Ui, icon: Icon, side: f32, text: egui::RichText, color: Color32) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add(icons::image(ui.ctx(), icon, side, color));
        ui.label(text);
    })
    .response
}

/// Single-line search box with a magnifier drawn inside, before the text.
pub fn search_field(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32, pal: &Palette) -> egui::Response {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .margin(egui::Margin { left: 28, right: 6, top: 4, bottom: 4 })
            .desired_width(width),
    );
    let r = resp.rect;
    icons::paint(ui.painter(), egui::Rect::from_center_size(pos2(r.left() + 15.0, r.center().y), vec2(15.0, 15.0)), Icon::Search, pal.muted);
    resp
}

/// A small outlined tag at the right end of a file row ("LFS 2.4 MB", "Locked by you").
pub struct RowBadge {
    pub text: String,
    pub color: Color32,
}

/// A clickable file line: change mark, then the path with its folder in a quieter colour
/// and the file name in full colour. In tree view `indent` shifts it under its folder and
/// only the name is shown. `badges` sit at the right end; the name is cut with "…" before
/// them, so the two never overlap. While hovered they make way for the `button` pill.
pub fn file_row(ui: &mut egui::Ui, f: &FileChange, pal: &Palette, selected: bool, button: Option<&str>, indent: f32, badges: &[RowBadge]) -> (egui::Response, bool) {
    let (full, resp) = ui.allocate_exact_size(vec2(ui.available_width(), FILE_ROW_H), Sense::click());
    let p = ui.painter_at(full);
    let rect = full.with_min_x(full.left() + indent);
    // Pointer anywhere on the row, including over its button (which takes the hover itself).
    let hovered = ui.rect_contains_pointer(full);
    if selected {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(5), pal.selected);
    } else if hovered {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(5), pal.hover);
    }
    status_icon(&p, pos2(rect.left() + 14.0, rect.center().y), f.state, state_color(f.state, pal));

    // Badges first, from the right: they decide how much room the name gets. They stay
    // laid out while hovered (only hidden) so the name doesn't jump under the pointer.
    let mut text_right = rect.right() - 8.0;
    let badge_font = FontId::proportional(10.5);
    for b in badges {
        let g = p.layout_no_wrap(b.text.clone(), badge_font.clone(), b.color);
        let r = egui::Rect::from_min_size(pos2(text_right - g.size().x - 12.0, rect.center().y - 9.0), vec2(g.size().x + 12.0, 18.0));
        if !hovered {
            p.rect_filled(r, CornerRadius::same(5), b.color.gamma_multiply(0.12));
            p.rect_stroke(r, CornerRadius::same(5), egui::Stroke::new(1.0, b.color.gamma_multiply(0.55)), egui::StrokeKind::Inside);
            p.galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, b.color);
        }
        text_right = r.left() - 6.0;
    }

    let (dir, name) = match f.path.rfind('/') {
        Some(i) => (&f.path[..=i], &f.path[i + 1..]),
        None => ("", f.path.as_str()),
    };
    // The file name first, then (in path view) its folder, smaller and quieter.
    let x = rect.left() + 30.0;
    let name_g = truncated(ui, name, FontId::proportional(13.0), pal.text, text_right - x);
    let name_w = name_g.size().x;
    p.galley(pos2(x, rect.center().y - name_g.size().y / 2.0), name_g, pal.text);
    let dir_x = x + name_w + 8.0;
    if !dir.is_empty() && indent == 0.0 && dir_x + 24.0 < text_right {
        let dir_g = truncated(ui, dir.trim_end_matches('/'), FontId::proportional(11.5), pal.muted, text_right - dir_x);
        p.galley(pos2(dir_x, rect.center().y - dir_g.size().y / 2.0 + 1.0), dir_g, pal.muted);
    }

    let clicked_button = match button {
        Some(label) if hovered => hover_pill(ui, full, label, pal, resp.id.with("pill")),
        _ => false,
    };
    let resp = resp.on_hover_text(f.old_path.as_ref().map_or(f.path.clone(), |o| format!("{o} → {}", f.path)));
    (resp, clicked_button)
}

/// `text` on one line, cut with "…" at `max_w`.
pub fn truncated(ui: &egui::Ui, text: &str, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(12.0));
    ui.painter().layout_job(job)
}

thread_local! {
    /// Parsed markdown and its laid-out pieces; egui draws on one thread, so one cache does.
    static MARKDOWN_CACHE: std::cell::RefCell<egui_commonmark::CommonMarkCache> = std::cell::RefCell::new(egui_commonmark::CommonMarkCache::default());
}

/// GitHub-flavoured markdown (headings, lists, tables, code, links) drawn as rich text.
/// Descriptions and comments come from GitHub in markdown; shown raw, a table is just pipes.
pub fn markdown(ui: &mut egui::Ui, text: &str) {
    MARKDOWN_CACHE.with_borrow_mut(|cache| {
        egui_commonmark::CommonMarkViewer::new().show(ui, cache, text);
    });
}

/// A square button with an outlined icon, as tall as a text field (28 px): the edit pencils,
/// the "+" next to a login field. A glyph in `small_button` was too small to hit or read.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(6), if hovered { pal.hover } else { pal.card }, egui::Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    icons::paint(p, rect.shrink(7.0), icon, if hovered { pal.text } else { pal.text2() });
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A frameless small icon (the "×" that removes a reviewer): only a soft background on hover.
pub fn quiet_icon_button(ui: &mut egui::Ui, icon: Icon, pal: &Palette) -> egui::Response {
    let resp = icons::ghost_button(ui, icon, 14.0, pal.muted, pal.hover);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Small action pill drawn inside the right end of a hovered row. It stays within the
/// row's height and away from the scrollbar, so hovering never makes anything bigger.
pub fn hover_pill(ui: &mut egui::Ui, row: egui::Rect, label: &str, pal: &Palette, id: egui::Id) -> bool {
    let font = FontId::proportional(11.5);
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pal.text).size().x + 18.0;
    let r = egui::Rect::from_min_size(pos2(row.right() - w - 14.0, row.center().y - 10.0), vec2(w, 20.0));
    let resp = ui.interact(r, id, Sense::click());
    // Opaque, so the file name under it never shows through.
    let fill = if resp.hovered() { pal.accent } else { mix(pal.card, pal.accent, 0.35) };
    let fg = if resp.hovered() { pal.accent_text } else { pal.text };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(10), fill);
    p.text(r.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

/// An opaque colour `t` of the way from `a` to `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// A rounded block inside a tile (commit composer, commit summary, home cards).
pub fn card(pal: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.card)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
}

/// One flush region of the repository window (side panel, content), filled edge to edge;
/// the 1 px separator lines between panels draw the borders (Vemark: hairlines, no gaps).
pub fn fill_pane<R>(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            add(ui)
        })
        .inner
}

/// `text` cut from the front with "…" so it fits `max_w` in `font`; unchanged when it fits.
/// For names whose end matters most, like branches (`…/level-generator/tutorial-rule`).
pub fn elide_start(ui: &egui::Ui, text: &str, font: egui::FontId, max_w: f32) -> String {
    let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for start in 1..chars.len() {
        let candidate: String = std::iter::once('…').chain(chars[start..].iter().copied()).collect();
        if width(&candidate) <= max_w {
            return candidate;
        }
    }
    "…".to_string()
}

/// A filled accent button (main action of a panel).
pub fn accent_button(text: impl Into<String>, pal: &Palette) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text.into()).color(pal.accent_text).strong())
        .fill(pal.accent)
        .stroke(egui::Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(0.0, 32.0))
}

/// Two or more choices shown as one pill with the active part filled.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, pal: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    // Vemark segmented control: a chrome-coloured track, the chosen part a surface pill.
    egui::Frame::new().fill(pal.canvas).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(2)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        // Inside a right-aligned row items are laid out from the right: reverse them so
        // the choices still read left to right.
        let reversed = ui.layout().prefer_right_to_left();
        ui.horizontal(|ui| {
            let ordered: Vec<&(T, &str)> = if reversed { options.iter().rev().collect() } else { options.iter().collect() };
            for (v, label) in ordered {
                let on = *value == *v;
                let text = egui::RichText::new(*label).size(12.0).color(if on { pal.text } else { pal.muted });
                let b = egui::Button::new(text)
                    .fill(if on { pal.panel } else { Color32::TRANSPARENT })
                    .stroke(if on { egui::Stroke::new(1.0, pal.border) } else { egui::Stroke::NONE })
                    .corner_radius(CornerRadius::same(6))
                    .min_size(vec2(0.0, 22.0));
                if ui.add(b).clicked() && !on {
                    *value = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Gives menu entries room on the left: egui's menu style squeezes button padding to 2 px,
/// so the hover highlight touched the text. Call it first in every menu.
pub fn menu_pad(ui: &mut egui::Ui) {
    ui.spacing_mut().button_padding = vec2(12.0, 5.0);
    ui.spacing_mut().item_spacing.y = 2.0;
}

/// Vemark section label: small capitals, slightly spaced out, in the quiet text colour.
pub fn section_title(ui: &mut egui::Ui, text: &str, pal: &Palette) {
    ui.label(egui::RichText::new(text.to_uppercase()).size(10.5).color(pal.muted).strong().extra_letter_spacing(0.6));
}
