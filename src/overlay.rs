//! The loading overlay. While an operation that changes the repository runs, the window
//! under the title bar is locked: it fades into a blurred picture of itself, with a card
//! saying what runs and, when git reports how far it is, a progress bar.
//!
//! What counts as blocking is decided by the app (`VegitApp::blocking`); this module only
//! locks the input and draws. The title bar stays live so the window can still be moved,
//! minimised or closed.

use std::sync::{Arc, Mutex};

use eframe::egui::{self, pos2, vec2, Align2, Color32, ColorImage, CornerRadius, Rect, Sense, Stroke};

use crate::git::Progress;
use crate::theme::Palette;

/// Quick operations (staging a file) end before this and never flash the overlay; the
/// input is locked from the first frame all the same, so a double click can't run twice.
const SHOW_AFTER: f64 = 0.15;
/// Length of the fade in and out.
const FADE: f64 = 0.18;
/// After this long, the card offers to unlock the window while the operation goes on.
const OFFER_UNLOCK_AFTER: f64 = 8.0;
/// The window picture is shrunk by this factor before blurring; the GPU's linear
/// filtering then spreads it back, which is most of the blur for free.
const SHRINK: usize = 6;

#[derive(Default)]
pub struct Overlay {
    /// When the current blocking operation was first seen.
    since: Option<f64>,
    /// The user chose to keep working while a long operation runs: unlocked until it ends.
    dismissed: bool,
    /// A picture of the window was asked for and is on its way.
    requested: bool,
    /// Filled by the screenshot callback, which runs outside the frame.
    incoming: Arc<Mutex<Option<ColorImage>>>,
    /// The blurred window, and when it arrived (start of the fade in).
    blurred: Option<(egui::TextureHandle, f64)>,
    /// When the operation ended (start of the fade out), and what the card said then.
    ended: Option<(f64, String, Option<Progress>)>,
    last: Option<(String, Option<Progress>)>,
}

impl Overlay {
    /// Call at the start of the frame, before any widget reads the input. Returns whether
    /// the window is locked; when it is, keys, text and wheel scrolling are dropped.
    pub fn begin_frame(&mut self, ctx: &egui::Context, blocking: Option<(String, Option<Progress>)>) -> bool {
        let now = ctx.input(|i| i.time);
        match blocking {
            Some(what) => {
                self.since.get_or_insert(now);
                self.ended = None;
                self.last = Some(what);
            }
            None => {
                if self.since.take().is_some() {
                    if let Some((title, progress)) = self.last.take() {
                        self.ended = Some((now, title, progress));
                    }
                }
                self.dismissed = false;
                self.requested = false;
            }
        }
        let locked = self.locked();
        if locked {
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Ime(_) | egui::Event::MouseWheel { .. })
                });
                i.smooth_scroll_delta = egui::Vec2::ZERO;
            });
        }
        locked
    }

    /// The window is locked by a running operation (and the user did not unlock it).
    pub fn locked(&self) -> bool {
        self.since.is_some() && !self.dismissed
    }

    /// Call last in the frame: blocks the pointer over `content` and draws the overlay.
    pub fn paint(&mut self, ctx: &egui::Context, content: Rect, pal: &Palette) {
        let now = ctx.input(|i| i.time);
        if let Some(image) = self.incoming.lock().ok().and_then(|mut i| i.take()) {
            // Arrives once per lock; a late one (operation already over) is simply dropped.
            if self.since.is_some() {
                self.blurred = Some((ctx.load_texture("loading-overlay", image, egui::TextureOptions::LINEAR), now));
            }
        }
        // Fade out after the end, then let go of the picture.
        let (alpha, title, progress) = match (&self.since, &self.ended) {
            (Some(since), _) if !self.dismissed => {
                if now - since < SHOW_AFTER {
                    ctx.request_repaint();
                    return;
                }
                self.request_picture(ctx);
                let Some((_, at)) = &self.blurred else {
                    ctx.request_repaint();
                    return self.block_pointer(ctx, content);
                };
                let (title, progress) = self.last.clone().unwrap_or_default();
                (ease(((now - at) / FADE) as f32), title, progress)
            }
            (None, Some((at, title, progress))) if self.blurred.is_some() => {
                let t = ((now - at) / FADE) as f32;
                if t >= 1.0 {
                    self.blurred = None;
                    self.ended = None;
                    return;
                }
                (1.0 - ease(t), title.clone(), progress.clone())
            }
            _ => {
                // Unlocked by the user, or nothing ran long enough to show: drop the picture.
                self.blurred = None;
                self.ended = None;
                return;
            }
        };
        if alpha < 1.0 {
            ctx.request_repaint();
        }
        let since = self.since;
        let mut unlock = false;
        egui::Area::new(egui::Id::unique("loading_overlay"))
            .order(egui::Order::Tooltip)
            .fixed_pos(content.min)
            .interactable(self.since.is_some())
            .show(ctx, |ui| {
                if self.since.is_some() {
                    ui.allocate_rect(Rect::from_min_size(content.min, content.size()), Sense::click_and_drag());
                }
                let p = ui.painter();
                if let Some((tex, _)) = &self.blurred {
                    // Only the part under the title bar: the picture covers the whole window.
                    let screen = ctx.content_rect();
                    let uv = Rect::from_min_max(
                        pos2((content.left() - screen.left()) / screen.width(), (content.top() - screen.top()) / screen.height()),
                        pos2((content.right() - screen.left()) / screen.width(), (content.bottom() - screen.top()) / screen.height()),
                    );
                    p.image(tex.id(), content, uv, Color32::WHITE.gamma_multiply(alpha));
                }
                p.rect_filled(content, CornerRadius::ZERO, pal.canvas.gamma_multiply(0.35 * alpha));
                let offer = since.is_some_and(|s| now - s > OFFER_UNLOCK_AFTER);
                unlock = card(ui, content, pal, alpha, &title, progress.as_ref(), offer);
            });
        if unlock {
            self.dismissed = true;
        }
    }

    /// Keeps the pointer off the window while the picture is on its way.
    fn block_pointer(&self, ctx: &egui::Context, content: Rect) {
        egui::Area::new(egui::Id::unique("loading_overlay"))
            .order(egui::Order::Tooltip)
            .fixed_pos(content.min)
            .show(ctx, |ui| {
                ui.allocate_rect(content, Sense::click_and_drag());
            });
    }

    /// Asks once per lock for a picture of the window, blurred off the frame.
    fn request_picture(&mut self, ctx: &egui::Context) {
        if self.requested || self.blurred.is_some() {
            return;
        }
        self.requested = true;
        let incoming = self.incoming.clone();
        let ctx2 = ctx.clone();
        ctx.request_screenshot(move |image| {
            let small = blur(&image);
            if let Ok(mut slot) = incoming.lock() {
                *slot = Some(small);
            }
            ctx2.request_repaint();
        });
    }
}

/// The card in the middle of the locked area. Returns true when "Keep working" is clicked.
fn card(ui: &mut egui::Ui, content: Rect, pal: &Palette, alpha: f32, title: &str, progress: Option<&Progress>, offer_unlock: bool) -> bool {
    let width = 340.0;
    let height = 64.0 + if progress.is_some() { 34.0 } else { 0.0 } + if offer_unlock { 26.0 } else { 0.0 };
    let rect = Rect::from_center_size(content.center(), vec2(width, height));
    let p = ui.painter();
    let shadow = egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha((50.0 * alpha) as u8) };
    p.add(shadow.as_shape(rect, CornerRadius::same(12)));
    p.rect(rect, CornerRadius::same(12), pal.panel.gamma_multiply(alpha), Stroke::new(1.0, pal.border.gamma_multiply(alpha)), egui::StrokeKind::Inside);

    let inner = rect.shrink2(vec2(20.0, 18.0));
    // Spinner and title on the first line.
    let spin = Rect::from_center_size(pos2(inner.left() + 9.0, inner.top() + 14.0), vec2(18.0, 18.0));
    spinner(p, spin, pal.accent.gamma_multiply(alpha), ui.input(|i| i.time) as f32);
    let title_font = egui::FontId::proportional(15.0);
    let mut job = egui::text::LayoutJob::simple_singleline(sentence(title), title_font, pal.text.gamma_multiply(alpha));
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width() - 30.0);
    let g = ui.painter().layout_job(job);
    p.galley(pos2(inner.left() + 30.0, spin.center().y - g.size().y / 2.0), g, pal.text);
    ui.ctx().request_repaint();

    let mut y = inner.top() + 40.0;
    if let Some(pr) = progress {
        let small = egui::FontId::proportional(12.0);
        p.text(pos2(inner.left(), y), Align2::LEFT_CENTER, &pr.phase, small.clone(), pal.muted.gamma_multiply(alpha));
        p.text(pos2(inner.right(), y), Align2::RIGHT_CENTER, format!("{:.0} %", pr.fraction * 100.0), small, pal.text2().gamma_multiply(alpha));
        y += 16.0;
        let track = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), 6.0));
        p.rect_filled(track, CornerRadius::same(3), pal.canvas.gamma_multiply(alpha));
        let fill = Rect::from_min_size(track.min, vec2(track.width() * pr.fraction, track.height()));
        p.rect_filled(fill, CornerRadius::same(3), pal.accent.gamma_multiply(alpha));
        y += 18.0;
    }
    if offer_unlock {
        let r = Rect::from_min_size(pos2(inner.left() - 6.0, y - 4.0), vec2(170.0, 24.0));
        let resp = ui.interact(r, ui.scope_id().with("keep_working"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(6), pal.hover);
        }
        ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, "Keep working meanwhile", egui::FontId::proportional(12.5), pal.accent_ink.gamma_multiply(alpha));
        return resp.on_hover_text("Unlock the window; the operation goes on and reports when it ends").clicked();
    }
    false
}

/// The card's title for an operation label: the network ones read as what is happening.
fn sentence(label: &str) -> String {
    let doing = match label {
        "Clone" => "Cloning",
        "Pull" => "Pulling",
        "Push" => "Pushing",
        "Fetch" => "Fetching",
        other => other,
    };
    format!("{doing}…")
}

/// A three-quarter ring turning once a second.
fn spinner(p: &egui::Painter, rect: Rect, color: Color32, time: f32) {
    let c = rect.center();
    let r = rect.width() / 2.0 - 1.5;
    let start = time * std::f32::consts::TAU;
    let points: Vec<egui::Pos2> = (0..=24).map(|k| start + k as f32 / 24.0 * std::f32::consts::TAU * 0.75).map(|a| c + vec2(a.cos(), a.sin()) * r).collect();
    p.add(egui::Shape::line(points, Stroke::new(2.0, color)));
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// Shrinks the picture by [`SHRINK`] (averaging each block) and softens it with two box
/// passes, so the stretched texture reads as a blur rather than as big pixels.
pub fn blur(image: &ColorImage) -> ColorImage {
    let [w, h] = image.size;
    let (sw, sh) = ((w / SHRINK).max(1), (h / SHRINK).max(1));
    let mut small = vec![[0f32; 3]; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let mut acc = [0f32; 3];
            let mut n = 0.0;
            for yy in y * SHRINK..((y + 1) * SHRINK).min(h) {
                for xx in x * SHRINK..((x + 1) * SHRINK).min(w) {
                    let c = image.pixels[yy * w + xx];
                    acc[0] += c.r() as f32;
                    acc[1] += c.g() as f32;
                    acc[2] += c.b() as f32;
                    n += 1.0;
                }
            }
            small[y * sw + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
    for _ in 0..2 {
        small = box_pass(&small, sw, sh, true);
        small = box_pass(&small, sw, sh, false);
    }
    let pixels = small.iter().map(|c| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8)).collect();
    ColorImage::new([sw, sh], pixels)
}

/// One box blur pass of radius 2 along rows (`horizontal`) or columns, edges clamped.
fn box_pass(src: &[[f32; 3]], w: usize, h: usize, horizontal: bool) -> Vec<[f32; 3]> {
    const R: isize = 2;
    let mut out = vec![[0f32; 3]; src.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 3];
            for d in -R..=R {
                let (xx, yy) = if horizontal { ((x as isize + d).clamp(0, w as isize - 1) as usize, y) } else { (x, (y as isize + d).clamp(0, h as isize - 1) as usize) };
                let c = src[yy * w + xx];
                acc[0] += c[0];
                acc[1] += c[1];
                acc[2] += c[2];
            }
            let n = (2 * R + 1) as f32;
            out[y * w + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
    out
}
