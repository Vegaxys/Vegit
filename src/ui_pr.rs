//! The pull request view: the central panel shows the pull request (title, description,
//! comments, commits, checks, files) and the right panel its people and labels. The
//! sidebar is hidden meanwhile. Every edit is one call to GitHub, then the view reloads.

use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, pos2, vec2};

use crate::app::{Action, RepoTab};
use crate::icons::{self, Icon};
use crate::pr::{CheckOutcome, PrCheck, PrCommit, PrDetail, PrEdit};
use crate::theme::Palette;
use crate::util::{accent_button, avatar, icon_button, markdown, quiet_icon_button, truncated};

const MERGE: [(&str, &str); 3] = [("merge", "Create a merge commit"), ("squash", "Squash and merge"), ("rebase", "Rebase and merge")];

fn state_chip(ui: &mut egui::Ui, d: &PrDetail, pal: &Palette) {
    let (text, color) = match (d.state.as_str(), d.draft) {
        ("merged", _) => ("Merged", Color32::from_rgb(137, 87, 229)),
        ("closed", _) => ("Closed", pal.removed),
        (_, true) => ("Draft", pal.muted),
        _ => ("Open", pal.added),
    };
    egui::Frame::new().fill(color).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(10, 3)).show(ui, |ui| {
        ui.label(RichText::new(text).color(Color32::WHITE).strong());
    });
}

fn person(ui: &mut egui::Ui, name: &str, pal: &Palette) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        avatar(ui.painter(), r.center(), 9.0, name, "");
        ui.label(RichText::new(name).color(pal.text2()));
    });
}

/// The central part: header, tabs and the page.
pub fn main(ui: &mut egui::Ui, tab: &mut RepoTab, pal: &Palette, acts: &mut Vec<Action>) {
    let Some(v) = tab.pr_view.as_mut() else { return };
    let noun = "pull request";
    ui.horizontal(|ui| {
        if ui.button("← Back").on_hover_text("Back to the history").clicked() {
            acts.push(Action::ClosePrView);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh").clicked() {
                acts.push(Action::RefreshPr);
            }
            if let Some(Ok(d)) = &v.detail {
                if ui.button("Open in the browser").clicked() {
                    acts.push(Action::OpenUrl(d.url.clone()));
                }
                // The way into the code review, always in reach.
                if v.page != 3 && ui.add(accent_button("Review changes", pal)).on_hover_text("Read the diff, comment on lines and approve or request changes").clicked() {
                    v.page = 3;
                }
            }
            if v.busy {
                ui.add(egui::Spinner::new().size(14.0));
            }
        });
    });
    let d = match &v.detail {
        None => return crate::ui_detail::loading(ui, "Reading the pull request…"),
        Some(Err(e)) => {
            ui.add_space(20.0);
            ui.label(RichText::new(e).color(pal.removed));
            return;
        }
        Some(Ok(d)) => std::sync::Arc::clone(d),
    };
    ui.add_space(6.0);

    // Title, editable in place.
    match v.title_edit.as_mut() {
        Some(t) => {
            let mut close = false;
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(t).font(egui::FontId::proportional(20.0)).desired_width(ui.available_width() - 150.0));
                if ui.add(accent_button("Save", pal)).clicked() {
                    acts.push(Action::EditPr(PrEdit::Title(t.trim().to_string())));
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if close {
                v.title_edit = None;
            }
        }
        None => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{}  #{}", d.title, d.number)).size(21.0).strong());
                if icon_button(ui, Icon::Edit, pal).on_hover_text("Edit the title").clicked() {
                    v.title_edit = Some(d.title.clone());
                }
            });
        }
    }
    ui.horizontal_wrapped(|ui| {
        state_chip(ui, &d, pal);
        ui.label(RichText::new(format!("{} wants to merge {} commit{} into", d.author, d.commits.len(), if d.commits.len() == 1 { "" } else { "s" })).color(pal.text2()));
        ui.label(RichText::new(&d.target).monospace().color(pal.accent));
        ui.label(RichText::new("from").color(pal.text2()));
        ui.label(RichText::new(&d.source).monospace().color(pal.accent));
        ui.label(RichText::new(format!("+{}", d.additions)).color(pal.added).strong());
        ui.label(RichText::new(format!("−{}", d.deletions)).color(pal.removed).strong());
        ui.label(RichText::new(format!("opened {}", d.created)).size(12.0).color(pal.muted));
    });
    ui.add_space(6.0);

    // Tabs: Overview / Commits / Checks / Files changed.
    ui.horizontal(|ui| {
        let threads = d.review_comments.iter().filter(|c| c.reply_to.is_none()).count();
        let files = if threads > 0 { format!("Files changed  {}  ·  {threads} thread{}", d.files.len(), if threads == 1 { "" } else { "s" }) } else { format!("Files changed  {}", d.files.len()) };
        let tabs = ["Overview".to_string(), format!("Commits  {}", d.commits.len()), format!("Checks  {}", d.checks.len()), files];
        for (i, t) in tabs.iter().enumerate() {
            if ui.selectable_label(v.page == i, RichText::new(t.as_str()).size(14.0)).clicked() {
                v.page = i;
            }
        }
    });
    ui.separator();
    // The review lays out its own file list and scrolling.
    if v.page == 3 {
        return crate::ui_pr_review::files_page(ui, v, &d, pal, acts);
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match v.page {
            1 => commits_page(ui, &d, pal, acts),
            2 => checks_page(ui, &d, pal, acts),
            _ => overview(ui, v, &d, pal, noun, acts),
        }
    });
}

fn overview(ui: &mut egui::Ui, v: &mut crate::pr::PrView, d: &PrDetail, pal: &Palette, noun: &str, acts: &mut Vec<Action>) {
    // Checks and merge status at a glance, then the merge button.
    crate::util::card(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (text, outcome) = checks_headline(d);
        ui.label(RichText::new(text).color(outcome_color(outcome, pal)).strong());
        let merge_text = match d.mergeable {
            Some(true) => ("This branch has no conflicts with the base branch".to_string(), pal.added),
            Some(false) => ("This branch has conflicts to resolve first".to_string(), pal.removed),
            None => ("GitHub is still checking for conflicts".to_string(), pal.muted),
        };
        ui.label(RichText::new(merge_text.0).color(merge_text.1));
        let approvals = d.reviews.iter().filter(|r| r.1 == "APPROVED").count();
        let changes = d.reviews.iter().filter(|r| r.1 == "CHANGES_REQUESTED").count();
        ui.label(RichText::new(format!("{approvals} approval{}, {changes} change request{}", if approvals == 1 { "" } else { "s" }, if changes == 1 { "" } else { "s" })).color(pal.text2()));
        if d.state == "open" {
            ui.horizontal(|ui| {
                let can = d.mergeable == Some(true) && !d.draft && !v.busy;
                if ui.add_enabled(can, accent_button(MERGE[v.merge_method].1, pal)).on_hover_text("Merges on GitHub; Fetch afterwards to see it here").clicked() {
                    acts.push(Action::EditPr(PrEdit::Merge(MERGE[v.merge_method].0.into())));
                }
                egui::ComboBox::from_id_salt("merge_method").width(26.0).selected_text("").show_ui(ui, |ui| {
                    crate::util::menu_pad(ui);
                    for (i, (_, label)) in MERGE.iter().enumerate() {
                        ui.selectable_value(&mut v.merge_method, i, *label);
                    }
                });
                if d.draft {
                    ui.label(RichText::new("A draft can't be merged: mark it ready for review first.").size(12.0).color(pal.muted));
                }
            });
        }
    });
    ui.add_space(8.0);

    // Description, editable in place.
    crate::util::card(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Description").strong());
            if v.body_edit.is_none() && icon_button(ui, Icon::Edit, pal).on_hover_text("Edit the description").clicked() {
                v.body_edit = Some(d.body.clone());
            }
        });
        match v.body_edit.as_mut() {
            Some(b) => {
                ui.add(egui::TextEdit::multiline(b).desired_rows(10).desired_width(f32::INFINITY));
                let mut close = false;
                ui.horizontal(|ui| {
                    if ui.add(accent_button("Save", pal)).clicked() {
                        acts.push(Action::EditPr(PrEdit::Body(b.clone())));
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                if close {
                    v.body_edit = None;
                }
            }
            None => {
                if d.body.trim().is_empty() {
                    ui.label(RichText::new("No description.").color(pal.muted));
                } else {
                    markdown(ui, &d.body);
                }
            }
        }
        // Co-authors of its commits (pushes made with an AI assistant often carry one).
        let co = d.coauthors();
        if !co.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Co-authored by {}", co.join(", "))).size(12.0).color(pal.text2()));
        }
    });
    ui.add_space(8.0);

    // Comments, then a box to add one.
    ui.label(RichText::new(format!("Comments  ({})", d.comments.len())).strong().size(15.0));
    for c in &d.comments {
        egui::Frame::new().stroke(Stroke::new(1.0, pal.border)).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                person(ui, &c.author, pal);
                ui.label(RichText::new(&c.when).size(11.5).color(pal.muted));
            });
            markdown(ui, &c.body);
        });
        ui.add_space(4.0);
    }
    ui.add(egui::TextEdit::multiline(&mut v.comment).hint_text("Leave a comment").desired_rows(4).desired_width(f32::INFINITY));
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(!v.comment.trim().is_empty() && !v.busy, accent_button("Comment", pal)).clicked() {
                acts.push(Action::EditPr(PrEdit::Comment(v.comment.trim().to_string())));
                v.comment.clear();
            }
            match d.state.as_str() {
                "open" => {
                    if ui.button(RichText::new(format!("Close {noun}")).color(pal.removed)).clicked() {
                        acts.push(Action::EditPr(PrEdit::Open(false)));
                    }
                }
                "closed" => {
                    if ui.button(format!("Reopen {noun}")).clicked() {
                        acts.push(Action::EditPr(PrEdit::Open(true)));
                    }
                }
                _ => {}
            }
        });
    });
}

/// The right panel: reviewers, assignees, labels, milestone, co-authors, participants.
pub fn side(ui: &mut egui::Ui, tab: &mut RepoTab, pal: &Palette, acts: &mut Vec<Action>) {
    let Some(v) = tab.pr_view.as_mut() else { return };
    let Some(Ok(d)) = v.detail.clone() else {
        ui.label(RichText::new("…").color(pal.muted));
        return;
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Review first: it is what most people open a pull request for.
        if d.state == "open" {
            let w = ui.available_width();
            let full = |b: egui::Button<'static>| b.min_size(egui::vec2(w, 32.0));
            if ui.add(full(accent_button("Review code and suggest changes", pal))).clicked() {
                v.page = 3;
            }
            let pending = v.pending.len();
            let submit = if pending == 0 { "Submit a review".to_string() } else { format!("Submit a review  ({pending} pending)") };
            if ui.add(full(egui::Button::new(submit).stroke(Stroke::new(1.0, pal.added)).corner_radius(CornerRadius::same(8)))).clicked() {
                v.page = 3;
                v.review_open = true;
            }
        }
        let heading = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(8.0);
            ui.label(RichText::new(t).strong().color(pal.text2()));
        };
        heading(ui, "Reviewers");
        for r in &d.reviewers {
            ui.horizontal(|ui| {
                person(ui, r, pal);
                ui.label(RichText::new("pending").size(11.0).color(pal.warn));
                if quiet_icon_button(ui, Icon::Close, pal).on_hover_text("Remove").clicked() {
                    acts.push(Action::EditPr(PrEdit::RemoveReviewer(r.clone())));
                }
            });
        }
        for (r, state) in &d.reviews {
            let (t, c) = match state.as_str() {
                "APPROVED" => ("approved", pal.added),
                "CHANGES_REQUESTED" => ("changes requested", pal.removed),
                _ => ("commented", pal.muted),
            };
            ui.horizontal(|ui| {
                person(ui, r, pal);
                ui.label(RichText::new(t).size(11.0).color(c));
            });
        }
        add_login(ui, &mut v.reviewer_add, "Request a review (login)", pal, |login| acts.push(Action::EditPr(PrEdit::AddReviewer(login))));

        heading(ui, "Assignees");
        if d.assignees.is_empty() {
            ui.label(RichText::new("No one").color(pal.muted));
        }
        for a in &d.assignees {
            ui.horizontal(|ui| {
                person(ui, a, pal);
                if quiet_icon_button(ui, Icon::Close, pal).on_hover_text("Unassign").clicked() {
                    acts.push(Action::EditPr(PrEdit::RemoveAssignee(a.clone())));
                }
            });
        }
        add_login(ui, &mut v.assignee_add, "Assign (login)", pal, |login| acts.push(Action::EditPr(PrEdit::AddAssignee(login))));

        heading(ui, "Labels");
        match v.labels_edit.as_mut() {
            Some(l) => {
                ui.add(egui::TextEdit::singleline(l).hint_text("bug, ui, 4.4.0").desired_width(f32::INFINITY));
                let mut close = false;
                ui.horizontal(|ui| {
                    if ui.add(accent_button("Save", pal)).clicked() {
                        let labels = l.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                        acts.push(Action::EditPr(PrEdit::Labels(labels)));
                        close = true;
                    } else if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                if close {
                    v.labels_edit = None;
                }
            }
            None => {
                ui.horizontal_wrapped(|ui| {
                    if d.labels.is_empty() {
                        ui.label(RichText::new("None yet").color(pal.muted));
                    }
                    for l in &d.labels {
                        egui::Frame::new().fill(pal.accent.gamma_multiply(0.25)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                            ui.label(RichText::new(l).size(12.0));
                        });
                    }
                    if icon_button(ui, Icon::Edit, pal).on_hover_text("Edit the labels").clicked() {
                        v.labels_edit = Some(d.labels.join(", "));
                    }
                });
            }
        }

        heading(ui, "Milestone");
        ui.label(RichText::new(d.milestone.clone().unwrap_or_else(|| "No milestone".into())).color(pal.text2()));

        let co = d.coauthors();
        if !co.is_empty() {
            heading(ui, "Co-authors");
            for c in &co {
                person(ui, c.split(" <").next().unwrap_or(c), pal);
            }
        }

        let people = d.participants();
        heading(ui, &format!("{} participant{}", people.len(), if people.len() == 1 { "" } else { "s" }));
        if !people.is_empty() {
            let faces: Vec<(&str, &str)> = people.iter().map(|p| (p.as_str(), "")).collect();
            let shown = faces.len().min(6);
            let (r, resp) = ui.allocate_exact_size(egui::vec2(24.0 + 12.0 * crate::util::STACK_STEP * (shown - 1) as f32 + 4.0, 28.0), egui::Sense::hover());
            crate::util::avatar_stack(ui.painter(), pos2(r.left() + 2.0, r.center().y), 12.0, &faces, 6, pal.side, pal);
            resp.on_hover_text(people.join("\n"));
        }

        ui.add_space(10.0);
        ui.separator();
        if d.state == "open" {
            let (text, draft) = if d.draft { ("Ready for review", false) } else { ("Convert to draft", true) };
            if ui.button(text).clicked() {
                acts.push(Action::EditPr(PrEdit::Draft(draft, d.node_id.clone())));
            }
            if ui.button(RichText::new("Close pull request").color(pal.removed)).clicked() {
                acts.push(Action::EditPr(PrEdit::Open(false)));
            }
        }
        if ui.button("Copy link").clicked() {
            acts.push(Action::Copy(d.url.clone()));
        }
    });
}

fn add_login(ui: &mut egui::Ui, text: &mut String, hint: &str, pal: &Palette, mut add: impl FnMut(String)) {
    // Laid out right to left so the field takes exactly what the "+" leaves. Guessing the
    // button's width instead ("available - 40") overflowed by a pixel or two, and the
    // resizable panel grew by that much on every repaint, i.e. whenever the mouse moved.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let plus = icon_button(ui, Icon::Plus, pal).on_hover_text("Add").clicked();
            // Same height as the button beside it.
            let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).min_size(vec2(0.0, 28.0)).desired_width(ui.available_width()));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (plus || enter) && !text.trim().is_empty() {
                add(text.trim().trim_start_matches('@').to_string());
                text.clear();
            }
        });
    });
}

// ---------------------------------------------------------------------------------------
// Commits: the pull request's branch drawn as a lane beside its base branch.
// ---------------------------------------------------------------------------------------

/// Left of the content: the base branch's lane, then the pull request's.
const MAIN_X: f32 = 18.0;
const BRANCH_X: f32 = 44.0;
const GUTTER: f32 = 68.0;
const COMMIT_H: f32 = 56.0;

/// Points along a cubic curve from `a` to `b` that leaves and arrives vertically.
fn lane_curve(a: Pos2, b: Pos2) -> Vec<Pos2> {
    let (c1, c2) = (pos2(a.x, (a.y + b.y) / 2.0), pos2(b.x, (a.y + b.y) / 2.0));
    (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            let p = a.to_vec2() * (u * u * u) + c1.to_vec2() * (3.0 * u * u * t) + c2.to_vec2() * (3.0 * u * t * t) + b.to_vec2() * (t * t * t);
            p.to_pos2()
        })
        .collect()
}

/// Points along a curve that leaves the lane at `from` going up and arrives level at `to`.
fn merge_edge(from: Pos2, to: Pos2) -> Vec<Pos2> {
    let corner = pos2(from.x, to.y);
    (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            (from.to_vec2() * (u * u) + corner.to_vec2() * (2.0 * u * t) + to.to_vec2() * (t * t)).to_pos2()
        })
        .collect()
}

/// A branch name in a tinted pill; returns its width.
fn branch_pill(ui: &egui::Ui, left: Pos2, name: &str, color: Color32) -> f32 {
    let g = ui.painter().layout_no_wrap(name.to_string(), FontId::monospace(12.0), color);
    let r = Rect::from_min_size(pos2(left.x, left.y - 11.0), vec2(g.size().x + 26.0, 22.0));
    ui.painter().rect_filled(r, CornerRadius::same(11), color.gamma_multiply(0.16));
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 11.0, r.center().y), vec2(12.0, 12.0)), Icon::Branch, color);
    ui.painter().galley(pos2(r.left() + 19.0, r.center().y - g.size().y / 2.0), g, color);
    r.width()
}

/// "Commits": newest first, grouped by day, on a lane that forks from the base branch at
/// the bottom and merges back into it at the top, the way the history graph draws it.
fn commits_page(ui: &mut egui::Ui, d: &PrDetail, pal: &Palette, acts: &mut Vec<Action>) {
    if d.commits.is_empty() {
        ui.label(RichText::new("No commits, or GitHub hasn't listed them yet.").color(pal.muted));
        return;
    }
    // Rows touch, so the lanes run unbroken from one to the next.
    ui.spacing_mut().item_spacing.y = 0.0;
    let lane = Stroke::new(2.0, pal.accent);
    let base = Stroke::new(2.0, pal.muted.gamma_multiply(0.6));
    let w = ui.available_width();

    // Top: where the branch goes once merged.
    let (top, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
    let (mx, bx) = (top.left() + MAIN_X, top.left() + BRANCH_X);
    ui.painter().vline(mx, top.y_range(), base);
    let into = lane_curve(pos2(bx, top.bottom()), pos2(mx, top.center().y));
    ui.painter().extend(Shape::dashed_line(&into, lane, 4.0, 3.0));
    ui.painter().circle(pos2(mx, top.center().y), 5.0, pal.panel, Stroke::new(2.0, pal.muted));
    let mut x = top.left() + GUTTER;
    let y = top.center().y;
    let label = |ui: &egui::Ui, x: f32, text: &str, color: Color32| {
        let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.0), color);
        let gw = g.size().x;
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, color);
        gw
    };
    let verb = match d.state.as_str() {
        "merged" => "Merged into",
        "closed" => "Was to merge into",
        _ => "Merges into",
    };
    x += label(ui, x, verb, pal.text2()) + 8.0;
    x += branch_pill(ui, pos2(x, y), &d.target, pal.muted) + 10.0;
    let n = d.commits.len();
    label(ui, x, &format!("{n} commit{}  ·  +{}  −{}", if n == 1 { "" } else { "s" }, d.additions, d.deletions), pal.muted);

    let mut day_shown: Option<String> = None;
    for c in d.commits.iter().rev() {
        let day = (c.when > 0).then(|| Local.timestamp_opt(c.when, 0).single().map(|t| t.format("%A %d %B %Y").to_string())).flatten();
        if day.is_some() && day != day_shown {
            let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
            ui.painter().vline(r.left() + MAIN_X, r.y_range(), base);
            ui.painter().vline(r.left() + BRANCH_X, r.y_range(), lane);
            let text = format!("Commits on {}", day.as_deref().unwrap_or_default());
            ui.painter().text(pos2(r.left() + GUTTER, r.center().y + 2.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), pal.muted);
            day_shown = day;
        }
        commit_row(ui, d, c, w, pal, acts);
    }

    // Bottom: the fork from the base branch.
    let (end, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
    let (mx, bx) = (end.left() + MAIN_X, end.left() + BRANCH_X);
    ui.painter().vline(mx, end.y_range(), base);
    ui.painter().add(Shape::line(lane_curve(pos2(bx, end.top()), pos2(mx, end.center().y)), lane));
    ui.painter().circle_filled(pos2(mx, end.center().y), 5.0, pal.muted);
    let y = end.center().y;
    let mut x = end.left() + GUTTER;
    let g = ui.painter().layout_no_wrap("Branched from".to_string(), FontId::proportional(13.0), pal.text2());
    let gw = g.size().x;
    ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, pal.text2());
    x += gw + 8.0;
    branch_pill(ui, pos2(x, y), &d.target, pal.muted);
    // The base branch goes on below the fork: its lane runs to the bottom of the page.
    let (rest, _) = ui.allocate_exact_size(vec2(w, ui.available_height().max(24.0)), Sense::hover());
    ui.painter().vline(mx, rest.y_range(), base);
}

/// One commit: its dot on the lane, summary, author and age, and its short SHA to copy.
fn commit_row(ui: &mut egui::Ui, d: &PrDetail, c: &PrCommit, w: f32, pal: &Palette, acts: &mut Vec<Action>) {
    let (r, resp) = ui.allocate_exact_size(vec2(w, COMMIT_H), Sense::click());
    let (mx, bx, y) = (r.left() + MAIN_X, r.left() + BRANCH_X, r.center().y);
    let p = ui.painter();
    let content = Rect::from_min_max(pos2(r.left() + GUTTER - 10.0, r.top() + 3.0), pos2(r.right(), r.bottom() - 3.0));
    if resp.hovered() {
        p.rect_filled(content, CornerRadius::same(8), pal.hover);
    }
    p.vline(mx, r.y_range(), Stroke::new(2.0, pal.muted.gamma_multiply(0.6)));
    p.vline(bx, r.y_range(), Stroke::new(2.0, pal.accent));
    // A merge brings the base branch in: an edge leaves its lane below the row (older
    // history) and bends into the ring, the way the history graph draws a second parent.
    if c.merge {
        p.add(Shape::line(merge_edge(pos2(mx, r.bottom()), pos2(bx - 6.0, y)), Stroke::new(2.0, pal.muted.gamma_multiply(0.6))));
    }
    // A merge brought into the branch is a ring, like in the history graph.
    if c.merge {
        p.circle(pos2(bx, y), 6.0, pal.panel, Stroke::new(2.5, pal.accent));
    } else {
        p.circle(pos2(bx, y), 6.5, pal.accent, Stroke::new(2.5, pal.panel));
    }

    // Right end: the short SHA, a click copies the full one.
    let sha = crate::git::short(&c.sha);
    let g = p.layout_no_wrap(sha.to_string(), FontId::monospace(12.0), pal.text2());
    let pill = Rect::from_min_size(pos2(r.right() - g.size().x - 38.0, y - 13.0), vec2(g.size().x + 30.0, 26.0));
    let pill_resp = ui.interact(pill, resp.id.with("sha"), Sense::click()).on_hover_text("Copy the full SHA");
    let p = ui.painter();
    p.rect(pill, CornerRadius::same(6), if pill_resp.hovered() { pal.selected } else { pal.card }, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    p.galley(pos2(pill.left() + 9.0, y - g.size().y / 2.0), g, pal.text2());
    icons::paint(p, Rect::from_center_size(pos2(pill.right() - 12.0, y), vec2(13.0, 13.0)), Icon::Copy, pal.muted);
    if pill_resp.clicked() {
        acts.push(Action::Copy(c.sha.clone()));
    }

    let x = r.left() + GUTTER;
    let text_w = pill.left() - 16.0 - x;
    let summary = truncated(ui, &c.summary, FontId::proportional(14.0), pal.text, text_w);
    p.galley(pos2(x, y - 3.0 - summary.size().y), summary, pal.text);
    let line2 = y + 11.0;
    let mut people = vec![(c.author.as_str(), "")];
    people.extend(c.coauthors.iter().map(|a| crate::util::person(a)));
    let bg = if resp.hovered() { pal.hover } else { pal.panel };
    let faces = crate::util::avatar_stack(p, pos2(x, line2), 8.0, &people, 4, bg, pal) + 6.0;
    let mut meta = c.author.clone();
    if c.when > 0 {
        meta.push_str(&format!("  ·  {}", crate::util::rel_time(c.when)));
    }
    if !c.coauthors.is_empty() {
        let names: Vec<&str> = c.coauthors.iter().map(|a| a.split(" <").next().unwrap_or(a)).collect();
        meta.push_str(&format!("  ·  with {}", names.join(", ")));
    }
    if c.merge {
        meta.push_str("  ·  merge");
    }
    let meta = truncated(ui, &meta, FontId::proportional(12.0), pal.text2(), text_w - faces);
    p.galley(pos2(x + faces, line2 - meta.size().y / 2.0), meta, pal.text2());

    if resp.on_hover_text("Open this commit on GitHub").clicked() && !pill_resp.clicked() {
        acts.push(Action::OpenUrl(format!("{}/commits/{}", d.url, c.sha)));
    }
}

// ---------------------------------------------------------------------------------------
// Checks: an overall verdict with its proportions, then each check with its outcome.
// ---------------------------------------------------------------------------------------

fn outcome_color(o: CheckOutcome, pal: &Palette) -> Color32 {
    match o {
        CheckOutcome::Failed => pal.removed,
        CheckOutcome::Running => pal.warn,
        CheckOutcome::Passed => pal.added,
        CheckOutcome::Skipped => pal.muted,
    }
}

/// The sentence that sums the checks up, and the outcome it reads as.
fn checks_headline(d: &PrDetail) -> (String, CheckOutcome) {
    let [failed, running, passed, _] = d.check_counts();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    if d.checks.is_empty() {
        ("No checks".into(), CheckOutcome::Skipped)
    } else if failed > 0 {
        (format!("{failed} check{} failing", s(failed)), CheckOutcome::Failed)
    } else if running > 0 {
        (format!("{running} check{} still running", s(running)), CheckOutcome::Running)
    } else if passed > 0 {
        ("All checks have passed".into(), CheckOutcome::Passed)
    } else {
        ("Every check was skipped".into(), CheckOutcome::Skipped)
    }
}

/// A round mark: the outcome's icon on a soft disc of its colour.
fn outcome_mark(p: &egui::Painter, c: Pos2, radius: f32, o: CheckOutcome, pal: &Palette) {
    let color = outcome_color(o, pal);
    p.circle_filled(c, radius, color.gamma_multiply(0.18));
    let icon = match o {
        CheckOutcome::Failed => Icon::Close,
        CheckOutcome::Running => Icon::Refresh,
        CheckOutcome::Passed => Icon::Check,
        CheckOutcome::Skipped => Icon::MoreHorizontal,
    };
    icons::paint(p, Rect::from_center_size(c, vec2(radius * 1.1, radius * 1.1)), icon, color);
}

/// "1m 32s", "45s", "1h 05m".
fn duration(s: i64) -> String {
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

fn checks_page(ui: &mut egui::Ui, d: &PrDetail, pal: &Palette, acts: &mut Vec<Action>) {
    ui.add_space(6.0);
    let (headline, overall) = checks_headline(d);
    let counts = d.check_counts();
    crate::util::card(pal).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            outcome_mark(ui.painter(), r.center(), 22.0, overall, pal);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.add_space(3.0);
                ui.label(RichText::new(headline).size(16.0).strong().color(outcome_color(overall, pal)));
                let names = ["failing", "running", "passed", "skipped"];
                let mut parts: Vec<String> = counts.iter().zip(names).filter(|(n, _)| **n > 0).map(|(n, name)| format!("{n} {name}")).collect();
                if !d.head_sha.is_empty() {
                    parts.push(format!("on {}", crate::git::short(&d.head_sha)));
                }
                ui.label(RichText::new(parts.join("  ·  ")).size(12.5).color(pal.text2()));
            });
        });
        if !d.checks.is_empty() {
            ui.add_space(10.0);
            // One bar split by outcome, so the share of failures reads at a glance.
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            let total = d.checks.len() as f32;
            let mut x = bar.left();
            let p = ui.painter().with_clip_rect(bar);
            p.rect_filled(bar, CornerRadius::same(3), pal.panel);
            for (i, n) in counts.iter().enumerate().filter(|(_, n)| **n > 0) {
                let o = [CheckOutcome::Failed, CheckOutcome::Running, CheckOutcome::Passed, CheckOutcome::Skipped][i];
                let seg = Rect::from_min_size(pos2(x, bar.top()), vec2(bar.width() * *n as f32 / total, bar.height()));
                p.rect_filled(seg.shrink2(vec2(1.0, 0.0)), CornerRadius::same(3), outcome_color(o, pal));
                x = seg.right();
            }
        }
    });
    if d.checks.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("No checks ran on the last commit.").color(pal.muted));
        return;
    }
    ui.add_space(10.0);
    let mut order: Vec<&PrCheck> = d.checks.iter().collect();
    order.sort_by(|a, b| a.outcome().cmp(&b.outcome()).then_with(|| a.name.cmp(&b.name)));
    egui::Frame::new().fill(pal.card).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(4, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, c) in order.into_iter().enumerate() {
            if i > 0 {
                let y = ui.cursor().top();
                ui.painter().hline(ui.max_rect().x_range().shrink(10.0), y, Stroke::new(1.0, pal.border));
            }
            check_row(ui, c, pal, acts);
        }
    });
}

/// One check: outcome, name and what ran it, its summary, how long it took and its page.
fn check_row(ui: &mut egui::Ui, c: &PrCheck, pal: &Palette, acts: &mut Vec<Action>) {
    let sense = if c.url.is_empty() { Sense::hover() } else { Sense::click() };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), sense);
    let hovered = resp.hovered() && !c.url.is_empty();
    let p = ui.painter();
    if hovered {
        p.rect_filled(r.shrink(2.0), CornerRadius::same(6), pal.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let y = r.center().y;
    let o = c.outcome();
    outcome_mark(p, pos2(r.left() + 24.0, y), 13.0, o, pal);

    // Right end: "Details ↗", then the duration.
    let mut right = r.right() - 14.0;
    if !c.url.is_empty() {
        let color = if hovered { pal.accent_ink } else { pal.text2() };
        icons::paint(p, Rect::from_center_size(pos2(right - 7.0, y), vec2(14.0, 14.0)), Icon::ExternalLink, color);
        let g = p.layout_no_wrap("Details".into(), FontId::proportional(12.5), color);
        right -= 20.0 + g.size().x;
        p.galley(pos2(right, y - g.size().y / 2.0), g, color);
        right -= 18.0;
    }
    let status = match (o, c.seconds) {
        (CheckOutcome::Running, _) => Some(c.state.replace('_', " ")),
        (_, Some(s)) => Some(duration(s)),
        _ => None,
    };
    if let Some(t) = status {
        let color = if o == CheckOutcome::Running { pal.warn } else { pal.muted };
        let g = p.layout_no_wrap(t, FontId::proportional(12.0), color);
        right -= g.size().x;
        p.galley(pos2(right, y - g.size().y / 2.0), g, color);
        right -= 16.0;
    }

    let x = r.left() + 48.0;
    let name = truncated(ui, &c.name, FontId::proportional(13.5), pal.text, right - x);
    let sub: Vec<&str> = [c.app.as_str(), c.summary.as_str()].into_iter().filter(|t| !t.is_empty()).collect();
    if sub.is_empty() {
        p.galley(pos2(x, y - name.size().y / 2.0), name, pal.text);
    } else {
        p.galley(pos2(x, y - 1.0 - name.size().y), name, pal.text);
        let sub = truncated(ui, &sub.join("  ·  "), FontId::proportional(12.0), pal.muted, right - x);
        p.galley(pos2(x, y + 2.0), sub, pal.muted);
    }
    if resp.on_hover_text(if c.url.is_empty() { "" } else { "Open its page (logs) in the browser" }).clicked() && !c.url.is_empty() {
        acts.push(Action::OpenUrl(c.url.clone()));
    }
}
