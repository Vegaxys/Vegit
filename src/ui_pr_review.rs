//! "Files changed" of the pull request view: the code review.
//!
//! The file list on the left jumps to a file; on the right every file is a card with its
//! diff (one column or side by side). A click on a line opens a comment box under it: the
//! comment goes out at once ("Add single comment") or waits in the review ("Start a
//! review"), sent with a verdict from "Finish review". Threads already on GitHub show under
//! their line, with a reply box. Edits go through `PrEdit`; this file only draws and edits
//! the view's own state (`PrView`).

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

use crate::app::Action;
use crate::diff::{DiffLine, DiffRow, ParsedDiff, SplitRow};
use crate::icons::{self, Icon};
use crate::pr::{DiffSide, LineDraft, PrDetail, PrEdit, PrFile, PrView, ReviewComment, ReviewVerdict};
use crate::theme::Palette;
use crate::ui_detail::{DIFF_ROW_H, diff_line, split_cell};
use crate::util::{accent_button, avatar, segmented};

/// Above this many lines a diff stays folded until asked for, like on GitHub: drawing
/// thousands of rows for a generated file would slow the whole review down.
const BIG_DIFF_LINES: usize = 600;
const HEADER_H: f32 = 36.0;
const CHAR_W: f32 = 7.6;

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn status_color(f: &PrFile, pal: &Palette) -> Color32 {
    match f.letter() {
        "A" => pal.added,
        "D" => pal.removed,
        "R" | "C" => pal.accent,
        _ => pal.warn,
    }
}

/// The whole "Files changed" page.
pub fn files_page(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, pal: &Palette, acts: &mut Vec<Action>) {
    toolbar(ui, v, d, pal);
    if v.review_open {
        review_box(ui, v, d, pal, acts);
    }
    ui.add_space(6.0);
    if d.files.is_empty() {
        ui.label(RichText::new("No file changed, or GitHub hasn't listed them yet.").color(pal.muted));
        return;
    }

    egui::Panel::left("pr_review_files")
        .resizable(true)
        .default_size(250.0)
        .size_range(170.0..=440.0)
        .show_separator_line(true)
        .frame(egui::Frame::new().inner_margin(egui::Margin { right: 6, ..Default::default() }))
        .show(ui, |ui| file_list(ui, v, d, pal));

    let view_w = ui.available_width();
    // Wide enough for the longest line, so nothing is cut: the area scrolls sideways.
    let longest = d.files.iter().filter_map(|f| f.diff.as_ref()).map(|p| p.max_chars).max().unwrap_or(0) as f32 * CHAR_W;
    // Split keeps both halves on screen and cuts long lines, like GitHub; unified scrolls.
    let content_w = if v.split { view_w - 14.0 } else { view_w.max(140.0 + longest) };
    egui::ScrollArea::both().id_salt("pr_review_diff").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_min_width(content_w);
        for f in &d.files {
            file_card(ui, v, d, f, content_w, view_w, pal, acts);
            ui.add_space(10.0);
        }
    });
}

fn toolbar(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, pal: &Palette) {
    ui.horizontal(|ui| {
        let n = d.files.len();
        let seen = d.files.iter().filter(|f| v.viewed.contains(&f.path)).count();
        ui.label(RichText::new(format!("{seen} / {n} file{} viewed", plural(n))).color(pal.text2()));
        // A thin progress bar: how much of the review is done.
        let (bar, _) = ui.allocate_exact_size(vec2(90.0, 6.0), Sense::hover());
        ui.painter().rect_filled(bar, CornerRadius::same(3), pal.canvas);
        if n > 0 {
            let done = Rect::from_min_size(bar.min, vec2(bar.width() * seen as f32 / n as f32, bar.height()));
            ui.painter().rect_filled(done, CornerRadius::same(3), pal.added);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let pending = v.pending.len();
            let label = if pending == 0 { "Finish review".to_string() } else { format!("Finish review  ({pending} pending)") };
            if ui.add(accent_button(label, pal)).on_hover_text("Approve, request changes or comment, and send the pending line comments").clicked() {
                v.review_open = !v.review_open;
            }
            segmented(ui, pal, &mut v.split, &[(false, "Unified"), (true, "Split")]);
            let all_folded = d.files.iter().all(|f| v.folded.contains(&f.path));
            if ui.button(if all_folded { "Unfold all" } else { "Fold all" }).clicked() {
                if all_folded {
                    v.folded.clear();
                } else {
                    v.folded.extend(d.files.iter().map(|f| f.path.clone()));
                }
            }
        });
    });
}

/// "Finish your review": a summary, the verdict, and the pending comments go out together.
fn review_box(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, pal: &Palette, acts: &mut Vec<Action>) {
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.5, pal.accent))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Finish your review").strong().size(15.0));
            ui.add(egui::TextEdit::multiline(&mut v.review_body).hint_text("Leave a summary (optional for an approval)").desired_rows(3).desired_width(f32::INFINITY));
            ui.add_space(4.0);
            let choices = [
                (ReviewVerdict::Comment, "Comment", "General feedback, without approving"),
                (ReviewVerdict::Approve, "Approve", "These changes can be merged"),
                (ReviewVerdict::RequestChanges, "Request changes", "Changes are needed before merging"),
            ];
            for (verdict, name, hint) in choices {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut v.verdict, verdict, RichText::new(name).strong());
                    ui.label(RichText::new(hint).size(12.0).color(pal.muted));
                });
            }
            ui.add_space(4.0);
            // GitHub refuses a comment review with nothing in it, and changes requested without
            // saying which.
            let has_body = !v.review_body.trim().is_empty();
            let (ok, why) = match v.verdict {
                ReviewVerdict::Approve => (true, ""),
                ReviewVerdict::Comment => (has_body || !v.pending.is_empty(), "Write a summary or add a line comment first."),
                ReviewVerdict::RequestChanges => (has_body, "Say what to change in the summary."),
            };
            ui.horizontal(|ui| {
                let n = v.pending.len();
                ui.label(RichText::new(format!("{n} pending line comment{}", plural(n))).size(12.0).color(if n > 0 { pal.warn } else { pal.muted }));
                if !ok {
                    ui.label(RichText::new(why).size(12.0).color(pal.muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(ok && !v.busy, accent_button("Submit review", pal)).clicked() {
                        acts.push(Action::EditPr(PrEdit::Review { commit: d.head_sha.clone(), verdict: v.verdict, body: v.review_body.trim().to_string(), comments: v.pending.clone() }));
                    }
                    if ui.button("Cancel").clicked() {
                        v.review_open = false;
                    }
                });
            });
        });
}

/// The file list: folders as headings, then each file with its status, comments and
/// whether it was viewed. A click scrolls the diff to it.
fn file_list(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, pal: &Palette) {
    ui.label(RichText::new(format!("Files ({})", d.files.len())).strong().color(pal.text2()));
    ui.add_space(4.0);
    let mut order: Vec<&PrFile> = d.files.iter().collect();
    order.sort_by(|a, b| a.path.cmp(&b.path));
    egui::ScrollArea::vertical().id_salt("pr_review_list").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut dir_shown: Option<&str> = None;
        for f in order {
            let (dir, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
            if !dir.is_empty() && dir_shown != Some(dir) {
                ui.horizontal(|ui| {
                    ui.add(icons::image(ui.ctx(), Icon::FolderOpen, 14.0, pal.muted));
                    ui.add(egui::Label::new(RichText::new(dir).size(12.5).color(pal.text2())).truncate());
                });
                dir_shown = Some(dir);
            }
            let indent = if dir.is_empty() { 4.0 } else { 20.0 };
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(6), pal.hover);
            }
            let p = ui.painter().with_clip_rect(r);
            let y = r.center().y;
            p.text(pos2(r.left() + indent, y), Align2::LEFT_CENTER, f.letter(), FontId::monospace(12.0), status_color(f, pal));
            let viewed = v.viewed.contains(&f.path);
            let mut right = r.right() - 4.0;
            if viewed {
                icons::image(ui.ctx(), Icon::Check, 14.0, pal.added).paint_at(ui, Rect::from_center_size(pos2(right - 7.0, y), vec2(13.0, 13.0)));
                right -= 18.0;
            }
            let threads = d.threads(&f.path).count() + v.pending.iter().filter(|c| c.path == f.path).count();
            if threads > 0 {
                // A small pill with the number of comment threads on the file.
                let g = p.layout_no_wrap(threads.to_string(), FontId::proportional(11.0), pal.accent);
                let pill = Rect::from_center_size(pos2(right - g.size().x / 2.0 - 6.0, y), vec2(g.size().x + 12.0, 16.0));
                p.rect_filled(pill, CornerRadius::same(8), pal.accent.gamma_multiply(0.2));
                p.galley(pos2(pill.center().x - g.size().x / 2.0, y - g.size().y / 2.0), g, pal.accent);
                right = pill.left() - 4.0;
            }
            let name_color = if viewed { pal.muted } else { pal.text };
            let name_clip = Rect::from_min_max(r.min, pos2(right - 4.0, r.max.y));
            p.with_clip_rect(name_clip).text(pos2(r.left() + indent + 16.0, y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), name_color);
            let resp = resp.on_hover_text(format!("{}\n+{}  −{}", f.path, f.additions, f.deletions));
            if resp.clicked() {
                v.folded.remove(&f.path);
                v.scroll_to = Some(f.path.clone());
            }
        }
    });
}

/// One file: its header (fold, status, path, counts, Viewed) and its diff with the comments.
#[allow(clippy::too_many_arguments)]
fn file_card(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, f: &PrFile, content_w: f32, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    let folded = v.folded.contains(&f.path);
    let (hr, hresp) = ui.allocate_exact_size(vec2(content_w, HEADER_H), Sense::click());
    if v.scroll_to.as_deref() == Some(f.path.as_str()) {
        ui.scroll_to_rect(hr, Some(egui::Align::TOP));
        v.scroll_to = None;
    }
    // The header's controls stay in the visible part even when the diff is scrolled sideways.
    let vis = hr.intersect(ui.clip_rect());
    let corners = if folded { CornerRadius::same(8) } else { CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 } };
    ui.painter().rect(hr, corners, pal.card, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    let y = hr.center().y;
    let mut x = vis.left().max(hr.left()) + 10.0;
    let chevron = icons::image(ui.ctx(), if folded { Icon::ChevronRight } else { Icon::ChevronDown }, 14.0, pal.text2());
    chevron.paint_at(ui, Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 14.0)));
    x += 22.0;
    let p = ui.painter();
    p.text(pos2(x, y), Align2::LEFT_CENTER, f.letter(), FontId::monospace(13.0), status_color(f, pal));
    x += 16.0;
    let path = if f.previous_path.is_empty() { f.path.clone() } else { format!("{} → {}", f.previous_path, f.path) };
    let g = p.layout_no_wrap(path, FontId::monospace(13.0), pal.text);
    let path_w = g.size().x;
    p.galley(pos2(x, y - g.size().y / 2.0), g, pal.text);
    x += path_w + 6.0;
    let copy_r = Rect::from_min_size(pos2(x, y - 11.0), vec2(40.0, 22.0));
    if ui.put(copy_r, egui::Button::new(RichText::new("Copy").size(11.5).color(pal.muted)).frame(false)).on_hover_text("Copy the path").clicked() {
        acts.push(Action::Copy(f.path.clone()));
    }

    // Right end: Viewed, then the counts.
    let right = vis.right() - 10.0;
    let mut viewed = v.viewed.contains(&f.path);
    let viewed_r = Rect::from_min_max(pos2(right - 128.0, hr.top() + 6.0), pos2(right, hr.bottom() - 6.0));
    let toggled = ui
        .put(viewed_r, egui::Checkbox::new(&mut viewed, RichText::new("Viewed").size(12.5)))
        .on_hover_text("Tick it once reviewed: the file folds away and counts in the progress")
        .changed();
    if toggled {
        if viewed {
            v.viewed.insert(f.path.clone());
            v.folded.insert(f.path.clone());
        } else {
            v.viewed.remove(&f.path);
            v.folded.remove(&f.path);
        }
    }
    let counts = format!("+{}  −{}", f.additions, f.deletions);
    let g = ui.painter().layout_no_wrap(counts, FontId::monospace(12.5), pal.text2());
    let cx = viewed_r.left() - 12.0 - g.size().x;
    // Colour the two numbers separately.
    let plus = format!("+{}", f.additions);
    ui.painter().text(pos2(cx, y), Align2::LEFT_CENTER, &plus, FontId::monospace(12.5), pal.added);
    ui.painter().text(pos2(cx + plus.len() as f32 * CHAR_W + 14.0, y), Align2::LEFT_CENTER, format!("−{}", f.deletions), FontId::monospace(12.5), pal.removed);

    if hresp.clicked() && !toggled {
        if folded {
            v.folded.remove(&f.path);
        } else {
            v.folded.insert(f.path.clone());
        }
    }
    if folded {
        return;
    }

    // The body, framed on three sides under the header.
    let top = ui.cursor().top();
    let body_w = content_w;
    match &f.diff {
        None => {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new("No text diff: a binary file, or one too big for GitHub's API.").color(pal.muted));
                if ui.link("See it on GitHub").clicked() {
                    acts.push(Action::OpenUrl(format!("{}/files", d.url)));
                }
            });
            ui.add_space(8.0);
        }
        Some(parsed) if parsed.hunks.is_empty() => {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new("No line changed (renamed, or only its mode changed).").color(pal.muted));
            });
            ui.add_space(8.0);
        }
        Some(parsed) => {
            let lines: usize = parsed.hunks.iter().map(|h| h.lines.len()).sum();
            if lines > BIG_DIFF_LINES && !v.unfolded_big.contains(&f.path) {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(RichText::new(format!("Large diff: {lines} lines.")).color(pal.muted));
                    if ui.button("Show it").clicked() {
                        v.unfolded_big.insert(f.path.clone());
                    }
                });
                ui.add_space(8.0);
            } else {
                ui.spacing_mut().item_spacing.y = 0.0;
                if v.split {
                    split_rows(ui, v, d, f, parsed, body_w, view_w, pal, acts);
                } else {
                    unified_rows(ui, v, d, f, parsed, body_w, view_w, pal, acts);
                }
                ui.spacing_mut().item_spacing.y = 4.0;
            }
        }
    }
    // Threads whose line changed in a later push no longer have a place in the diff.
    let outdated: Vec<&ReviewComment> = d.threads(&f.path).filter(|c| c.line.is_none()).collect();
    if !outdated.is_empty() {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("Outdated comment{} (the line changed since)", plural(outdated.len()))).size(12.0).color(pal.muted));
        });
        for c in outdated {
            thread(ui, v, d, c, view_w, pal, acts);
        }
    }
    let bottom = ui.cursor().top();
    let frame = Rect::from_min_max(pos2(hr.left(), top - 1.0), pos2(hr.left() + body_w, bottom));
    ui.painter().rect_stroke(frame, CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
}

/// One row of hunk header: the `@@ … @@` line, quiet.
fn hunk_row(ui: &mut egui::Ui, parsed: &ParsedDiff, hi: usize, w: f32, pal: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(w, DIFF_ROW_H + 2.0), Sense::hover());
    if ui.is_rect_visible(r) {
        ui.painter().rect_filled(r.shrink2(vec2(1.0, 0.0)), CornerRadius::ZERO, pal.row_alt);
        ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, &parsed.hunks[hi].header, FontId::monospace(11.5), pal.muted);
    }
}

/// Makes `r` a comment target for `line`: hover shows the "+" and a click opens the box.
fn comment_target(ui: &mut egui::Ui, v: &mut PrView, path: &str, line: &DiffLine, r: Rect, id: egui::Id, pal: &Palette) {
    let Some((side, no)) = DiffSide::anchor(line) else { return };
    if !ui.is_rect_visible(r) {
        return;
    }
    let busy_elsewhere = v.composer.as_ref().is_some_and(|c| !c.text.trim().is_empty() && !c.at(path, side, no));
    let hint = if busy_elsewhere { "Finish or cancel the open comment first" } else { "Comment on this line" };
    let resp = ui.interact(r, id, Sense::click()).on_hover_text(hint);
    if resp.hovered() && !busy_elsewhere {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let plus = Rect::from_min_size(pos2(r.left() + 3.0, r.top() + 2.0), vec2(DIFF_ROW_H - 4.0, DIFF_ROW_H - 4.0));
        ui.painter().rect_filled(plus, CornerRadius::same(4), pal.accent);
        ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(13.0), pal.accent_text);
    }
    if resp.clicked() && !busy_elsewhere {
        v.composer = Some(LineDraft { path: path.to_string(), line: no, side, reply_to: None, text: String::new() });
        v.focus_composer = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn unified_rows(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, f: &PrFile, parsed: &ParsedDiff, w: f32, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    for row in &parsed.rows {
        match *row {
            DiffRow::Gap => {
                ui.add_space(4.0);
            }
            DiffRow::Header(hi) => hunk_row(ui, parsed, hi, w, pal),
            DiffRow::Line(hi, li) => {
                let line = &parsed.hunks[hi].lines[li];
                let (r, _) = ui.allocate_exact_size(vec2(w, DIFF_ROW_H), Sense::hover());
                let inner = r.shrink2(vec2(1.0, 0.0));
                if ui.is_rect_visible(r) {
                    diff_line(ui.painter(), inner, line, pal);
                }
                comment_target(ui, v, &f.path, line, inner, ui.scope_id().with(("pr_line", &f.path, hi, li)), pal);
                if let Some((side, no)) = DiffSide::anchor(line) {
                    below_line(ui, v, d, &f.path, side, no, view_w, pal, acts);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn split_rows(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, f: &PrFile, parsed: &ParsedDiff, w: f32, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    for row in &parsed.split_rows {
        match *row {
            SplitRow::Gap => {
                ui.add_space(4.0);
            }
            SplitRow::Header(hi) => hunk_row(ui, parsed, hi, w, pal),
            SplitRow::Pair(left, right) => {
                let (r, _) = ui.allocate_exact_size(vec2(w, DIFF_ROW_H), Sense::hover());
                let half = (r.width() - 2.0) / 2.0;
                let lr = Rect::from_min_size(r.min + vec2(1.0, 0.0), vec2(half - 2.0, r.height()));
                let rr = Rect::from_min_size(r.min + vec2(half + 2.0, 0.0), vec2(half - 1.0, r.height()));
                let l = left.map(|(h, i)| &parsed.hunks[h].lines[i]);
                let rl = right.map(|(h, i)| &parsed.hunks[h].lines[i]);
                if ui.is_rect_visible(r) {
                    split_cell(ui, lr, l, true, pal);
                    split_cell(ui, rr, rl, false, pal);
                    ui.painter().vline(r.left() + half, r.y_range(), Stroke::new(1.0, pal.border));
                }
                // A context line sits on both sides but is one line: comment it from the right.
                let same = left == right;
                if let (Some(line), false) = (l, same) {
                    comment_target(ui, v, &f.path, line, lr, ui.scope_id().with(("pr_left", &f.path, left)), pal);
                }
                if let Some(line) = rl {
                    comment_target(ui, v, &f.path, line, rr, ui.scope_id().with(("pr_right", &f.path, right)), pal);
                }
                let mut anchors: Vec<(DiffSide, u32)> = Vec::new();
                if !same {
                    anchors.extend(l.and_then(DiffSide::anchor));
                }
                anchors.extend(rl.and_then(DiffSide::anchor));
                for (side, no) in anchors {
                    below_line(ui, v, d, &f.path, side, no, view_w, pal, acts);
                }
            }
        }
    }
}

/// Everything attached under one line: GitHub threads, pending comments, the open box.
#[allow(clippy::too_many_arguments)]
fn below_line(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, path: &str, side: DiffSide, no: u32, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    let threads: Vec<&ReviewComment> = d.threads(path).filter(|c| c.line == Some(no) && c.side == side).collect();
    let has_pending = v.pending.iter().any(|c| c.at(path, side, no));
    let has_box = v.composer.as_ref().is_some_and(|c| c.at(path, side, no));
    if threads.is_empty() && !has_pending && !has_box {
        return;
    }
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.add_space(4.0);
    for c in threads {
        thread(ui, v, d, c, view_w, pal, acts);
    }
    let mut remove = None;
    let mut edit = None;
    for (i, c) in v.pending.iter().enumerate().filter(|(_, c)| c.at(path, side, no)) {
        boxed(ui, view_w, pal.border, pal, |ui| {
            ui.horizontal(|ui| {
                chip(ui, "Pending", pal.warn);
                ui.label(RichText::new("Sent with the review").size(11.5).color(pal.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Delete").clicked() {
                        remove = Some(i);
                    }
                    if v.composer.is_none() && ui.small_button("Edit").clicked() {
                        edit = Some(i);
                    }
                });
            });
            ui.add(egui::Label::new(RichText::new(&c.text).color(pal.text)).wrap());
        });
    }
    if let Some(i) = edit {
        v.composer = Some(v.pending.remove(i));
        v.focus_composer = true;
    } else if let Some(i) = remove {
        v.pending.remove(i);
    }
    if has_box {
        composer(ui, v, d, view_w, pal, acts);
    }
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 0.0;
}

/// A block under a line, as wide as the visible area (not the scrolled content).
fn boxed(ui: &mut egui::Ui, view_w: f32, stroke: Color32, pal: &Palette, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        egui::Frame::new().fill(pal.panel).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            // The frame sits in a row: stack its content again, or it all lands on one line.
            ui.vertical(|ui| {
                ui.set_width((view_w - 60.0).clamp(280.0, 900.0));
                add(ui);
            });
        });
    });
}

fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new().fill(color.gamma_multiply(0.22)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(7, 1)).show(ui, |ui| {
        ui.label(RichText::new(text).size(11.0).color(color).strong());
    });
}

fn comment_body(ui: &mut egui::Ui, c: &ReviewComment, pal: &Palette) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
        avatar(ui.painter(), r.center(), 9.0, &c.author, "");
        ui.label(RichText::new(&c.author).strong().color(pal.text));
        ui.label(RichText::new(&c.when).size(11.5).color(pal.muted));
    });
    ui.add(egui::Label::new(RichText::new(&c.body).color(pal.text)).wrap());
}

/// A GitHub thread: the first comment, its replies, and a reply box or button.
fn thread(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, root: &ReviewComment, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    let replying = v.composer.as_ref().is_some_and(|c| c.reply_to == Some(root.id));
    let mut open_reply = false;
    boxed(ui, view_w, pal.border, pal, |ui| {
        comment_body(ui, root, pal);
        for r in d.replies(root.id) {
            ui.separator();
            comment_body(ui, r, pal);
        }
        if !replying {
            ui.add_space(2.0);
            let free = v.composer.as_ref().is_none_or(|c| c.text.trim().is_empty());
            if ui.add_enabled(free, egui::Button::new(RichText::new("Reply…").color(pal.text2()))).clicked() {
                open_reply = true;
            }
        }
    });
    if open_reply {
        v.composer = Some(LineDraft { path: root.path.clone(), line: root.line.unwrap_or(0), side: root.side, reply_to: Some(root.id), text: String::new() });
        v.focus_composer = true;
    }
    if replying {
        composer(ui, v, d, view_w, pal, acts);
    }
}

/// The open comment box (a new line comment or a reply).
fn composer(ui: &mut egui::Ui, v: &mut PrView, d: &PrDetail, view_w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    let Some(mut draft) = v.composer.take() else { return };
    let reply = draft.reply_to.is_some();
    let line_text = line_text(d, &draft);
    let mut close = false;
    boxed(ui, view_w, pal.accent, pal, |ui| {
        ui.horizontal(|ui| {
            let what = if reply { "Reply".to_string() } else { format!("Comment on line {}{}", draft.line, if draft.side == DiffSide::Left { " (old version)" } else { "" }) };
            ui.label(RichText::new(what).size(12.0).color(pal.text2()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("Markdown").size(11.0).color(pal.muted));
                if let (false, Some(text)) = (reply || draft.side == DiffSide::Left, &line_text) {
                    // GitHub turns a "suggestion" block into a change the author applies in one click.
                    if ui.small_button("± Suggest a change").on_hover_text("Propose new text for this line").clicked() {
                        if !draft.text.is_empty() && !draft.text.ends_with('\n') {
                            draft.text.push('\n');
                        }
                        draft.text.push_str(&format!("```suggestion\n{text}\n```\n"));
                    }
                }
                if ui.small_button("</>").on_hover_text("Insert a code block").clicked() {
                    draft.text.push_str("\n```\n\n```");
                }
            });
        });
        let edit = ui.add(egui::TextEdit::multiline(&mut draft.text).hint_text(if reply { "Write a reply" } else { "Leave a comment" }).desired_rows(3).desired_width(f32::INFINITY));
        if v.focus_composer {
            edit.request_focus();
            v.focus_composer = false;
        }
        let ready = !draft.text.trim().is_empty() && !v.busy;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if reply {
                    if ui.add_enabled(ready, accent_button("Reply", pal)).clicked() {
                        acts.push(Action::EditPr(PrEdit::LineComment { commit: d.head_sha.clone(), draft: trimmed(&draft) }));
                    }
                } else {
                    let label = if v.pending.is_empty() { "Start a review" } else { "Add to review" };
                    if ui.add_enabled(ready, accent_button(label, pal)).on_hover_text("Kept with the review; sent when you finish it").clicked() {
                        v.pending.push(trimmed(&draft));
                        close = true;
                    }
                    if ui.add_enabled(ready, egui::Button::new("Add single comment").min_size(vec2(0.0, 32.0))).on_hover_text("Posted on GitHub right away").clicked() {
                        acts.push(Action::EditPr(PrEdit::LineComment { commit: d.head_sha.clone(), draft: trimmed(&draft) }));
                    }
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                if v.busy {
                    ui.add(egui::Spinner::new().size(14.0));
                }
            });
        });
    });
    if !close {
        v.composer = Some(draft);
    }
}

fn trimmed(draft: &LineDraft) -> LineDraft {
    LineDraft { text: draft.text.trim().to_string(), ..draft.clone() }
}

/// The exact text of the line a draft points at, for "Suggest a change". Read from the raw
/// patch: the parsed diff turns tabs into spaces, and a suggestion must keep them.
fn line_text(d: &PrDetail, draft: &LineDraft) -> Option<String> {
    let f = d.files.iter().find(|f| f.path == draft.path)?;
    crate::pr::patch_line(&f.patch, draft.side, draft.line)
}
