//! The two rings are interactive, including during the opening sweep.
mod actions;
pub(super) mod drives;
pub(super) mod loader;
pub(super) use paint::field;
mod mesh;
mod motion;
mod paint;
pub(super) mod radial;
#[cfg(test)]
mod tests;

pub(crate) use actions::{Action, Menu};
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Ui, Vec2};
use motion::Motion;
pub(crate) use paint::install;
use std::time::Duration;

const CLOSE: f32 = 0.17;
const PULSE: f32 = 0.55;

#[derive(Default)]
pub(crate) struct Dial {
    motion: Motion,
    opened: Option<f64>,
    closing: Option<f64>,
    pending: Option<Action>,
    gesture: bool,
    entered: bool,
}

#[derive(Default)]
struct Input {
    point: Option<Vec2>,
    pressed: bool,
    released: bool,
    down: bool,
    activate: bool,
    cancel: bool,
    focused: bool,
}
impl Dial {
    pub fn visible(&self) -> bool {
        self.opened.is_some()
    }
    pub fn open(&mut self, now: f64) {
        if self.visible() {
            return;
        }
        self.motion = Motion::default();
        self.opened = Some(now);
        self.closing = None;
        self.entered = false;
        self.gesture = false;
    }
    pub fn dismiss(&mut self, now: f64) {
        if self.visible() {
            self.pending = None;
            self.closing.get_or_insert(now);
        }
    }
    fn close(&mut self, now: f64, menu: &Menu) {
        self.closing = Some(now);
        self.gesture = false;
        if let Some((slot, sub)) = self.motion.selection {
            let item = &menu.items()[slot];
            self.pending = Some(sub.map_or(item.main, |i| item.options[i]));
        }
    }

    fn advance(&mut self, now: f64, input: Input, menu: &Menu) -> Option<Action> {
        if let Some(end) = self.closing {
            if now - end >= CLOSE as f64 && self.visible() {
                self.opened = None;
                return self.pending.take();
            }
        }
        let begin = self.opened?;
        if self.closing.is_some() {
            return None;
        }
        if input.cancel || !input.focused {
            self.dismiss(now);
            return None;
        }
        self.motion.tick(now);
        if let Some(point) = input.point {
            // Space or a toolbar click can originate far outside the wheel.
            // Wait for an intentional movement into the dial.
            if point.length() <= 195. || input.pressed || self.gesture {
                self.entered = true;
            }
            if self.entered && (now - begin >= 0.14 || input.released || input.pressed) {
                if point.length() > 78. && input.down {
                    self.gesture = true;
                }
                // An expanding sector can move its neighbour under a
                // stationary pointer. Re-evaluate the animated hit areas.
                self.motion.point(point, now);
            }
            if input.pressed {
                if point.length() > 275. {
                    self.dismiss(now);
                } else {
                    self.gesture = true;
                }
            }
        } else {
            self.motion.select(None, now);
            if input.released {
                self.dismiss(now);
                return None;
            }
        }
        if input.activate && self.motion.selection.is_some() {
            self.close(now, menu);
        } else if input.released && self.gesture {
            self.gesture = false;
            // Returning to the hub cancels the current gesture.
            if self.motion.selection.is_some() || input.point.is_none_or(|v| v.length() > 78.) {
                self.close(now, menu);
            } else {
                self.dismiss(now);
            }
        }
        None
    }

    pub fn show(&mut self, ui: &mut Ui, menu: &Menu, dark: bool) -> Option<Action> {
        let rect = ui.max_rect();
        let (center, scale) = frame(rect);
        ui.interact(
            rect,
            ui.make_persistent_id("tools-dial"),
            Sense::click_and_drag(),
        );
        let (now, input) = ui.input(|i| {
            let p = &i.pointer;
            let point = p
                .interact_pos()
                .filter(|pos| rect.contains(*pos))
                .map(|pos| (pos - center) / scale);
            (
                i.time,
                Input {
                    point,
                    pressed: p.primary_pressed(),
                    released: p.primary_released(),
                    down: p.primary_down(),
                    activate: i.key_pressed(egui::Key::Enter),
                    cancel: p.secondary_pressed() || (p.primary_pressed() && point.is_none()),
                    focused: i.focused,
                },
            )
        });
        let pointer = input
            .point
            .filter(|v| input.focused && v.length() < 270. && ui.rect_contains_pointer(rect));
        let clicked = self.advance(now, input, menu);
        if !self.visible() {
            // Re-layout navigation, search and chart in the same frame.
            ui.ctx().request_discard("return to chart");
            ui.ctx().request_repaint();
            return clicked;
        }
        if pointer.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        ui.ctx().request_repaint();
        paint::draw(ui, self, menu, dark, now, pointer);
        clicked
    }
}

// Tint the final gradient, preserving the alpha of the opening sweep and soft edges.
fn hover_tint(base: Color32, dark: bool, strength: f32) -> Color32 {
    let tint = if dark { Color32::WHITE } else { Color32::BLACK };
    base.lerp_to_gamma(tint.gamma_multiply_u8(base.a()), 0.30 * strength)
}

fn light_time(p: &egui::Painter) -> f32 {
    let ctx = p.ctx();
    let (focused, time) = ctx.input(|i| (i.focused, i.time));
    if focused {
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    (time % 600.) as f32
}

pub(super) fn button_hover(ui: &Ui, rect: Rect) {
    let fill = if ui.visuals().dark_mode {
        Color32::WHITE.gamma_multiply_u8(18)
    } else {
        Color32::from_black_alpha(15)
    };
    let p = ui.painter();
    p.rect_filled(rect, (0.5 * rect.height()).round() as u8, fill);
    mesh::capsule_halo(p, rect, 1., light_time(p), 0.68);
}

pub(super) fn segment_hint(ui: &Ui, content: impl FnOnce(&mut Ui, &crate::theme::Palette)) {
    use crate::theme::Palette;
    use egui::{vec2, Align, Align2, Area, Frame, Margin, Order};

    let Some(cursor) = ui.input(|i| i.pointer.hover_pos().filter(|_| !i.pointer.any_down())) else {
        return;
    };
    let screen = ui.ctx().screen_rect().shrink(6.);
    let mut palette = if ui.visuals().dark_mode {
        Palette::light()
    } else {
        Palette::dark()
    };
    palette.text_muted = palette.text.lerp_to_gamma(palette.surface, 0.28);
    // Leave room for the custom hand and flip before the card hits a window edge.
    let left = screen.right() - cursor.x < 250.;
    let room = if left {
        cursor.x - screen.left()
    } else {
        screen.right() - cursor.x
    };
    let width = (room - 50.).clamp(120., 320.);
    let above = cursor.y + 150. > screen.bottom();
    let pivot = Align2([
        if left { Align::Max } else { Align::Min },
        if above { Align::Max } else { Align::Min },
    ]);
    let offset = vec2(
        if left { -16. } else { 24. },
        if above { -16. } else { 16. },
    );
    Area::new(ui.id().with("segment-hint"))
        .order(Order::Tooltip)
        .interactable(false)
        .fade_in(false)
        .pivot(pivot)
        .fixed_pos(cursor + offset)
        .constrain_to(screen)
        .default_size(vec2(width + 26., 90.))
        .show(ui.ctx(), |ui| {
            Frame::NONE
                .fill(palette.surface)
                .corner_radius(10)
                .inner_margin(Margin::symmetric(13, 10))
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    content(ui, &palette);
                });
        });
}

pub(super) fn ring(p: &egui::Painter, center: Pos2, radius: f32) {
    mesh::halo(
        p,
        center,
        radius,
        1.,
        light_time(p),
        (radius / 32.).clamp(0.68, 1.),
    );
}

fn frame(rect: Rect) -> (Pos2, f32) {
    let scale = (rect.area() / 800_000.)
        .sqrt()
        .min(rect.width() / 635.)
        .min(rect.height() / 769.)
        .clamp(0.35, 1.32);
    (rect.center() - egui::vec2(0., rect.height() * 0.012), scale)
}
