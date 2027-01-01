//! Window layout in "bento" style: every area is its own rounded tile on a dark canvas.
//! Tab strip on top, a row of header tiles (repository, actions, sync, changes, search),
//! then the branches, history and details tiles; plus home screen, dialogs and toasts.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use eframe::egui::{self, Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, pos2, vec2};

use crate::access;
use crate::app::{AccessForm, Action, Dialog, GithubRepos, PrForm, PullMode, Settings, ToastKind, VegitApp, dirs_home, save_screenshot};
use crate::forge::{Forge, HostedRepo};
use crate::git::{self, FileState, RefKind};
use crate::icons::{self, Icon};
use crate::theme::{self, LaneMode, Palette, ThemeChoice};
use crate::update::{self, UpdateCheck};
use crate::util::{accent_button, card, fill_pane, icon_label};
use crate::{ui_detail, ui_graph, ui_side};

/// Frames drawn before the `--screenshot` picture is taken.
const SCREENSHOT_FRAME: u32 = 120;
/// macOS draws its own window frame and traffic lights; elsewhere the app draws them.
const NATIVE_FRAME: bool = cfg!(target_os = "macos");
/// Height of the ribbon's button row; the group labels sit under it (Vemark: 52 + 20).
const RIBBON_ROW_H: f32 = 52.0;
/// Narrowest the ribbon's search group gets (field, refresh, mode and separator) before the
/// tool buttons give up their labels to make room.
const FIND_MIN_W: f32 = 210.0;

impl eframe::App for VegitApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.ensure_theme(&ctx);
        self.pump_jobs(&ctx);
        let pal = self.palette();
        // Before any widget reads the input: a running change locks the window.
        let blocking = self.blocking();
        self.overlay.begin_frame(&ctx, blocking);

        if ui.input(|i| i.key_pressed(egui::Key::F5)) {
            self.actions.push(Action::Refresh);
        }
        // Ctrl+Z / Ctrl+Y (and Ctrl+Shift+Z), unless a text field or a dialog has the keys.
        if self.dialog.is_none() && !ctx.egui_wants_keyboard_input() {
            let (z, y, shift) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::Z), i.modifiers.command && i.key_pressed(egui::Key::Y), i.modifiers.shift));
            if z && !shift {
                self.actions.push(Action::UndoLast);
            } else if y || (z && shift) {
                self.actions.push(Action::Redo);
            }
        }
        let window = ui.max_rect();
        if self.dialog.is_none() && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            open_folder_dialog(&mut self.actions);
        }
        let home = self.show_home || self.tabs.is_empty();
        ctx.layer_painter(egui::LayerId::background()).rect_filled(window, CornerRadius::ZERO, pal.canvas);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !maximized && !NATIVE_FRAME {
            resize_edges(&ctx, window);
        }

        egui::Panel::top("tabs")
            .frame(egui::Frame::new().fill(Color32::TRANSPARENT).inner_margin(egui::Margin { left: 10, right: 6, top: (TITLE_H - TAB_H) as i8, bottom: 0 }))
            .show_separator_line(false)
            .show(ui, |ui| self.tab_strip(ui, &pal));

        if home {
            self.home_status_bar(ui, &pal);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(pal.panel))
                .show(ui, |ui| self.home(ui, &pal));
        } else {
            self.repo_view(ui, &pal);
        }

        self.dialogs(&ctx, &pal);
        self.toasts_ui(&ctx, &pal);
        // A .patch file dropped on the window opens its preview.
        self.dropped_files(&ctx);
        // Branch drag and drop: the dragged name follows the pointer; after a drop, its menu.
        crate::ui_quick::drag_ghost(&ctx, &pal);
        if let Some(menu) = self.drop_menu.clone() {
            let local = self.tabs.get(self.active).is_some_and(|t| t.snap.refs.iter().any(|r| r.kind == RefKind::Local && r.name == menu.source));
            let mut acts = Vec::new();
            crate::ui_quick::drop_menu(&ctx, &menu, local, &pal, &mut acts);
            self.actions.extend(acts);
        }
        if !maximized && !NATIVE_FRAME {
            // Without the system frame, a thin theme-coloured outline marks the window edge.
            ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("window_outline")))
                .rect_stroke(window, CornerRadius::ZERO, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
        }
        // Last, over everything else but the title bar.
        let content = Rect::from_min_max(pos2(window.left(), window.top() + TITLE_H), window.max);
        self.overlay.paint(&ctx, content, &pal);
        self.handle(&ctx);
        self.screenshot_tick(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.screenshot.is_none() {
            self.save_settings(storage);
        }
    }
}

impl VegitApp {
    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(job) = self.screenshot.as_mut() else { return };
        job.frame += 1;
        if job.done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if job.frame >= SCREENSHOT_FRAME && !job.requested {
            job.requested = true;
            let path = job.path.clone();
            let done = job.done.clone();
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |image| {
                save_screenshot(&image, &path, &done);
                ctx2.request_repaint();
            });
        }
        // Safety net: never hang if the renderer can't deliver a picture.
        if job.frame > SCREENSHOT_FRAME + 600 {
            eprintln!("Screenshot was not delivered; exiting");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    fn tab_strip(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        // The tab strip doubles as the title bar: drag it to move the window, double-click
        // to maximize. Registered first so tabs and buttons on top of it still get clicks.
        let bar = Rect::from_min_size(ui.max_rect().min - vec2(10.0, TITLE_H - TAB_H), vec2(ui.max_rect().width() + 16.0, TITLE_H));
        let drag = ui.interact(bar, ui.scope_id().with("title_bar"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if NATIVE_FRAME {
                // Room for the traffic lights, like other macOS apps with tabs in the title bar.
                // In full screen they are hidden, so the tabs start at the edge.
                let fullscreen = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                ui.add_space(if fullscreen { 4.0 } else { 70.0 });
            } else {
                let (r, _) = ui.allocate_exact_size(vec2(28.0, TAB_H), Sense::hover());
                icons::paint_logo(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)));
                ui.add_space(6.0);
                let (lr, _) = ui.allocate_exact_size(vec2(44.0, TAB_H), Sense::hover());
                ui.painter().text(lr.left_center(), egui::Align2::LEFT_CENTER, "Vegit", egui::FontId::proportional(13.5), pal.text);
                ui.add_space(14.0);
            }

            // Tabs: the active one is filled with the ribbon colour and opens into the ribbon
            // right under it (Vemark title bar); the others are quiet labels on the chrome.
            // They share what the buttons on the right leave (measured on the last frame), so
            // a long row of tabs narrows instead of sliding under them.
            let locked = self.overlay.locked();
            self.active_tab_rect = None;
            let name_font = egui::FontId::proportional(13.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let right_id = ui.scope_id().with("title_right_w");
            let right_w: f32 = ui.data(|d| d.get_temp(right_id)).unwrap_or(420.0);
            let room = ui.available_width() - right_w - PLUS_W - 16.0 - self.tabs.len() as f32 * 2.0;
            let natural: Vec<f32> = self
                .tabs
                .iter()
                .map(|t| TAB_CHROME_W + ui.painter().layout_no_wrap(t.name.clone(), name_font.clone(), pal.text).size().x.min(220.0))
                .collect();
            let widths = fit_widths(&natural, room, MIN_TAB_W);
            for (i, &w) in widths.iter().enumerate() {
                let active = i == self.active && !self.show_home;
                let name = self.tabs[i].name.clone();
                let (r, resp) = ui.allocate_exact_size(vec2(w, TAB_H), Sense::click());
                let resp = if locked { resp.on_hover_text(&name) } else { resp };
                if active {
                    ui.painter().rect_filled(r, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, pal.ribbon);
                    self.active_tab_rect = Some(r);
                } else if resp.hovered() && !locked {
                    ui.painter().rect_filled(r.shrink2(vec2(0.0, 3.0)), CornerRadius::same(6), pal.hover);
                }
                let text_col = if active { pal.text } else { pal.text2() };
                // Narrowed tabs drop the name first, then the close cross (middle click
                // still closes them).
                let with_close = w >= 46.0;
                let text_w = w - TAB_CHROME_W;
                let icon_x = if text_w < 12.0 && !with_close { r.center().x } else { r.left() + 12.0 + 8.0 };
                icons::paint(ui.painter(), Rect::from_center_size(pos2(icon_x, r.center().y), vec2(16.0, 16.0)), Icon::Folder, text_col);
                if text_w >= 12.0 {
                    let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), name_font.clone(), text_col);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
                    let g = ui.painter().layout_job(job);
                    let ty = r.center().y - g.size().y / 2.0;
                    ui.painter().galley(pos2(r.left() + 36.0, ty), g, text_col);
                }
                let mut close_clicked = false;
                if with_close {
                    let close = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(20.0, 20.0));
                    let cr = ui.interact(close, ui.scope_id().with(("close_tab", i)), Sense::click());
                    let hot = cr.hovered() && !locked;
                    if hot {
                        ui.painter().rect_filled(close, CornerRadius::same(4), pal.hover);
                    }
                    let c = close.center();
                    let xs = Stroke::new(1.3, if hot { pal.text } else { pal.muted });
                    ui.painter().line_segment([c - vec2(4.0, 4.0), c + vec2(4.0, 4.0)], xs);
                    ui.painter().line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], xs);
                    close_clicked = cr.on_hover_text("Close tab").clicked();
                }
                if locked {
                    continue;
                }
                if close_clicked || resp.middle_clicked() {
                    self.actions.push(Action::CloseTab(i));
                } else if resp.on_hover_text(name).clicked() {
                    self.actions.push(Action::SwitchTab(i));
                }
            }
            // "+" opens the home screen (open, clone or create).
            let (pr, presp) = ui.allocate_exact_size(vec2(PLUS_W, TAB_H), Sense::click());
            let plus = Rect::from_center_size(pr.center(), vec2(26.0, 26.0));
            if (presp.hovered() && !locked) || self.show_home {
                ui.painter().rect_filled(plus, CornerRadius::same(6), if self.show_home { pal.selected } else { pal.hover });
            }
            let c = plus.center();
            let ps = Stroke::new(1.5, pal.text2());
            ui.painter().line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], ps);
            ui.painter().line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], ps);
            if presp.on_hover_text("Open, clone or create a repository").clicked() && !locked {
                self.actions.push(Action::ShowHome);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if !NATIVE_FRAME {
                    // Title bar buttons are frameless on the chrome, like Vemark's.
                    let w = &mut ui.visuals_mut().widgets;
                    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    w.inactive.bg_stroke = Stroke::NONE;
                    w.hovered.bg_stroke = Stroke::NONE;
                    // The window buttons stay live under the loading overlay; the rest waits.
                    window_buttons(ui, pal);
                    ui.add_space(6.0);
                }
                ui.add_enabled_ui(!locked, |ui| {
                    let access_btn = egui::Button::image_and_text(icons::image(ui.ctx(), Icon::Key, 16.0, pal.text), "Access").corner_radius(CornerRadius::same(8));
                    if ui.add(access_btn).on_hover_text("Sign in to reach private repositories").clicked() {
                        self.actions.push(Action::Dialog(Dialog::Access(AccessForm { host: "github.com".into(), ..Default::default() })));
                    }
                    if icons::icon_button(ui, Icon::Settings, pal.text2(), Color32::TRANSPARENT, pal.hover).on_hover_text("Settings").clicked() {
                        self.actions.push(Action::Dialog(Dialog::Settings));
                    }
                    self.theme_menu(ui, pal);
                });
                if self.working_quietly() && !locked {
                    let what: Vec<&str> = self.busy.iter().filter(|b| !b.blocks).map(|b| b.label.as_str()).collect();
                    let tip = if what.is_empty() { "Reading the repository".to_string() } else { what.join(", ") };
                    ui.add(egui::Spinner::new().size(14.0).color(pal.muted)).on_hover_text(tip);
                }
                let used = ui.min_rect().width();
                ui.data_mut(|d| d.insert_temp(right_id, used));
            });
        });
    }

    fn theme_menu(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let current = self.settings.theme;
        ui.menu_image_text_button(icons::image(ui.ctx(), Icon::Palette, 16.0, pal.text), current.label(), |ui| {
            crate::util::menu_pad(ui);
            ui.set_min_width(330.0);
            // Whole rows are clickable, not just the name.
            for (title, list) in [("Vemark", &ThemeChoice::BASE[..]), ("More themes", &ThemeChoice::EXTRA[..])] {
                crate::util::section_title(ui, title, pal);
                for &t in list {
                    if preset_row(ui, t, t == current, pal).clicked() {
                        self.actions.push(Action::SetTheme(t));
                        ui.close();
                    }
                }
                ui.add_space(4.0);
            }
            ui.separator();
            if ui.button("All appearance settings…").clicked() {
                self.actions.push(Action::Dialog(Dialog::Settings));
                ui.close();
            }
        });
    }

    fn repo_view(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let mut acts = std::mem::take(&mut self.actions);
        let busy = !self.busy.is_empty();
        let active = self.active;
        let tree = self.settings.tree_view;
        let diff_mode = self.settings.diff_mode;
        let show_desc = self.settings.show_descriptions;
        let sort_by_status = self.settings.sort_by_status;
        let columns = &mut self.settings.columns;
        let columns_visible = &mut self.settings.columns_visible;
        let compact_graph = &mut self.settings.compact_graph;
        let tab = &mut self.tabs[active];

        egui::Panel::top("header")
            .frame(egui::Frame::new().fill(pal.ribbon).inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 0 }))
            .show_separator_line(true)
            .show(ui, |ui| {
                // The ribbon: labelled groups of tool buttons, then sync, changes and search.
                // When the labelled buttons would push the search off the window, they drop
                // their labels. The width they need is measured while they show them.
                ui.set_width(ui.available_width());
                let ribbon_w = ui.available_width();
                let full_w_id = ui.scope_id().with("ribbon_full_width");
                let full_w: f32 = ui.data(|d| d.get_temp(full_w_id)).unwrap_or(0.0);
                let compact = ribbon_w < full_w;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let left0 = ui.cursor().left();
                    ribbon_group(ui, pal, "Repository", |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // The repository's name opens its menu (folders, history, maintenance).
                        let name = ui.add(egui::Label::new(RichText::new(&tab.name).size(15.0).strong()).sense(Sense::click())).on_hover_text("Repository menu");
                        egui::Popup::menu(&name).show(|ui| crate::ui_extra::repo_menu(ui, tab, &mut acts));
                        let branch = tab.snap.head_branch.clone().unwrap_or_else(|| {
                            tab.snap.head_sha.as_deref().map_or("no commits".into(), |h| format!("detached {}", git::short(h)))
                        });
                        let locals: Vec<String> = tab.snap.refs.iter().filter(|r| r.kind == RefKind::Local).map(|r| r.name.clone()).collect();
                        let branch_icon = icons::image(ui.ctx(), Icon::Branch, 15.0, pal.accent_ink);
                        // A long branch name is cut from the front: its end tells branches apart.
                        let font = egui::TextStyle::Button.resolve(ui.style());
                        let shown = crate::util::elide_start(ui, &branch, font, if compact { 150.0 } else { 220.0 });
                        let elided = shown != branch;
                        let menu = ui.menu_image_text_button(branch_icon, RichText::new(shown).color(pal.accent_ink), |ui| {
                            crate::util::menu_pad(ui);
                            // Room to breathe even with short branch names.
                            ui.set_min_width(240.0);
                            ui.label(RichText::new("Switch branch").weak());
                            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                for b in &locals {
                                    if ui.selectable_label(Some(b) == tab.snap.head_branch.as_ref(), b).clicked() {
                                        acts.push(Action::CheckoutLocal(b.clone()));
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button("New branch…").clicked() {
                                acts.push(Action::Dialog(Dialog::NewBranch { at: None, name: String::new(), checkout: true }));
                                ui.close();
                            }
                        });
                        if elided {
                            menu.response.on_hover_text(&branch);
                        }
                    });

                    // Actions: icons above labels, like a classic git toolbar.
                    let has_head = tab.snap.head_sha.is_some();
                        let tb = |ui: &mut egui::Ui, icon: Icon, label: &str, on: bool| icons::tool_button(ui, icon, label, on, compact, pal.text, pal.hover);
                        // Undo names what it takes back; with nothing recorded it can still undo
                        // the last commit. A pushed action is greyed with the reason.
                        let (undo_label, undo_on, undo_tip) = match tab.undo.last() {
                            Some(e) if e.pushed => (format!("Undo {}", e.what), false, "Already on the server: undoing would need a force push.".to_string()),
                            Some(e) => (format!("Undo {}", e.what), true, format!("Take back the last {} (Ctrl+Z)", e.what)),
                            None => {
                                let pushed = tab.snap.current_ref().is_some_and(|r| r.upstream.is_some() && r.ahead == 0);
                                let tip = if pushed { "The last commit is already on the server: undoing would need a force push." } else { "Undo the last commit; its changes go back to the staging area (Ctrl+Z)" };
                                ("Undo".to_string(), has_head && !pushed, tip.to_string())
                            }
                        };
                        ribbon_group(ui, pal, "Undo", |ui| {
                        if tb(ui, Icon::Undo, &undo_label, undo_on && !busy).on_hover_text(undo_tip).clicked() {
                            acts.push(Action::UndoLast);
                        }
                        let redo_label = tab.redo.last().map_or("Redo".to_string(), |e| format!("Redo {}", e.what));
                        if tb(ui, Icon::Redo, &redo_label, !tab.redo.is_empty() && !busy).on_hover_text("Bring back what Undo took back (Ctrl+Y)").clicked() {
                            acts.push(Action::Redo);
                        }
                        });
                        ribbon_group(ui, pal, "Sync", |ui| {
                        if tb(ui, Icon::Fetch, "Fetch", !busy).on_hover_text("Download what's new from all remotes").clicked() {
                            acts.push(Action::Fetch);
                        }
                        let pull = tb(ui, Icon::Pull, "Pull", !busy).on_hover_text("Bring in the remote branch's commits (right-click for options)");
                        if pull.clicked() {
                            acts.push(Action::Pull(PullMode::FastForwardIfPossible));
                        }
                        pull.context_menu(|ui| {
                            crate::util::menu_pad(ui);
                            for (text, mode) in [
                                ("Fast-forward if possible", PullMode::FastForwardIfPossible),
                                ("Fast-forward only", PullMode::FastForwardOnly),
                                ("Rebase", PullMode::Rebase),
                            ] {
                                if ui.button(text).clicked() {
                                    acts.push(Action::Pull(mode));
                                    ui.close();
                                }
                            }
                        });
                        let push = tb(ui, Icon::Push, "Push", !busy).on_hover_text("Send your commits to the remote (right-click to force)");
                        if push.clicked() {
                            acts.push(Action::Push { force: false });
                        }
                        push.context_menu(|ui| {
                            crate::util::menu_pad(ui);
                            if ui.button("Push…").on_hover_text("Choose the remote, the branch name on the server and the tags to send").clicked() {
                                acts.push(Action::OpenPushDialog);
                                ui.close();
                            }
                            if ui.button("Force push (safely, with lease)").clicked() {
                                acts.push(Action::Dialog(Dialog::Confirm {
                                    title: "Force push?".into(),
                                    body: "The remote branch will be replaced by yours. Use this only after rewriting your own commits.".into(),
                                    confirm: "Force push".into(),
                                    then: Box::new(Action::Push { force: true }),
                                }));
                                ui.close();
                            }
                        });
                        });
                        ribbon_group(ui, pal, "Branches", |ui| {
                        if tb(ui, Icon::Branch, "Branch", true).on_hover_text("Create a new branch from where you are").clicked() {
                            acts.push(Action::Dialog(Dialog::NewBranch { at: None, name: String::new(), checkout: true }));
                        }
                        if tb(ui, Icon::Stash, "Stash", !tab.snap.status.is_clean()).on_hover_text("Put your uncommitted changes aside").clicked() {
                            acts.push(Action::Dialog(Dialog::Stash { message: String::new(), include_untracked: true }));
                        }
                        if tb(ui, Icon::Pop, "Pop", !tab.snap.stashes.is_empty()).on_hover_text("Bring back the last stash").clicked() {
                            acts.push(Action::Git { label: "Stash popped".into(), args: vec!["stash".into(), "pop".into()], background: false });
                        }
                        });
                        ribbon_group(ui, pal, "Tools", |ui| {
                        if tb(ui, Icon::Terminal, "Terminal", !tab.is_sample()).on_hover_text("Open a terminal here").clicked() {
                            acts.push(Action::OpenTerminal);
                        }
                        if tb(ui, Icon::FolderOpen, "Open folder", true).on_hover_text("Open the folder").clicked() {
                            acts.push(Action::OpenInExplorer(None));
                        }
                        // The current branch has a pull request: one click opens it.
                        let branch_pr = match (&tab.prs, &tab.snap.head_branch) {
                            (crate::app::PrState::Ready(repo, prs), Some(b)) => prs.iter().find(|p| &p.source == b).map(|p| (p.number, p.title.clone(), repo.forge.noun())),
                            _ => None,
                        };
                        if let Some((number, title, noun)) = branch_pr {
                            let icon = icons::image(ui.ctx(), Icon::PullRequest, 15.0, pal.accent);
                            let b = egui::Button::image_and_text(icon, RichText::new(format!("#{number}")).color(pal.accent).strong())
                                .stroke(Stroke::new(1.0, pal.accent.gamma_multiply(0.6)))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(vec2(0.0, 30.0));
                            if ui.add(b).on_hover_text(format!("This branch's {noun}: {title}")).clicked() {
                                acts.push(Action::OpenPrView(number));
                            }
                        }
                        });

                        // Sync and changes, as compact numbers.
                        ribbon_group(ui, pal, "Status", |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        match tab.snap.current_ref().and_then(|r| r.upstream.clone().map(|u| (u, r.ahead, r.behind))) {
                            Some((up, ahead, behind)) => {
                                let ahead_col = if ahead > 0 { pal.accent } else { pal.muted };
                                let behind_col = if behind > 0 { pal.warn } else { pal.muted };
                                icon_label(ui, Icon::ArrowUp, 15.0, RichText::new(ahead.to_string()).size(17.0).strong().color(ahead_col), ahead_col)
                                    .on_hover_text(format!("{ahead} commit(s) to push to {up}"));
                                icon_label(ui, Icon::ArrowDown, 15.0, RichText::new(behind.to_string()).size(17.0).strong().color(behind_col), behind_col)
                                    .on_hover_text(format!("{behind} commit(s) to pull from {up}"));
                            }
                            None => {
                                ui.label(RichText::new("local only").color(pal.muted)).on_hover_text("This branch has no remote branch yet; Push creates it.");
                            }
                        }
                        ui.add_space(6.0);
                        let st = &tab.snap.status;
                        ui.label(RichText::new((st.unstaged.len() + st.staged.len()).to_string()).size(15.0).strong());
                        ui.label(RichText::new(format!("changes · {} staged", st.staged.len())).size(12.0).color(pal.muted));
                        });

                    // Measured with labels only: the search keeps at least its narrowest width.
                    if !compact {
                        let need = ui.cursor().left() - left0 + FIND_MIN_W;
                        ui.data_mut(|d| d.insert_temp(full_w_id, need));
                        if need > ribbon_w {
                            ui.ctx().request_discard("ribbon too wide: show icons only");
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ribbon_group(ui, pal, "Find", |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if icons::icon_button(ui, Icon::Refresh, pal.text2(), Color32::TRANSPARENT, pal.hover).on_hover_text("Refresh (F5)").clicked() {
                                acts.push(Action::Refresh);
                            }
                            let width = (ui.available_width() - 130.0).clamp(60.0, 260.0);
                            let field = crate::util::search_field(ui, &mut tab.search, "Find commits", width, pal);
                            // Search by message, author, changed text or file path (doc §Chercher).
                            crate::ui_extra::search_mode(ui, tab, &field, &mut acts);
                        });
                    });
                });

                if let Some(op) = tab.snap.pending {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(pal.warn.gamma_multiply(0.18))
                        .stroke(Stroke::new(1.0, pal.warn))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let conflicts = tab.snap.status.unstaged.iter().filter(|f| f.state == FileState::Conflicted).count();
                                ui.label(RichText::new(format!("A {} is in progress.", op.label())).strong());
                                if conflicts > 0 {
                                    ui.label(format!("{conflicts} file(s) have conflicts: open each one to choose block by block."));
                                } else {
                                    ui.label("No conflicts left: you can continue.");
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("Abort").clicked() {
                                        acts.push(Action::Git { label: format!("{} aborted", op.label()), args: vec![op.command().into(), "--abort".into()], background: false });
                                    }
                                    if ui.add_enabled(conflicts == 0, accent_button("Continue", pal)).clicked() {
                                        acts.push(Action::Git { label: format!("{} continued", op.label()), args: vec![op.command().into(), "--continue".into()], background: false });
                                    }
                                    if op.can_skip()
                                        && ui
                                            .button("Skip this commit")
                                            .on_hover_text(format!("git {} --skip\nDrops the commit it stopped on and goes on with the next one.", op.command()))
                                            .clicked()
                                    {
                                        acts.push(Action::Git { label: "Commit skipped".into(), args: vec![op.command().into(), "--skip".into()], background: false });
                                    }
                                });
                            });
                        });
                }
                if tab.snap.bisect.is_some() {
                    ui.add_space(4.0);
                    crate::ui_extra::bisect_banner(ui, tab, pal, &mut acts);
                }
                if tab.snap.lfs.used && !tab.snap.lfs.installed {
                    ui.add_space(4.0);
                    crate::ui_big::lfs_banner(ui, tab, pal, &mut acts);
                }
            });

        egui::Panel::bottom("statusbar")
            .frame(egui::Frame::new().fill(pal.ribbon).inner_margin(egui::Margin::symmetric(12, 0)))
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.set_min_height(28.0);
                    let where_ = tab.path.as_ref().map_or("Built-in sample project (read-only)".to_string(), |p| p.display().to_string());
                    ui.label(RichText::new(where_).size(11.5).color(pal.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} commits  ·  {} branches  ·  {} tags",
                                tab.snap.commits.len(),
                                tab.snap.refs.iter().filter(|r| r.kind == RefKind::Local).count(),
                                tab.snap.refs.iter().filter(|r| r.kind == RefKind::Tag).count(),
                            ))
                            .size(11.5)
                            .color(pal.muted),
                        );
                    });
                });
            });

        // The pull request view takes the whole width: no sidebar, the pull request in the
        // centre and its people on the right.
        let pr_open = tab.pr_view.is_some();
        if !pr_open {
            egui::Panel::left("sidebar")
                .default_size(248.0)
                .size_range(190.0..=440.0)
                .show_separator_line(true)
                .frame(egui::Frame::new())
                .show(ui, |ui| fill_pane(ui, pal.side, |ui| ui_side::show(ui, tab, pal, &mut acts)));
        }

        egui::Panel::right("details")
            .default_size(380.0)
            .size_range(290.0..=660.0)
            .show_separator_line(true)
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                fill_pane(ui, pal.side, |ui| {
                    if pr_open {
                        crate::ui_pr::side(ui, tab, pal, &mut acts);
                    } else {
                        ui_detail::show(ui, tab, pal, tree, sort_by_status, &mut acts);
                    }
                })
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                fill_pane(ui, pal.panel, |ui| {
                    if pr_open {
                        crate::ui_pr::main(ui, tab, pal, &mut acts);
                    } else if tab.loading {
                        ui_detail::loading(ui, "Reading the history…");
                    } else if tab.conflict.is_some() {
                        crate::ui_big::conflict_view(ui, tab, pal, &mut acts);
                    } else if tab.file_view.is_some() {
                        ui_detail::file_view(ui, tab, pal, diff_mode, &mut acts);
                    } else if tab.diff.is_some() {
                        ui_detail::diff_view(ui, tab, pal, diff_mode, false, &mut acts);
                    } else if tab.snap.commits.is_empty() && !tab.has_wip_row() {
                        ui.centered_and_justified(|ui| ui.label(RichText::new("This repository has no commits yet.").color(pal.muted)));
                    } else {
                        ui_graph::show(ui, tab, pal, columns, columns_visible, compact_graph, show_desc, &mut acts);
                    }
                });
            });

        acts.append(&mut self.actions);
        self.actions = acts;
    }

    /// The home screen (Vemark start page): one centred column with the main actions, the
    /// clone row, the recent repositories and the private access banner.
    fn home(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let mut acts = Vec::new();
        let busy = !self.busy.is_empty();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let full = ui.available_width();
            let width = (full - 64.0).clamp(320.0, 760.0);
            let x0 = ui.cursor().left() + (full - width) / 2.0;
            let column = Rect::from_min_size(pos2(x0, ui.cursor().top() + 56.0), vec2(width, f32::INFINITY));
            ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
                ui.set_width(width);
                let (logo, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                icons::paint_logo(ui.painter(), logo);
                ui.add_space(14.0);
                ui.label(RichText::new("Open a repository").size(26.0).strong().color(pal.text));
                ui.add_space(6.0);
                ui.label(
                    RichText::new("See your project's history, stage changes and share your work. Vegit drives your own git install, so your credentials, hooks and SSH keys behave as they do in a terminal.")
                        .size(14.0)
                        .color(pal.text2()),
                );
                ui.add_space(20.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let open = egui::Button::image_and_text(icons::image(ui.ctx(), Icon::FolderOpen, 18.0, pal.accent_text), RichText::new("Open a folder").size(14.0).strong().color(pal.accent_text))
                        .shortcut_text(RichText::new("Ctrl O").size(11.5).color(pal.accent_text.gamma_multiply(0.75)))
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(0.0, 38.0));
                    if ui.add(open).on_hover_text("Pick a folder that is already a git project").clicked() {
                        open_folder_dialog(&mut acts);
                    }
                    if ghost_link(ui, pal, Icon::Box, "New repository").on_hover_text("Turn a folder into a git project").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Turn which folder into a repository?").set_directory(dirs_home()).pick_folder() {
                            acts.push(Action::InitRepo(p));
                        }
                    }
                    if ghost_link(ui, pal, Icon::Commit, "Try the sample").on_hover_text("A small made-up project. Nothing on disk is touched.").clicked() {
                        acts.push(Action::OpenSample);
                    }
                });

                ui.add_space(32.0);
                crate::util::section_title(ui, "Clone from a URL", pal);
                ui.add_space(4.0);
                self.clone_row(ui, pal, busy, &mut acts);
                ui.add_space(22.0);
                self.github_section(ui, pal, &mut acts);

                if !self.settings.recent.is_empty() {
                    ui.add_space(30.0);
                    crate::util::section_title(ui, "Recent", pal);
                    ui.add_space(4.0);
                    let recent = self.settings.recent.clone();
                    for r in &recent {
                        if !self.home.glances.contains_key(r) {
                            self.home.glances.insert(r.clone(), git::head_glance(std::path::Path::new(r)));
                        }
                    }
                    if let Some(open) = recent_list(ui, pal, &recent, &self.home.glances) {
                        acts.push(Action::OpenRepo(PathBuf::from(open)));
                    }
                }

                ui.add_space(26.0);
                egui::Frame::new().fill(pal.selected).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        icons::paint(ui.painter(), r, Icon::Key, pal.accent_ink);
                        ui.add_space(4.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let setup = egui::Button::new(RichText::new("Set up access").color(pal.text)).fill(pal.panel).corner_radius(CornerRadius::same(8)).min_size(vec2(0.0, 32.0));
                            if ui.add(setup).clicked() {
                                acts.push(Action::Dialog(Dialog::Access(AccessForm { host: "github.com".into(), ..Default::default() })));
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                let mut job = egui::text::LayoutJob::default();
                                let font = egui::FontId::proportional(13.5);
                                job.append("Private repositories. ", 0.0, egui::TextFormat { font_id: font.clone(), color: pal.accent_ink, ..Default::default() });
                                job.append("Sign in once with a token or an SSH key. Free, like git itself.", 0.0, egui::TextFormat { font_id: font, color: pal.text, ..Default::default() });
                                job.wrap.max_width = ui.available_width();
                                ui.label(job);
                            });
                        });
                    });
                });
                ui.add_space(40.0);
            });
        });
        self.actions.extend(acts);
    }

    /// The clone row: address, destination folder and Clone, with the options folded below.
    fn clone_row(&mut self, ui: &mut egui::Ui, pal: &Palette, busy: bool, acts: &mut Vec<Action>) {
        let url = self.home.clone_url.trim().to_string();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let clone_w = 72.0;
            let dest_w = ((ui.available_width() - clone_w - 16.0) * 0.36).max(140.0);
            let url_w = ui.available_width() - clone_w - dest_w - 16.0;
            let field = egui::TextEdit::singleline(&mut self.home.clone_url)
                .hint_text("https://github.com/team/project.git")
                .margin(egui::Margin { left: 32, right: 8, top: 8, bottom: 8 })
                .desired_width(url_w);
            let r = ui.add(field).rect;
            icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(16.0, 16.0)), Icon::Link, pal.muted);
            let dest = egui::TextEdit::singleline(&mut self.home.clone_dest).margin(egui::Margin { left: 32, right: 8, top: 8, bottom: 8 }).desired_width(dest_w);
            let r = ui.add(dest).on_hover_text("The folder the copy goes into").rect;
            // The folder icon doubles as the Browse button.
            let pick = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(24.0, 24.0));
            let pr = ui.interact(pick, ui.scope_id().with("clone_dest_browse"), Sense::click());
            if pr.hovered() {
                ui.painter().rect_filled(pick, CornerRadius::same(5), pal.hover);
            }
            icons::paint(ui.painter(), pick.shrink(4.0), Icon::Folder, if pr.hovered() { pal.text } else { pal.muted });
            if pr.on_hover_text("Choose the folder").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Clone into which folder?").pick_folder() {
                    self.home.clone_dest = p.display().to_string();
                }
            }
            let clone = egui::Button::new("Clone").min_size(vec2(clone_w, 34.0)).corner_radius(CornerRadius::same(8));
            if ui.add_enabled(!url.is_empty() && !busy, clone).clicked() {
                let name = clone_name(&url);
                let dest = PathBuf::from(self.home.clone_dest.trim()).join(name);
                acts.push(Action::Clone { url: url.clone(), dest });
            }
        });
        if !url.is_empty() {
            let into = std::path::Path::new(self.home.clone_dest.trim()).join(clone_name(&url));
            ui.add_space(2.0);
            ui.label(RichText::new(format!("Will be cloned into {}", into.display())).size(12.5).color(pal.muted));
        }
        // Clone options, closed by default (branch, recent history, submodules).
        egui::CollapsingHeader::new(RichText::new("More options").size(12.5).color(pal.text2())).id_salt("clone_more").default_open(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Branch");
                match &self.home.heads {
                    Some(Ok(heads)) if !heads.is_empty() => {
                        let shown = if self.home.clone_branch.is_empty() { "default".to_string() } else { self.home.clone_branch.clone() };
                        egui::ComboBox::from_id_salt("clone_branch").width(200.0).selected_text(shown).show_ui(ui, |ui| {
                            crate::util::menu_pad(ui);
                            ui.selectable_value(&mut self.home.clone_branch, String::new(), "default");
                            for h in heads {
                                ui.selectable_value(&mut self.home.clone_branch, h.clone(), h);
                            }
                        });
                    }
                    _ => {
                        ui.add(egui::TextEdit::singleline(&mut self.home.clone_branch).hint_text("default").desired_width(160.0));
                        if ui.add_enabled(!url.is_empty(), egui::Button::new("List branches")).on_hover_text("git ls-remote --heads").clicked() {
                            acts.push(Action::ListHeads(url.clone()));
                        }
                        if let Some(Err(e)) = &self.home.heads {
                            ui.label(RichText::new(crate::git::explain_remote_error(e)).size(11.5).color(pal.removed));
                        }
                    }
                }
            });
            ui.checkbox(&mut self.home.clone_recent, "Only recent history (faster)").on_hover_text("--depth 1: the full history can be loaded later from the repository menu");
            ui.checkbox(&mut self.home.clone_submodules, "Include submodules").on_hover_text("--recurse-submodules");
        });
    }

    /// The account's GitHub repositories: picking one fills the clone row above, where the
    /// folder and the options can still be changed before cloning.
    fn github_section(&mut self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            crate::util::section_title(ui, "Your GitHub repositories", pal);
            if matches!(self.home.github, GithubRepos::Ready(_)) {
                let refresh = egui::Button::image(icons::image(ui.ctx(), Icon::Refresh, 13.0, pal.muted)).frame_when_inactive(false);
                if ui.add(refresh).on_hover_text("Refresh the list").clicked() {
                    acts.push(Action::ListGithubRepos { interactive: false });
                }
            }
        });
        ui.add_space(4.0);
        let mut chosen = None;
        match &self.home.github {
            GithubRepos::Unknown => acts.push(Action::ListGithubRepos { interactive: false }),
            GithubRepos::Loading => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
                    ui.label(RichText::new("Asking GitHub…").size(12.5).color(pal.muted));
                });
            }
            GithubRepos::SignedOut => {
                ui.horizontal(|ui| {
                    if ui.button("Sign in to GitHub").on_hover_text("Uses git's own sign-in, the same as git push").clicked() {
                        acts.push(Action::ListGithubRepos { interactive: true });
                    }
                    ui.label(RichText::new("to pick one of your repositories instead of pasting its address.").size(12.5).color(pal.muted));
                });
            }
            GithubRepos::Failed(e) => {
                ui.label(RichText::new(e).size(12.5).color(pal.removed));
                if ui.button("Try again").clicked() {
                    acts.push(Action::ListGithubRepos { interactive: false });
                }
            }
            GithubRepos::Ready(repos) if repos.is_empty() => {
                ui.label(RichText::new("This account has no repository yet.").size(12.5).color(pal.muted));
            }
            GithubRepos::Ready(repos) => {
                let field = egui::TextEdit::singleline(&mut self.home.github_filter)
                    .hint_text(format!("Search {} repositories", repos.len()))
                    .margin(egui::Margin { left: 32, right: 8, top: 8, bottom: 8 })
                    .desired_width(f32::INFINITY);
                let r = ui.add(field).rect;
                icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(16.0, 16.0)), Icon::Search, pal.muted);
                ui.add_space(4.0);
                let wanted = self.home.github_filter.trim().to_lowercase();
                let shown: Vec<&HostedRepo> = repos.iter().filter(|r| r.name.to_lowercase().contains(&wanted)).collect();
                if shown.is_empty() {
                    ui.label(RichText::new("No repository with this name.").size(12.5).color(pal.muted));
                } else {
                    chosen = github_list(ui, pal, &shown, self.home.clone_url.trim());
                }
            }
        }
        if let Some(url) = chosen {
            self.home.clone_url = url;
            // The branches listed or typed belonged to the previous address.
            self.home.clone_branch.clear();
            self.home.heads = None;
        }
    }

    /// The home screen's status bar, like the repository one but with nothing open.
    fn home_status_bar(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        egui::Panel::bottom("home_statusbar")
            .frame(egui::Frame::new().fill(pal.ribbon).inner_margin(egui::Margin::symmetric(12, 0)))
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.set_min_height(28.0);
                    ui.label(RichText::new("No repository open").size(11.5).color(pal.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("Vegit {}", update::CURRENT)).size(11.5).color(pal.muted));
                    });
                });
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let settings = &mut self.settings;
        let update = &self.update;
        let tab = if self.show_home { None } else { self.tabs.get(self.active) };
        let identity = tab.filter(|t| !t.loading).map(|t| &t.snap.identity);
        let mut keep = true;
        let mut acts = Vec::new();
        let modal = egui::Modal::new(egui::Id::unique("dialog"))
            // The settings sheet draws its own margins: its page list runs to the edges.
            .frame(egui::Frame::new().fill(pal.panel).stroke(Stroke::new(1.0, pal.border)).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::same(if matches!(dialog, Dialog::Settings) { 0 } else { 18 })))
            .show(ctx, |ui| {
                ui.set_width(match dialog {
                    Dialog::NewPullRequest(_) => 620.0,
                    Dialog::Access(_) => 540.0,
                    Dialog::Settings => 820.0,
                    ref d => crate::ui_quick::width(d).unwrap_or(400.0),
                });
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                match &mut dialog {
                    Dialog::NewBranch { at, name, checkout } => {
                        ui.label(RichText::new("New branch").size(20.0).strong());
                        let from = at.as_deref().map_or("where you are now".to_string(), |a| if a.len() == 40 { git::short(a).to_string() } else { a.to_string() });
                        ui.label(RichText::new(format!("Starts from {from}")).color(pal.muted));
                        ui.add(egui::TextEdit::singleline(name).hint_text("feature/my-idea").desired_width(f32::INFINITY)).request_focus();
                        // "Work on it in a separate folder": a worktree instead of switching here.
                        let sep_id = egui::Id::unique("new_branch_separate");
                        let mut separate = ui.data(|d| d.get_temp::<bool>(sep_id)).unwrap_or(false);
                        ui.add_enabled(!separate, egui::Checkbox::new(checkout, "Switch to it right away"));
                        ui.checkbox(&mut separate, "Work on it in a separate folder").on_hover_text("git worktree add -b: its own folder and tab; this folder stays as it is");
                        ui.data_mut(|d| d.insert_temp(sep_id, separate));
                        let valid = !name.trim().is_empty() && !name.contains(' ');
                        if separate && (footer(ui, pal, "Next…", valid) || (enter && valid)) {
                            let start = at.clone().unwrap_or_else(|| "HEAD".into());
                            acts.push(Action::OpenWorktreeForm { branch: name.trim().to_string(), remote: false, new_from: Some(start) });
                            ui.data_mut(|d| d.remove::<bool>(sep_id));
                            keep = false;
                        } else if !separate && (footer(ui, pal, "Create", valid) || (enter && valid)) {
                            let n = name.trim().to_string();
                            let mut args: Vec<String> = if *checkout { vec!["switch".into(), "-c".into(), n.clone()] } else { vec!["branch".into(), n.clone()] };
                            if let Some(a) = at {
                                args.push(a.clone());
                            }
                            acts.push(Action::Git { label: format!("Created branch {n}"), args, background: false });
                            keep = false;
                        }
                    }
                    Dialog::RenameBranch { old, name } => {
                        ui.label(RichText::new(format!("Rename {old}")).size(20.0).strong());
                        ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).request_focus();
                        let valid = !name.trim().is_empty() && !name.contains(' ') && name.trim() != old;
                        if footer(ui, pal, "Rename", valid) || (enter && valid) {
                            acts.push(Action::Git { label: "Branch renamed".into(), args: vec!["branch".into(), "-m".into(), old.clone(), name.trim().into()], background: false });
                            keep = false;
                        }
                    }
                    Dialog::NewTag { at, name, message } => {
                        ui.label(RichText::new("New tag").size(20.0).strong());
                        ui.label(RichText::new(format!("On commit {}", git::short(at))).color(pal.muted));
                        ui.add(egui::TextEdit::singleline(name).hint_text("v1.0.0").desired_width(f32::INFINITY)).request_focus();
                        ui.add(egui::TextEdit::singleline(message).hint_text("Message (optional, makes an annotated tag)").desired_width(f32::INFINITY));
                        let valid = !name.trim().is_empty() && !name.contains(' ');
                        if footer(ui, pal, "Create tag", valid) {
                            let mut args = vec!["tag".to_string()];
                            if !message.trim().is_empty() {
                                args.extend(["-a".into(), name.trim().into(), "-m".into(), message.trim().into()]);
                            } else {
                                args.push(name.trim().into());
                            }
                            args.push(at.clone());
                            acts.push(Action::CreateTag { name: name.trim().to_string(), args });
                            keep = false;
                        }
                    }
                    Dialog::Stash { message, include_untracked } => {
                        ui.label(RichText::new("Stash changes").size(20.0).strong());
                        ui.label(RichText::new("Your uncommitted changes are put aside and the folder goes back to the last commit.").color(pal.muted));
                        ui.add(egui::TextEdit::singleline(message).hint_text("What were you working on? (optional)").desired_width(f32::INFINITY)).request_focus();
                        ui.checkbox(include_untracked, "Include new files");
                        if footer(ui, pal, "Stash", true) || enter {
                            let mut args = vec!["stash".to_string(), "push".into()];
                            if *include_untracked {
                                args.push("-u".into());
                            }
                            if !message.trim().is_empty() {
                                args.extend(["-m".into(), message.trim().into()]);
                            }
                            acts.push(Action::Git { label: "Changes stashed".into(), args, background: false });
                            keep = false;
                        }
                    }
                    Dialog::Confirm { title, body, confirm, then } => {
                        ui.label(RichText::new(title.as_str()).size(20.0).strong());
                        ui.label(body.as_str());
                        if footer(ui, pal, confirm, true) {
                            acts.push((**then).clone());
                            keep = false;
                        }
                    }
                    Dialog::NewPullRequest(form) => {
                        if pr_dialog(ui, form, pal, &mut acts) {
                            keep = false;
                        }
                    }
                    Dialog::Access(form) => access_dialog(ui, form, pal, &mut acts),
                    Dialog::Settings => settings_dialog(ui, settings, identity, update, pal, &mut acts),
                    d => {
                        if crate::ui_quick::dialog(ui, d, tab, pal, &mut acts) {
                            keep = false;
                        }
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) || ui.data(|d| d.get_temp::<bool>(egui::Id::unique("dialog_cancel"))).unwrap_or(false) {
                    keep = false;
                }
            });
        ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("dialog_cancel")));
        if modal.should_close() {
            keep = false;
        }
        if keep {
            self.dialog = Some(dialog);
        }
        self.actions.extend(acts);
    }

    fn toasts_ui(&mut self, ctx: &egui::Context, pal: &Palette) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -40.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_max_width(400.0);
                let mut dismiss = None;
                let mut chosen = None;
                for (i, t) in self.toasts.iter().enumerate() {
                    let color = match t.kind {
                        ToastKind::Info => pal.accent,
                        ToastKind::Success => pal.added,
                        ToastKind::Error => pal.removed,
                    };
                    let resp = egui::Frame::new()
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, color.gamma_multiply(0.6)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin { left: 16, right: 14, top: 10, bottom: 10 })
                        .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(70) })
                        .show(ui, |ui| {
                            let r = ui.max_rect();
                            ui.painter().circle_filled(pos2(r.left() - 7.0, r.top() + 8.0), 3.5, color);
                            match &t.action {
                                // Text on the left, the follow-up button on the right.
                                Some((label, action)) => {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&t.text).color(pal.text));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.add(accent_button(label, pal)).clicked() {
                                                chosen = Some((i, action.clone()));
                                            }
                                        });
                                    });
                                }
                                None => {
                                    ui.label(RichText::new(&t.text).color(pal.text));
                                }
                            }
                        })
                        .response;
                    // A toast with a button is closed by the button, so the click lands on it.
                    if t.action.is_none() && resp.interact(Sense::click()).clicked() {
                        dismiss = Some(i);
                    }
                    ui.add_space(6.0);
                }
                if let Some((i, action)) = chosen {
                    self.actions.push(action);
                    dismiss = Some(i);
                }
                if let Some(i) = dismiss {
                    self.toasts.remove(i);
                }
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
}

/// "Create pull request" window: pick the service, the source repository and branch,
/// the destination repository and branch, then title, description and draft.
fn pr_dialog(ui: &mut egui::Ui, form: &mut PrForm, pal: &Palette, acts: &mut Vec<Action>) -> bool {
    let noun = if form.forge == Forge::GitLab { "Merge Request" } else { "Pull Request" };
    let mut done = false;
    // Title row with the pull request icon and a close cross.
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::PullRequest, pal.text2());
        ui.label(RichText::new(format!("Create {noun}")).size(20.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::ghost_button(ui, Icon::Close, 16.0, pal.text2(), pal.hover).on_hover_text("Close").clicked() {
                ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
            }
        });
    });
    ui.add_space(8.0);

    // Service tabs.
    ui.horizontal(|ui| {
        let total = ui.available_width();
        let w = (total / 4.0).floor() - 6.0;
        for forge in [Forge::GitHub, Forge::GitLab, Forge::Bitbucket, Forge::Azure] {
            let available = form.remotes.iter().any(|r| r.forge == forge);
            let active = form.forge == forge;
            let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), if available { Sense::click() } else { Sense::hover() });
            let p = ui.painter();
            if resp.hovered() && available && !active {
                p.rect_filled(r, CornerRadius::same(10), pal.hover);
            }
            let color = if active { pal.text } else if available { pal.text2() } else { pal.muted.gamma_multiply(0.6) };
            // A neutral badge with the service's initial (no brand logos).
            let badge = Rect::from_center_size(pos2(r.center().x, r.top() + 18.0), vec2(26.0, 26.0));
            p.rect_stroke(badge, CornerRadius::same(8), Stroke::new(1.6, color), egui::StrokeKind::Inside);
            p.text(badge.center(), Align2::CENTER_CENTER, &forge.name()[..1], egui::FontId::proportional(14.0), color);
            p.text(pos2(r.center().x, r.bottom() - 11.0), Align2::CENTER_CENTER, forge.name(), egui::FontId::proportional(12.5), color);
            if active {
                let line = Rect::from_center_size(pos2(r.center().x, r.bottom() + 1.0), vec2(w * 0.6, 2.0));
                p.rect_filled(line, CornerRadius::same(1), pal.accent);
            }
            let resp = if available { resp } else { resp.on_hover_text(format!("No remote of this repository is on {}", forge.name())) };
            if resp.clicked() && available && !active {
                form.select_forge(forge);
            }
        }
    });
    ui.add_space(4.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, CornerRadius::ZERO, pal.border);
    ui.add_space(10.0);

    // From → To.
    let of_forge: Vec<usize> = (0..form.remotes.len()).filter(|&i| form.remotes[i].forge == form.forge).collect();
    let remote_label = |f: &PrForm, i: usize| f.remotes.get(i).map_or("Select…".to_string(), |r| format!("{} · {}", r.remote, r.path));
    let col_w = ((ui.available_width() - 40.0) / 2.0).floor();
    egui::Grid::new("pr_grid").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("From repo").color(pal.text2()));
        ui.label("");
        ui.label(RichText::new("To repo").color(pal.text2()));
        ui.end_row();

        let from_text = remote_label(form, form.from);
        let mut changed_from = false;
        egui::ComboBox::from_id_salt("pr_from_repo").width(col_w).selected_text(from_text).show_ui(ui, |ui| {
            crate::util::menu_pad(ui);
            for &i in &of_forge {
                let label = remote_label(form, i);
                changed_from |= ui.selectable_value(&mut form.from, i, label).changed();
            }
        });
        ui.add(icons::image(ui.ctx(), Icon::StatusRenamed, 18.0, pal.text2()));
        let to_text = remote_label(form, form.to);
        let mut changed_to = false;
        egui::ComboBox::from_id_salt("pr_to_repo").width(col_w).selected_text(to_text).show_ui(ui, |ui| {
            crate::util::menu_pad(ui);
            for &i in &of_forge {
                let label = remote_label(form, i);
                changed_to |= ui.selectable_value(&mut form.to, i, label).changed();
            }
        });
        if changed_to {
            form.to_branch = form.default_target();
        }
        let _ = changed_from;
        ui.end_row();

        ui.label(RichText::new("Branch").color(pal.text2()));
        ui.label("");
        ui.label(RichText::new("Branch").color(pal.text2()));
        ui.end_row();

        let mut from_branches: Vec<String> = form.branches_of(form.from).iter().map(|s| s.to_string()).collect();
        if let Some(cur) = &form.current {
            if !from_branches.contains(cur) {
                from_branches.insert(0, cur.clone());
            }
        }
        let from_sel = if form.from_branch.is_empty() { "Select…".to_string() } else { form.from_branch.clone() };
        egui::ComboBox::from_id_salt("pr_from_branch").width(col_w).selected_text(from_sel).show_ui(ui, |ui| {
            crate::util::menu_pad(ui);
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for b in &from_branches {
                    ui.selectable_value(&mut form.from_branch, b.clone(), b);
                }
            });
        });
        ui.label("");
        let to_branches: Vec<String> = form.branches_of(form.to).iter().map(|s| s.to_string()).collect();
        let to_sel = if form.to_branch.is_empty() { "Select…".to_string() } else { form.to_branch.clone() };
        egui::ComboBox::from_id_salt("pr_to_branch").width(col_w).selected_text(to_sel).show_ui(ui, |ui| {
            crate::util::menu_pad(ui);
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for b in &to_branches {
                    ui.selectable_value(&mut form.to_branch, b.clone(), b);
                }
            });
        });
        ui.end_row();
    });

    let pushed = form.from_is_pushed();
    if !form.from_branch.is_empty() && !pushed {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let remote = form.remotes.get(form.from).map_or("the remote", |r| r.remote.as_str());
            ui.label(RichText::new(format!("“{}” isn't on {remote} yet.", form.from_branch)).color(pal.warn));
            if form.current.as_deref() == Some(form.from_branch.as_str()) && ui.small_button("Push it").clicked() {
                acts.push(Action::Push { force: false });
            }
        });
    }
    let same = form.from == form.to && form.from_branch == form.to_branch;
    if same && !form.from_branch.is_empty() {
        ui.label(RichText::new("Pick two different branches.").color(pal.warn));
    }

    ui.add_space(10.0);
    ui.label(RichText::new("Title").color(pal.text2()));
    ui.add(egui::TextEdit::singleline(&mut form.title).hint_text(format!("{noun} title")).desired_width(f32::INFINITY));
    ui.add_space(6.0);
    ui.label(RichText::new("Description").color(pal.text2()));
    ui.add(egui::TextEdit::multiline(&mut form.body).hint_text(format!("{noun} description")).desired_rows(6).desired_width(f32::INFINITY));
    ui.horizontal(|ui| {
        ui.checkbox(&mut form.draft, "Submit as draft");
        ui.label(RichText::new("(?)").size(11.5).color(pal.accent)).on_hover_text("A draft can't be merged yet; reviewers know it's still in progress.");
    });
    ui.add_space(10.0);

    let valid = !form.title.trim().is_empty() && !form.from_branch.is_empty() && !form.to_branch.is_empty() && pushed && !same;
    let w = ((ui.available_width() - 10.0) / 2.0).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text2()))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(w, 36.0));
        if ui.add(cancel).clicked() {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
        }
        let create = accent_button(format!("Create {noun}"), pal).min_size(vec2(w, 36.0));
        if ui.add_enabled(valid, create).clicked() {
            acts.push(Action::CreatePullRequest(form.clone()));
            done = true;
        }
    });
    done
}

/// One preset as a full-width clickable row: colour swatch, name, fonts.
fn preset_row(ui: &mut egui::Ui, t: ThemeChoice, selected: bool, pal: &Palette) -> egui::Response {
    let tp = Palette::of(t);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(260.0), 30.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(r, CornerRadius::same(8), pal.selected);
    } else if resp.hovered() {
        p.rect_filled(r, CornerRadius::same(8), pal.hover);
    }
    let sw = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 9.0), vec2(64.0, 18.0));
    p.rect_filled(sw, CornerRadius::same(9), tp.canvas);
    if t == ThemeChoice::System {
        // Both base themes, half and half: the one shown depends on Windows.
        let dark = Palette::of(ThemeChoice::Dark);
        p.rect_filled(Rect::from_min_max(sw.center_top(), sw.max), CornerRadius { nw: 0, sw: 0, ne: 9, se: 9 }, dark.canvas);
    }
    for (k, col) in [tp.panel, tp.accent, tp.lane(1), tp.lane(2)].iter().enumerate() {
        p.circle_filled(pos2(sw.left() + 10.0 + k as f32 * 15.0, sw.center().y), 5.5, *col);
    }
    p.text(pos2(sw.right() + 12.0, r.center().y), Align2::LEFT_CENTER, t.label(), egui::FontId::proportional(13.5), pal.text);
    p.text(pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, t.fonts().label, egui::FontId::proportional(11.0), pal.muted);
    resp
}

/// Font picker: the preset's font, a list of installed fonts, or any font file.
fn font_combo(ui: &mut egui::Ui, id: &str, value: &mut Option<String>, preset_label: &str) {
    let fonts = theme::installed_fonts();
    let shown = match value {
        None => format!("Preset ({preset_label})"),
        Some(f) => fonts.iter().find(|(_, file)| file == f).map(|(n, _)| n.to_string()).unwrap_or_else(|| {
            std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone())
        }),
    };
    egui::ComboBox::from_id_salt(id).width(260.0).selected_text(shown).show_ui(ui, |ui| {
        crate::util::menu_pad(ui);
        if ui.selectable_label(value.is_none(), format!("Preset ({preset_label})")).clicked() {
            *value = None;
        }
        for (name, file) in fonts {
            if ui.selectable_label(value.as_deref() == Some(file), name).clicked() {
                *value = Some(file.to_string());
            }
        }
        ui.separator();
        if ui.button("Other font file…").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Fonts", &["ttf", "otf", "ttc"]).pick_file() {
                *value = Some(p.display().to_string());
            }
        }
    });
}

/// The pages of the settings window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Appearance,
    Graph,
    Identity,
    About,
}

impl SettingsPage {
    const ALL: [SettingsPage; 4] = [SettingsPage::Appearance, SettingsPage::Graph, SettingsPage::Identity, SettingsPage::About];

    fn label(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "Appearance",
            SettingsPage::Graph => "History graph",
            SettingsPage::Identity => "Identity",
            SettingsPage::About => "About",
        }
    }

    fn icon(self) -> Icon {
        match self {
            SettingsPage::Appearance => Icon::Palette,
            SettingsPage::Graph => Icon::Branch,
            SettingsPage::Identity => Icon::Key,
            SettingsPage::About => Icon::Info,
        }
    }
}

/// Screenshot mode: opens the settings window on the page named `name` (`graph`, `identity`,
/// `about`, or `update`: About with a newer version found).
pub(crate) fn preview_settings_page(ctx: &egui::Context, name: &str) {
    let page = match name {
        "graph" => SettingsPage::Graph,
        "identity" => SettingsPage::Identity,
        "about" | "update" => SettingsPage::About,
        _ => SettingsPage::Appearance,
    };
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("settings_page"), page));
}

/// Height of the settings window; its pages scroll inside.
const SETTINGS_H: f32 = 580.0;
/// Width of its list of pages.
const SETTINGS_NAV_W: f32 = 196.0;

/// The settings window (Vemark settings sheet): the pages listed on the left, the chosen
/// one on the right as rows split by hairlines. Changes apply at once and are saved with
/// the window.
fn settings_dialog(ui: &mut egui::Ui, s: &mut Settings, identity: Option<&git::Identity>, update: &UpdateCheck, pal: &Palette, acts: &mut Vec<Action>) {
    let page_id = egui::Id::unique("settings_page");
    let mut page = ui.data(|d| d.get_temp::<SettingsPage>(page_id)).unwrap_or(SettingsPage::Appearance);
    let full = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), SETTINGS_H));
    ui.allocate_rect(full, Sense::hover());
    let nav = Rect::from_min_size(full.min, vec2(SETTINGS_NAV_W, SETTINGS_H));
    ui.painter().rect_filled(nav, CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, pal.side);
    ui.painter().vline(nav.right(), nav.y_range(), Stroke::new(1.0, pal.border));

    ui.scope_builder(egui::UiBuilder::new().max_rect(nav.shrink2(vec2(10.0, 16.0))), |ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("Settings").size(17.0).strong().color(pal.text));
        });
        ui.add_space(12.0);
        for p in SettingsPage::ALL {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
            let on = p == page;
            if on {
                ui.painter().rect_filled(r, CornerRadius::same(6), pal.selected);
            } else if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(6), pal.hover);
            }
            let col = if on { pal.accent_ink } else { pal.text2() };
            icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(16.0, 16.0)), p.icon(), col);
            ui.painter().text(pos2(r.left() + 36.0, r.center().y), Align2::LEFT_CENTER, p.label(), egui::FontId::proportional(13.5), if on { pal.text } else { pal.text2() });
            if resp.clicked() {
                page = p;
            }
        }
    });

    let content = Rect::from_min_max(pos2(nav.right() + 1.0, full.top()), full.max).shrink2(vec2(24.0, 18.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(page.label()).size(18.0).strong().color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::ghost_button(ui, Icon::Close, 16.0, pal.text2(), pal.hover).on_hover_text("Close").clicked() {
                    ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
                }
            });
        });
        ui.add_space(10.0);
        let footer_h = 48.0;
        egui::ScrollArea::vertical().max_height(content.height() - 40.0 - footer_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            match page {
                SettingsPage::Appearance => appearance_page(ui, s, pal),
                SettingsPage::Graph => graph_page(ui, s, pal),
                SettingsPage::Identity => crate::ui_quick::identity_card(ui, identity, pal, acts),
                SettingsPage::About => about_page(ui, update, pal, acts),
            }
        });
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(accent_button("Done", pal)).clicked() {
                ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
            }
            if page == SettingsPage::Appearance && ui.button("Reset appearance").on_hover_text("Back to the preset's colours and fonts").clicked() {
                let d = Settings::default();
                s.accent = None;
                s.ui_font = None;
                s.code_font = None;
                s.text_size = d.text_size;
                s.lane_mode = d.lane_mode;
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(page_id, page));
}

/// Theme presets, interface colour, fonts and text size.
fn appearance_page(ui: &mut egui::Ui, s: &mut Settings, pal: &Palette) {
    for (title, list) in [("Vemark", &ThemeChoice::BASE[..]), ("More themes", &ThemeChoice::EXTRA[..])] {
        crate::util::section_title(ui, title, pal);
        ui.add_space(2.0);
        bordered_list(ui, pal, |ui| {
            for &t in list {
                if preset_row(ui, t, s.theme == t, pal).clicked() {
                    s.theme = t;
                }
            }
        });
        ui.add_space(16.0);
    }
    crate::util::section_title(ui, "Interface", pal);
    setting_row(ui, pal, "Interface colour", Some("Buttons, selection and links. The preset's own by default."), |ui| {
        if let Some(c) = s.accent.as_mut() {
            ui.color_edit_button_srgb(c);
        }
        let mut custom = s.accent.is_some();
        if ui.checkbox(&mut custom, "Custom").changed() {
            s.accent = if custom { Some(pal.accent.to_array()[..3].try_into().unwrap_or([45, 140, 255])) } else { None };
        }
    });
    let preset_fonts = s.theme.fonts();
    let (ui_label, code_label) = preset_fonts.label.split_once(" · ").unwrap_or((preset_fonts.label, preset_fonts.label));
    setting_row(ui, pal, "Interface font", None, |ui| font_combo(ui, "ui_font", &mut s.ui_font, ui_label));
    setting_row(ui, pal, "Code font", Some("Diffs, commit ids and file contents."), |ui| font_combo(ui, "code_font", &mut s.code_font, code_label));
    setting_row(ui, pal, "Text size", None, |ui| {
        ui.add(egui::Slider::new(&mut s.text_size, 11.0..=18.0).step_by(0.5));
    });
}

/// Branch colours and the history table's options.
fn graph_page(ui: &mut egui::Ui, s: &mut Settings, pal: &Palette) {
    crate::util::section_title(ui, "Branches", pal);
    setting_row(ui, pal, "Branch colours", Some("How the lines of the graph are coloured."), |ui| {
        // Right to left: the extra control first, then the list.
        match s.lane_mode {
            LaneMode::Unicolor => {
                ui.color_edit_button_srgb(&mut s.lane_color);
            }
            LaneMode::Random => {
                if ui.button("Shuffle").clicked() {
                    s.lane_seed = s.lane_seed.wrapping_mul(31).wrapping_add(17);
                }
            }
            _ => {}
        }
        egui::ComboBox::from_id_salt("lane_mode").width(200.0).selected_text(s.lane_mode.label()).show_ui(ui, |ui| {
            crate::util::menu_pad(ui);
            for m in LaneMode::ALL {
                ui.selectable_value(&mut s.lane_mode, m, m.label());
            }
        });
    });
    setting_row(ui, pal, "Preview", None, |ui| {
        // The eight lane colours as little branch lines.
        let (r, _) = ui.allocate_exact_size(vec2(240.0, 26.0), Sense::hover());
        let p = ui.painter();
        for (i, c) in pal.lanes.iter().enumerate() {
            let x = r.left() + 12.0 + i as f32 * 30.0;
            p.line_segment([pos2(x, r.top() + 2.0), pos2(x, r.bottom() - 2.0)], Stroke::new(2.5, *c));
            p.circle_filled(pos2(x, r.center().y), 6.0, *c);
            p.circle_filled(pos2(x, r.center().y), 3.0, pal.panel);
        }
    });
    setting_row(ui, pal, "Current branch on the left", Some("Keeps the checked-out branch in the first column of the graph."), |ui| {
        ui.checkbox(&mut s.pin_head, "");
    });
    ui.add_space(16.0);
    crate::util::section_title(ui, "Commits", pal);
    setting_row(ui, pal, "Descriptions", Some("Shows the first line of each description after the summary."), |ui| {
        ui.checkbox(&mut s.show_descriptions, "");
    });
    setting_row(ui, pal, "Profile pictures", Some("Asks Gravatar (or GitHub for GitHub addresses) with a hash of each author's e-mail."), |ui| {
        ui.checkbox(&mut s.show_avatars, "");
    });
    setting_row(ui, pal, "Column widths", Some("Back to the default widths, with every column shown."), |ui| {
        if ui.button("Reset").clicked() {
            s.columns = crate::app::DEFAULT_COLUMNS;
            s.columns_visible = [true; 6];
        }
    });
}

/// The running version, and whether GitHub has a newer one.
fn about_page(ui: &mut egui::Ui, update: &UpdateCheck, pal: &Palette, acts: &mut Vec<Action>) {
    setting_row(ui, pal, "Version", None, |ui| {
        ui.label(RichText::new(format!("Vegit {}", update::CURRENT)).color(pal.text2()));
    });
    let status = match update {
        UpdateCheck::NotAsked => "Looks for a newer release on GitHub.".to_string(),
        UpdateCheck::Checking => "Asking GitHub…".to_string(),
        UpdateCheck::UpToDate => "You have the latest version.".to_string(),
        UpdateCheck::Available(version) => format!("Vegit {version} is available."),
        UpdateCheck::Failed(e) => e.clone(),
    };
    setting_row(ui, pal, "Updates", Some(&status), |ui| match update {
        UpdateCheck::Checking => {
            ui.add_enabled(false, egui::Button::new("Check for updates"));
            ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
        }
        UpdateCheck::Available(version) => {
            if ui.add(accent_button(format!("Get Vegit {version}"), pal)).on_hover_text("Opens the release page on GitHub").clicked() {
                acts.push(Action::OpenUrl(update::LATEST_PAGE.into()));
            }
        }
        UpdateCheck::NotAsked | UpdateCheck::UpToDate | UpdateCheck::Failed(_) => {
            if ui.button("Check for updates").clicked() {
                acts.push(Action::CheckForUpdate);
            }
        }
    });
}

/// One settings row: the name and its explanation on the left, the control on the right
/// (laid out right to left, so add the rightmost widget first), a hairline under it.
fn setting_row(ui: &mut egui::Ui, pal: &Palette, title: &str, hint: Option<&str>, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        let left_w = (ui.available_width() * 0.5).max(180.0);
        ui.allocate_ui_with_layout(vec2(left_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).size(13.5).color(pal.text));
            if let Some(h) = hint {
                ui.label(RichText::new(h).size(12.0).color(pal.muted));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    let r = ui.min_rect();
    let y = ui.cursor().top();
    ui.painter().hline(r.x_range(), y, Stroke::new(1.0, pal.border));
    ui.add_space(1.0);
}

/// Rows inside one rounded hairline box (the theme lists).
fn bordered_list(ui: &mut egui::Ui, pal: &Palette, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().stroke(Stroke::new(1.0, pal.border)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

/// The "Access" window: everything needed to reach private repositories, without paying.
fn access_dialog(ui: &mut egui::Ui, form: &mut AccessForm, pal: &Palette, acts: &mut Vec<Action>) {
    if !form.checked {
        form.helper = access::credential_helper();
        form.ssh_key = access::ssh_public_key();
        form.checked = true;
    }
    ui.label(RichText::new("Private repositories").size(20.0).strong());
    ui.label(
        RichText::new("Git is free and works with private repositories: it just needs to know who you are. Pick one of the ways below; you only do it once per site.")
            .color(pal.muted),
    );
    ui.add_space(8.0);

    card(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("1 · Sign in with a token (HTTPS)").strong());
        ui.horizontal(|ui| {
            for h in ["github.com", "gitlab.com", "bitbucket.org"] {
                if ui.selectable_label(form.host == h, h).clicked() {
                    form.host = h.to_string();
                }
            }
        });
        egui::Grid::new("access_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Site");
            ui.add(egui::TextEdit::singleline(&mut form.host).desired_width(330.0));
            ui.end_row();
            ui.label("User name");
            ui.add(egui::TextEdit::singleline(&mut form.user).hint_text("your-login").desired_width(330.0));
            ui.end_row();
            ui.label("Token");
            ui.add(egui::TextEdit::singleline(&mut form.token).password(true).hint_text("personal access token").desired_width(330.0));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if let Some((tokens, _)) = access::host_pages(&form.host) {
                ui.hyperlink_to("Create a token on the site ↗", tokens);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !form.host.trim().is_empty() && !form.user.trim().is_empty() && !form.token.trim().is_empty() && form.helper.is_some();
                if ui.add_enabled(ok, accent_button("Save sign-in", pal)).clicked() {
                    acts.push(Action::SaveToken { host: form.host.clone(), user: form.user.clone(), token: form.token.clone() });
                    form.token.clear();
                }
            });
        });
        match &form.helper {
            Some(h) if h.contains("manager") => {
                ui.label(
                    RichText::new("Git Credential Manager keeps the token in the Windows vault. You can also just clone: it opens a browser sign-in the first time.")
                        .size(11.5)
                        .color(pal.muted),
                );
            }
            Some(h) => {
                ui.label(RichText::new(format!("Sign-ins are kept by the \"{h}\" credential helper.")).size(11.5).color(pal.muted));
            }
            None => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("No credential helper is set up, so git can't remember sign-ins.").size(11.5).color(pal.warn));
                    if ui.small_button("Use Git Credential Manager").clicked() {
                        acts.push(Action::UseCredentialManager);
                        form.checked = false;
                    }
                });
            }
        }
    });
    ui.add_space(6.0);

    card(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("2 · Or use an SSH key (git@… addresses)").strong());
        // The most common surprise: the key pushes fine, yet the pull request list says 404.
        ui.label(
            RichText::new("A key only covers fetch, pull and push. Pull requests go through the site's web API, which needs the token of step 1 (or the GitHub CLI: gh auth login).")
                .size(11.5)
                .color(pal.warn),
        );
        match &form.ssh_key {
            Some((name, key)) => {
                let shown = if key.len() > 64 { format!("{}…{}", &key[..40], &key[key.len() - 18..]) } else { key.clone() };
                ui.label(RichText::new(format!("{name}: {shown}")).monospace().size(11.5));
                ui.horizontal(|ui| {
                    if ui.button("Copy public key").clicked() {
                        acts.push(Action::Copy(key.clone()));
                    }
                    if let Some((_, keys)) = access::host_pages(&form.host) {
                        ui.hyperlink_to("Add it to your account ↗", keys);
                    }
                });
            }
            None => {
                ui.label(RichText::new("No SSH key on this computer yet.").color(pal.muted));
                if ui.button("Create an SSH key").clicked() {
                    acts.push(Action::CreateSshKey);
                    form.checked = false;
                }
            }
        }
    });
    ui.add_space(6.0);

    card(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("3 · Check that it works").strong());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut form.test_url).hint_text("https://github.com/you/private-repo.git").desired_width(ui.available_width() - 80.0));
            if ui.add_enabled(!form.test_url.trim().is_empty(), egui::Button::new("Test")).clicked() {
                acts.push(Action::TestAccess(form.test_url.trim().to_string()));
            }
        });
    });

    ui.add_space(10.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("Close").clicked() {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
        }
    });
}

/// Minimize, maximize and close, drawn in the theme since the system frame is hidden.
fn window_buttons(ui: &mut egui::Ui, pal: &Palette) {
    let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
    for kind in 0..3 {
        // Laid out right to left: close, maximize, minimize.
        let (r, resp) = ui.allocate_exact_size(vec2(34.0, 28.0), Sense::click());
        let hover = resp.hovered();
        let p = ui.painter();
        if hover {
            p.rect_filled(r, CornerRadius::same(8), if kind == 0 { pal.removed } else { pal.hover });
        }
        let icon = match kind {
            0 => Icon::Close,
            1 if maximized => Icon::WindowRestore,
            1 => Icon::WindowMaximize,
            _ => Icon::WindowMinimize,
        };
        let color = if hover && kind == 0 { Color32::WHITE } else { pal.text2() };
        icons::paint(p, Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon, color);
        if resp.clicked() {
            let cmd = match kind {
                0 => egui::ViewportCommand::Close,
                1 => egui::ViewportCommand::Maximized(!maximized),
                _ => egui::ViewportCommand::Minimized(true),
            };
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
}

/// Lets the borderless window be resized from its edges and corners.
fn resize_edges(ctx: &egui::Context, window: Rect) {
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let m = 6.0;
    let (l, r, t, b) = (pos.x - window.left() < m, window.right() - pos.x < m, pos.y - window.top() < m, window.bottom() - pos.y < m);
    use egui::{CursorIcon as C, ResizeDirection as D};
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((D::NorthWest, C::ResizeNwSe)),
        (_, true, true, _) => Some((D::NorthEast, C::ResizeNeSw)),
        (true, _, _, true) => Some((D::SouthWest, C::ResizeNeSw)),
        (_, true, _, true) => Some((D::SouthEast, C::ResizeNwSe)),
        (true, ..) => Some((D::West, C::ResizeHorizontal)),
        (_, true, ..) => Some((D::East, C::ResizeHorizontal)),
        (_, _, true, _) => Some((D::North, C::ResizeVertical)),
        (.., true) => Some((D::South, C::ResizeVertical)),
        _ => None,
    };
    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

/// Asks for a folder and opens it as a repository (home button and Ctrl+O).
fn open_folder_dialog(acts: &mut Vec<Action>) {
    if let Some(p) = rfd::FileDialog::new().set_title("Open a repository").pick_folder() {
        acts.push(Action::OpenRepo(p));
    }
}

/// The folder name a clone of `url` gets, as git itself picks it.
fn clone_name(url: &str) -> String {
    url.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or("repo").to_string()
}

/// A frameless icon-and-text button that only shows a background on hover.
fn ghost_link(ui: &mut egui::Ui, pal: &Palette, icon: Icon, text: &str) -> egui::Response {
    let b = egui::Button::image_and_text(icons::image(ui.ctx(), icon, 16.0, pal.text2()), RichText::new(text).size(14.0).color(pal.text))
        .frame_when_inactive(false)
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(0.0, 38.0));
    ui.add(b)
}

/// The recent repositories as one bordered list split by hairlines: name and path, the
/// branch checked out and when HEAD last moved. Returns the path clicked.
fn recent_list(ui: &mut egui::Ui, pal: &Palette, recent: &[String], glances: &std::collections::HashMap<String, (Option<String>, Option<i64>)>) -> Option<String> {
    let mut chosen = None;
    let row_h = 54.0;
    let width = ui.available_width();
    let (outer, _) = ui.allocate_exact_size(vec2(width, row_h * recent.len() as f32), Sense::hover());
    let n = recent.len();
    for (i, r) in recent.iter().enumerate() {
        let row = Rect::from_min_size(pos2(outer.left(), outer.top() + i as f32 * row_h), vec2(width, row_h));
        let resp = ui.interact(row, ui.scope_id().with(("recent", i)), Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            // Rounded only where the row touches the list's corners.
            let top = if i == 0 { 10 } else { 0 };
            let bottom = if i + 1 == n { 10 } else { 0 };
            p.rect_filled(row, CornerRadius { nw: top, ne: top, sw: bottom, se: bottom }, pal.hover);
        }
        if i > 0 {
            p.hline(row.x_range(), row.top(), Stroke::new(1.0, pal.border));
        }
        icons::paint(p, Rect::from_center_size(pos2(row.left() + 26.0, row.center().y), vec2(18.0, 18.0)), Icon::Folder, pal.text2());
        let name = std::path::Path::new(r).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| r.clone());
        let (branch, moved) = glances.get(r).cloned().unwrap_or_default();
        // Right side first, so the name and path know how much room is left.
        let mut right = row.right() - 18.0;
        if let Some(t) = moved {
            let g = p.layout_no_wrap(crate::util::rel_time(t), egui::FontId::proportional(12.5), pal.muted);
            right -= g.size().x;
            p.galley(pos2(right, row.center().y - g.size().y / 2.0), g, pal.muted);
            right -= 24.0;
        }
        if let Some(b) = branch {
            let g = p.layout_no_wrap(b, egui::FontId::proportional(12.0), pal.text2());
            let pill = Rect::from_min_max(pos2(right - g.size().x - 34.0, row.center().y - 12.0), pos2(right, row.center().y + 12.0));
            p.rect(pill, CornerRadius::same(6), pal.panel, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
            icons::paint(p, Rect::from_center_size(pos2(pill.left() + 15.0, pill.center().y), vec2(13.0, 13.0)), Icon::Branch, pal.text2());
            p.galley(pos2(pill.left() + 26.0, pill.center().y - g.size().y / 2.0), g, pal.text2());
            right = pill.left() - 16.0;
        }
        let text_left = row.left() + 50.0;
        let room = (right - text_left).max(40.0);
        for (text, size, color, dy) in [(name, 14.0, pal.text, -9.0), (r.clone(), 12.0, pal.muted, 10.0)] {
            let mut job = egui::text::LayoutJob::simple_singleline(text, egui::FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let g = p.layout_job(job);
            p.galley(pos2(text_left, row.center().y + dy - g.size().y / 2.0), g, color);
        }
        if resp.on_hover_text("Open this repository").clicked() {
            chosen = Some(r.clone());
        }
    }
    ui.painter().rect_stroke(outer, CornerRadius::same(10), Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    chosen
}

/// The account's repositories in a bordered list that scrolls past a few rows, so the recent
/// ones below stay in reach. Returns the address of the one clicked.
fn github_list(ui: &mut egui::Ui, pal: &Palette, repos: &[&HostedRepo], picked: &str) -> Option<String> {
    const ROW_H: f32 = 34.0;
    const MAX_ROWS: f32 = 5.5; // the half row hints that the list goes on
    let mut chosen = None;
    bordered_list(ui, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt("github_repos").max_height(ROW_H * MAX_ROWS).show_rows(ui, ROW_H, repos.len(), |ui, rows| {
            for repo in &repos[rows] {
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &repo.name));
                let p = ui.painter();
                let selected = repo.clone_url == picked;
                if selected || resp.hovered() || resp.has_focus() {
                    p.rect_filled(row, CornerRadius::same(7), if selected { pal.selected } else { pal.hover });
                }
                let icon = if repo.private { Icon::Key } else { Icon::Box };
                icons::paint(p, Rect::from_center_size(pos2(row.left() + 18.0, row.center().y), vec2(16.0, 16.0)), icon, pal.text2());
                // Right side first, so the name knows how much room is left.
                let mut right = row.right() - 14.0;
                let when = repo.pushed.map(crate::util::rel_time);
                for text in [when.as_deref(), repo.private.then_some("Private")].into_iter().flatten() {
                    let g = p.layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), pal.muted);
                    right -= g.size().x;
                    p.galley(pos2(right, row.center().y - g.size().y / 2.0), g, pal.muted);
                    right -= 16.0;
                }
                let left = row.left() + 36.0;
                let mut job = egui::text::LayoutJob::simple_singleline(repo.name.clone(), egui::FontId::proportional(13.5), pal.text);
                job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(40.0));
                let g = p.layout_job(job);
                p.galley(pos2(left, row.center().y - g.size().y / 2.0), g, pal.text);
                if resp.on_hover_text("Fill in its address above").clicked() {
                    chosen = Some(repo.clone_url.clone());
                }
            }
        });
    });
    chosen
}

/// Height of the title bar (Vemark: 40) and of the tabs standing on its bottom edge (32).
const TITLE_H: f32 = 40.0;
const TAB_H: f32 = 32.0;
/// A tab's width besides its name: padding, folder icon, gap, close cross.
const TAB_CHROME_W: f32 = 12.0 + 16.0 + 8.0 + 8.0 + 20.0 + 6.0;
/// The narrowest a tab gets when many are open: just its folder icon.
const MIN_TAB_W: f32 = 30.0;
/// The "+" button after the tabs.
const PLUS_W: f32 = 34.0;

/// Widths for items wanting `natural` widths in `room`: the widest are cut first, down to
/// a shared cap, so short names keep their full width as long as possible. Never below
/// `min`, even if the row then overflows.
pub(crate) fn fit_widths(natural: &[f32], room: f32, min: f32) -> Vec<f32> {
    if natural.iter().sum::<f32>() <= room {
        return natural.to_vec();
    }
    let mut sorted = natural.to_vec();
    sorted.sort_by(f32::total_cmp);
    // Find the cap: the items below it keep their width, the rest share what is left.
    let mut left = room;
    let mut cap = min;
    for (k, &w) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - k) as f32;
        if w > share {
            cap = share;
            break;
        }
        left -= w;
    }
    natural.iter().map(|&w| w.min(cap).max(min)).collect()
}

/// One labelled ribbon group: its controls on a row, the name centred under them, and a
/// hairline on its right that separates it from the next group.
fn ribbon_group<R>(ui: &mut egui::Ui, pal: &Palette, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let row = ui.horizontal(|ui| {
            ui.set_min_height(RIBBON_ROW_H);
            ui.spacing_mut().item_spacing.x = 2.0;
            add(ui)
        });
        let w = row.response.rect.width();
        let (r, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
        ui.painter().text(pos2(r.center().x, r.top() + 9.0), Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), pal.muted);
        row.inner
    });
    let r = inner.response.rect;
    let (sep, _) = ui.allocate_exact_size(vec2(17.0, r.height()), Sense::hover());
    ui.painter().vline(sep.center().x, (r.top() + 6.0)..=(r.bottom() - 6.0), Stroke::new(1.0, pal.border));
    inner.inner
}

/// Cancel / confirm buttons at the bottom of a dialog. Returns true when confirmed.
pub(crate) fn footer(ui: &mut egui::Ui, pal: &Palette, confirm: &str, enabled: bool) -> bool {
    ui.add_space(10.0);
    let mut confirmed = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            confirmed = ui.add_enabled(enabled, accent_button(confirm, pal)).clicked();
            if ui.button("Cancel").clicked() {
                ui.data_mut(|d| d.insert_temp(egui::Id::unique("dialog_cancel"), true));
            }
        });
    });
    confirmed
}
