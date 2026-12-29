use super::{
    actions::Item,
    mesh::{halo, Wedge},
    motion::{ease, reveal, Selection},
    *,
};
use egui::{
    emath::Rot2, epaint::TextShape, vec2, Color32 as Color, FontFamily, FontId, Mesh, Painter,
    Stroke, StrokeKind,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
const INK: Color = Color::from_rgb(12, 15, 22);
const MUTED: Color = Color::from_rgb(68, 76, 90);
const PEARL: Color = Color::from_rgb(229, 233, 241);
const SHELL: Color = Color::from_rgb(18, 21, 27);

pub(crate) fn install(fonts: &mut egui::FontDefinitions) {
    let mut names = fonts.families[&FontFamily::Proportional].clone();
    #[cfg(windows)]
    if let Some(data) = std::env::var_os("SystemRoot")
        .and_then(|p| std::fs::read(std::path::PathBuf::from(p).join("Fonts/seguisb.ttf")).ok())
    {
        fonts.font_data.insert(
            "segoe-semibold".into(),
            egui::FontData::from_owned(data).into(),
        );
        names.insert(0, "segoe-semibold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name("dial".into()), names);
}

pub(in crate::ui) fn field(p: &Painter, rect: Rect, center: Pos2, dark: bool) {
    let (a, b) = if dark {
        (Color::from_rgb(36, 39, 47), Color::from_rgb(18, 20, 26))
    } else {
        (Color::WHITE, Color::from_rgb(240, 243, 248))
    };
    let radius = rect.size().length() * 0.53;
    let mut m = Mesh::default();
    const N: u32 = 48;
    m.colored_vertex(center, a);
    for (row, (r, w)) in [(0.29, 0.), (0.6, 0.22), (0.84, 0.65), (1., 1.)]
        .into_iter()
        .enumerate()
    {
        let start = 1 + row as u32 * N;
        for j in 0..N {
            m.colored_vertex(
                center + Vec2::angled(TAU * j as f32 / N as f32) * radius * r,
                a.lerp_to_gamma(b, w),
            );
            let n = start + (j + 1) % N;
            let k = start + j;
            if row == 0 {
                m.add_triangle(0, k, n);
            } else {
                m.add_triangle(k - N, k, n);
                m.add_triangle(k - N, n, n - N);
            }
        }
    }
    p.add(m);
}

#[derive(Clone, Copy)]
struct Canvas<'a> {
    p: &'a Painter,
    c: Pos2,
    s: f32,
    time: f32,
    dark: bool,
}
impl Canvas<'_> {
    fn ink(&self) -> Color {
        if self.dark {
            Color::WHITE
        } else {
            INK
        }
    }
    fn muted(&self) -> Color {
        if self.dark {
            Color::from_rgb(193, 201, 217)
        } else {
            MUTED
        }
    }
    fn pos(&self, v: Vec2) -> Pos2 {
        self.c + v * self.s
    }

    // egui rotates about the top left. Move that pivot so the actual center
    // stays on its polar track as the label turns.
    fn label(&self, center: Vec2, text: &str, size: f32, width: f32, angle: f32, color: Color) {
        if color.a() == 0 {
            return;
        }
        let make = |sz: f32| {
            self.p.layout_no_wrap(
                text.to_owned(),
                FontId::new(sz, FontFamily::Name("dial".into())),
                color,
            )
        };
        let mut galley = make(size * self.s);
        if galley.size().x > width * self.s {
            galley = make(size * self.s * width * self.s / galley.size().x);
        }
        let pos = self.pos(center) - Rot2::from_angle(angle) * (galley.size() * 0.5);
        self.p
            .add(TextShape::new(pos, galley, color).with_angle(angle));
    }
    fn pill(&self, icon: &str, title: &str, opacity: f32, zoom: f32, pulse: f32) {
        if opacity <= 0. {
            return;
        }
        let c = Self {
            s: self.s * zoom,
            ..*self
        };
        let s = c.s;
        let capsule = |offset: Vec2, w, h| Rect::from_center_size(c.pos(offset), vec2(w, h) * s);
        if pulse > 0. && pulse < 1. {
            let t = ease(pulse);
            self.p.rect_stroke(
                capsule(Vec2::ZERO, 282. + 100. * t, 80. + 100. * t),
                95,
                Stroke::new(
                    s,
                    Color::from_rgb(71, 185, 239).gamma_multiply(0.57 * (1. - pulse)),
                ),
                StrokeKind::Middle,
            );
        }
        for (y, pad, alpha) in [(4., 4., 0.035), (3., 2., 0.065), (2., 1., 0.1)] {
            self.p.rect_filled(
                capsule(vec2(0., y), 282. + pad, 80. + pad),
                60,
                INK.gamma_multiply(opacity * alpha),
            );
        }
        self.p.rect(
            capsule(Vec2::ZERO, 282., 80.),
            60,
            Color::WHITE.gamma_multiply(opacity),
            Stroke::new(1.2 * s, Color::from_gray(207).gamma_multiply(opacity)),
            StrokeKind::Inside,
        );
        self.p.rect_filled(
            capsule(Vec2::ZERO, 274., 72.),
            60,
            SHELL.gamma_multiply(opacity),
        );
        let ring = vec2(-101., 0.);
        halo(self.p, c.pos(ring), 24.5 * s, opacity, self.time, s);
        self.p
            .circle_filled(c.pos(ring), 24.1 * s, SHELL.gamma_multiply(opacity));
        let white = Color::WHITE.gamma_multiply(opacity);
        c.label(ring, icon, 23., 25., 0., white);
        let title_w = (title.chars().count() as f32 * 11.0).min(100.);
        c.label(vec2(-62. + title_w * 0.5, 0.), title, 21., 107., 0., white);
        let key = vec2(85., 0.);
        self.p.rect(
            capsule(key, 70., 30.),
            35,
            Color::from_rgb(35, 38, 44).gamma_multiply(opacity),
            Stroke::new(s, Color::from_rgb(62, 66, 72).gamma_multiply(opacity)),
            StrokeKind::Inside,
        );
        c.label(
            key,
            "Space",
            14.,
            57.,
            0.,
            Color::from_rgb(224, 229, 241).gamma_multiply(opacity),
        );
    }

    fn wedge(&self, angle: f32, span: f32, radii: [f32; 2], active: bool, light: f32, alpha: f32) {
        let (fill, edge) = if self.dark {
            (Color::from_rgb(63, 69, 82), Color::from_rgb(78, 85, 100))
        } else {
            (PEARL, Color::from_rgb(218, 223, 231))
        };
        let tint = |color| {
            if active {
                super::hover_tint(color, self.dark, 1.)
            } else {
                color
            }
        };
        Wedge {
            center: self.c,
            angle,
            span,
            inner: radii[0] * self.s,
            outer: radii[1] * self.s,
            corner: if radii[0] > 180. { 11. } else { 16. } * self.s,
        }
        .paint(
            self.p,
            tint(fill).gamma_multiply(alpha),
            tint(edge).gamma_multiply(alpha),
            light * alpha,
            self.time,
            self.s,
        );
    }

    fn primary(&self, d: &Dial, i: usize, item: &Item, age: f32, alpha: f32) {
        let b = &d.motion.bands()[i];
        let k = reveal(age, i);
        if k < 0.015 {
            return;
        }
        let active = d.motion.selection.is_some_and(|(slot, _)| slot == i);
        let show = if active {
            let group_age = age - (d.motion.resized - d.opened.unwrap_or_default()) as f32;
            ease(group_age / 0.11)
        } else {
            0.
        };
        let a = b.angle;
        let radial = Vec2::angled(a);
        let radius = (b.outer + b.inner) * 0.5;
        let r = radius * (0.76 + 0.24 * k);
        let half = (b.outer - b.inner) * 0.5 * k;
        let alpha = alpha * k;
        self.wedge(
            a,
            (b.span - 7. / radius) * k,
            [r - half, r + half],
            active,
            if active && d.motion.branch.is_none() {
                1.
            } else {
                0.
            },
            alpha,
        );
        if k < 0.38 {
            return;
        }
        let angle = upright(a);
        let turn = angle * show;
        let dir = Vec2::angled(angle);
        let color = if active { INK } else { self.ink() };
        let width = (item.label.chars().count() as f32 * 10.6).min(107.);
        let center = radial * r;
        let size = if active {
            25.
        } else {
            (b.span * radius * 0.45).clamp(17., 24.)
        };
        self.label(
            center - dir * ((width * 0.5 + 5.) * show),
            item.icon,
            size,
            28.,
            turn,
            color.gamma_multiply(alpha),
        );
        if active {
            self.label(
                center + dir * 16.,
                item.label,
                19.5,
                113.,
                angle,
                color.gamma_multiply(show * alpha),
            );
        }
    }
    fn branch(&self, d: &Dial, menu: &Menu, items: &[Item; 8], age: f32, alpha: f32) {
        let Some(slot) = d.motion.branch else { return };
        let b = d.motion.bands()[slot];
        for j in 0..3 {
            let a = b.angle + b.span * (j as f32 - 1.) / 3.;
            let active = d.motion.selection == Some((slot, Some(j)));
            let k = ease((age - d.branch_age_offset() - (j as f32 - 1.).abs() * 0.014) / 0.12);
            if k < 0.01 {
                continue;
            }
            let inside = b.outer + 7.;
            let outside = inside + 48. * k;
            let center = Vec2::angled(a) * (inside + outside) * 0.5;
            self.wedge(
                a,
                (b.span / 3. - 0.027) * k,
                [inside, outside],
                active,
                if active { 1. } else { 0. },
                alpha * k,
            );
            let color = if active { INK } else { self.ink() };
            let caption = menu.caption(items[slot].options[j]);
            self.label(
                center,
                &caption.name,
                17.,
                88.,
                upright(a),
                color.gamma_multiply(k * alpha),
            );
        }
    }
}

fn upright(a: f32) -> f32 {
    (a + PI).rem_euclid(PI) - FRAC_PI_2
}
impl Dial {
    fn branch_age_offset(&self) -> f32 {
        (self.motion.branch_at - self.opened.unwrap_or_default()) as f32
    }
    fn motion_age_offset(&self) -> f32 {
        (self.motion.changed - self.opened.unwrap_or_default()) as f32
    }
}

impl Canvas<'_> {
    fn core(&self, d: &Dial, menu: &Menu, items: &[Item; 8], age: f32, opacity: f32) {
        let k = ease(age / 0.14);
        let r = 90. * self.s * (0.9 + 0.1 * k);
        let alpha = k * opacity;
        let center = self.pos(d.motion.pull * 0.56);
        let fill = if self.dark {
            Color::from_rgb(42, 45, 53)
        } else {
            Color::WHITE
        };
        let edge = if self.dark {
            Color::from_rgb(77, 81, 94)
        } else {
            Color::from_rgb(224, 226, 232)
        };
        self.p.circle_filled(
            center + vec2(0., 1.4) * self.s,
            r + 0.8,
            INK.gamma_multiply(0.055 * alpha),
        );
        self.p.circle(
            center,
            r,
            fill.gamma_multiply(alpha),
            Stroke::new(1. * self.s, edge.gamma_multiply(alpha)),
        );
        let clip = Rect::from_center_size(center, vec2(1.76, 1.05) * r);
        let painter = self.p.with_clip_rect(clip.intersect(self.p.clip_rect()));
        let t = ease((age - d.motion_age_offset()) / 0.145);
        let step = |s: Selection| {
            s.map_or(-1, |(i, sub)| {
                i as i32 * 4 + sub.map_or(0, |v| v as i32 + 1)
            })
        };
        let dir = if step(d.motion.previous) < step(d.motion.selection) {
            1.
        } else {
            -1.
        };
        let paint = |s: Selection, x: f32| {
            let a = alpha * (1. - x.abs().powi(3));
            let angle = x * 0.34;
            let c = Canvas {
                p: &painter,
                c: center + d.motion.pull * 0.32 * self.s + vec2(165. * x, 18. * x * x) * self.s,
                ..*self
            };
            if let Some((i, sub)) = s {
                let cap = menu.caption(sub.map_or(items[i].main, |j| items[i].options[j]));
                c.label(
                    vec2(0., -14.),
                    &cap.name,
                    50.,
                    138.,
                    angle,
                    c.ink().gamma_multiply(a),
                );
                c.label(
                    vec2(0., 20.),
                    cap.detail,
                    14.,
                    137.,
                    angle,
                    c.muted().gamma_multiply(a),
                );
            } else {
                c.label(
                    Vec2::ZERO,
                    menu.tr("Куда?", "Where to?"),
                    27.,
                    142.,
                    angle,
                    c.ink().gamma_multiply(a),
                );
            }
        };
        if t < 1. {
            paint(d.motion.previous, -dir * t);
        }
        paint(d.motion.selection, dir * (1. - t));
    }
}

// The tip is the hotspot. Draw the silhouette in layers so the white
// outline remains legible over both pearl and black sectors at any DPI.
pub(super) fn hand(p: &Painter, tip: Pos2, scale: f32) {
    let s = scale.clamp(0.75, 1.15);
    let at = |x, y| tip + vec2(x, y) * s;
    for (shift, border, color) in [
        (2., 2., Color::from_black_alpha(27)),
        (0., 1.3, Color::WHITE),
        (0., 0., INK),
    ] {
        let r = (2.4 + border) * s;
        let stroke = |from, to| {
            p.line_segment([from, to], Stroke::new(2. * r, color));
            p.circle_filled(from, r, color);
            p.circle_filled(to, r, color);
        };
        for (x, top) in [(0., 2.), (5.4, 8.), (10.8, 9.5), (16.2, 12.)] {
            stroke(at(x, top + shift), at(x, 19. + shift));
        }
        stroke(at(-8., 13. + shift), at(3., 24. + shift));
        p.rect_filled(
            Rect::from_min_max(
                at(-2.4 - border, 12. + shift - border),
                at(18.6 + border, 27. + shift + border),
            ),
            ((7. + border) * s).round() as u8,
            color,
        );
    }
    for (x, y) in [(2.7, 6.), (8.1, 8.), (13.5, 10.)] {
        p.line_segment([at(x, y), at(x, y + 4.)], Stroke::new(s, Color::WHITE));
    }
}

pub(super) fn draw(ui: &Ui, d: &Dial, menu: &Menu, dark: bool, now: f64, hover: Option<Vec2>) {
    let rect = ui.max_rect();
    let (c, s) = frame(rect);
    let p = ui.painter();
    let time = (now % 600.) as f32;
    let base = Canvas {
        p,
        c,
        s,
        time,
        dark,
    };
    field(p, rect, c, dark);
    let items = menu.items();
    let elapsed = d.closing.map(|t| (now - t) as f32);
    let mut opacity = 1.;
    let mut zoom = 1.;
    let mut hint = menu.tr("Выберите команду.", "Choose a command.").to_owned();
    if let Some(start) = d.opened {
        let age = (now - start) as f32;
        let out = elapsed.map_or(0., |e| ease(e / CLOSE));
        let a = 1. - out;
        let canvas = Canvas {
            s: s * (1. - 0.23 * out),
            ..base
        };
        let selected = d.motion.selection.map(|v| v.0);
        for (i, item) in items.iter().enumerate() {
            if Some(i) != selected {
                canvas.primary(d, i, item, age, a);
            }
        }
        if let Some(i) = selected {
            canvas.primary(d, i, &items[i], age, a);
        }
        canvas.branch(d, menu, &items, age, a);
        canvas.core(d, menu, &items, age, a);
        if elapsed.is_some() {
            opacity = out;
            zoom = 0.78 + 0.22 * out;
        } else {
            let t = (age / 0.17).clamp(0., 1.);
            opacity = 1. - t;
            zoom = 1. - 0.3 * ease(t);
        }
        if let Some((i, sub)) = d.motion.selection {
            let item = &items[i];
            hint = if let Some(j) = sub {
                format!("{} · {}", item.label, menu.caption(item.options[j]).name)
            } else {
                format!(
                    "{} — {}",
                    item.label,
                    menu.tr(
                        "ведите дальше для выбора действия",
                        "pull farther for actions"
                    )
                )
            };
        } else if age > 0.2 {
            hint = menu
                .tr(
                    "Ведите к инструменту, затем дальше к его действиям.",
                    "Drag from the button to a tool. Keep going to see its actions.",
                )
                .into();
        }
    }
    base.pill(
        egui_phosphor::regular::SQUARES_FOUR,
        menu.tr("Команды", "Tools"),
        opacity,
        zoom,
        elapsed.unwrap_or(0.) / PULSE,
    );
    if hover.is_some() && d.motion.selection.is_some() && !ui.input(|i| i.pointer.any_down()) {
        super::segment_hint(ui, |ui, palette| {
            ui.label(egui::RichText::new(hint).color(palette.text));
        });
    } else {
        let note = Canvas {
            c: egui::pos2(c.x, rect.bottom() - 0.11 * rect.height()),
            ..base
        };
        note.label(
            Vec2::ZERO,
            &hint,
            19.,
            (rect.width() - 24.) / s,
            0.,
            base.muted(),
        );
    }
    if let Some(v) = hover {
        hand(p, base.pos(v), s);
    }
}
