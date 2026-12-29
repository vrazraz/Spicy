//! A single angular map keeps every level of a sunburst aligned as a slice grows.
use super::mesh::Wedge;
use super::motion::{delta, ease};
use super::paint;
use egui::{vec2, Color32 as Color, Mesh, Painter, Pos2, Rect, Stroke, Vec2};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

pub(in crate::ui) const HOVER_GAIN: f32 = 0.30;

/// Leave room for the glow at the maximum scale of 1.32x.
pub(in crate::ui) fn available_radius(rect: Rect) -> f32 {
    rect.width().min(rect.height()) * 0.5 - 16.
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct Slice {
    pub start: f32,
    pub end: f32,
    pub inner: f32,
    pub outer: f32,
}
impl Slice {
    pub fn span(self) -> f32 {
        self.end - self.start
    }
    pub fn angle(self) -> f32 {
        0.5 * (self.start + self.end)
    }
    fn width(self) -> f32 {
        self.outer - self.inner
    }

    fn focused(self, focus: Self, selected: bool) -> Self {
        // Stretch the selected angular interval around its midpoint. Mapping
        // boundaries instead of widths keeps descendants and the seam aligned.
        let half = focus.span() * 0.5;
        let rest = std::f32::consts::PI - half;
        let extra = half.min(rest * 0.32).min(0.49);
        let map = |angle: f32| {
            if extra <= 0.00001 {
                return angle;
            }
            let d = delta(angle, focus.angle());
            let weight = if d.abs() < half {
                d.abs() / half
            } else {
                (std::f32::consts::PI - d.abs()) / rest
            };
            angle + d.signum() * extra * weight
        };
        let w = self.width();
        Self {
            start: map(self.start),
            end: map(self.end),
            inner: self.inner - if selected { w * 0.07 } else { 0. },
            outer: self.outer
                + if selected {
                    w * HOVER_GAIN
                } else if self.inner == focus.inner {
                    -w * 0.045
                } else {
                    0.
                },
        }
    }
    fn mix(self, to: Self, k: f32) -> Self {
        if k >= 1. {
            return to;
        }
        let lerp = |a, b| a + (b - a) * k;
        Self {
            start: lerp(self.start, to.start),
            end: lerp(self.end, to.end),
            inner: lerp(self.inner, to.inner),
            outer: lerp(self.outer, to.outer),
        }
    }
    fn shape(self, center: Pos2, k: f32) -> Wedge {
        let w = self.width();
        let gap = ((w * 0.078).clamp(1.1, 7.) / self.inner.max(1.)).min(self.span() * 0.22);
        Wedge {
            center,
            angle: self.angle(),
            span: (self.span() - gap) * k,
            inner: self.inner,
            outer: self.inner + w * k,
            corner: (w * 0.23).min(17.),
        }
    }
}

pub(super) fn reveal(start: f32, age: f32) -> f32 {
    let phase = (start + FRAC_PI_2).rem_euclid(TAU) / TAU;
    ease((age - phase * 0.29) / 0.14)
}

struct Part {
    base: Slice,
    from: Slice,
    current: Slice,
    to: Slice,
    color: Color,
    from_light: f32,
    light: f32,
}

pub(in crate::ui) struct Wheel {
    center: Pos2,
    parts: Vec<Part>,
    selected: Option<usize>,
    previous: Option<usize>,
    changed: f64,
    pub base_mesh: Arc<Mesh>,
    focused_mesh: Option<(bool, Arc<Mesh>)>,
}

impl Wheel {
    pub fn new(center: Pos2, parts: impl IntoIterator<Item = (Slice, Color)>) -> Self {
        let mut mesh = Mesh::default();
        let parts = parts
            .into_iter()
            .map(|(base, color)| {
                base.shape(center, 1.).append_color(&mut mesh, color);
                Part {
                    base,
                    color,
                    from: base,
                    current: base,
                    to: base,
                    from_light: 0.,
                    light: 0.,
                }
            })
            .collect();
        Self {
            center,
            parts,
            selected: None,
            previous: None,
            changed: -1.,
            base_mesh: Arc::new(mesh),
            focused_mesh: None,
        }
    }
    pub fn slice(&self, i: usize) -> Slice {
        self.parts[i].current
    }

    fn hit(&self, v: Vec2, age: f32) -> Option<usize> {
        let r = v.length();
        let angle = v.angle();
        let inside = |part: &Part| {
            let s = part.current;
            if r < s.inner || r > s.outer {
                return false;
            }
            let k = reveal(part.base.start, age);
            if k < 0.01 {
                return false;
            }
            let visible = s.shape(self.center, k);
            r <= visible.outer && delta(angle, visible.angle).abs() <= visible.span * 0.5
        };
        // The raised wedge is painted last so it owns its exposed edges.
        self.selected
            .filter(|&i| inside(&self.parts[i]))
            .or_else(|| self.parts.iter().position(inside))
    }
    fn update(&mut self, now: f64, age: f32, point: Option<Vec2>) -> bool {
        let k = ease((now - self.changed) as f32 / 0.19);
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.current = part.from.mix(part.to, k);
            let target = if Some(i) == self.selected { 1. } else { 0. };
            part.light = part.from_light + (target - part.from_light) * k;
        }
        let hit = point.and_then(|v| self.hit(v, age));
        if hit == self.selected {
            return k < 1.;
        }
        self.focused_mesh = None;
        self.previous = self.selected;
        self.selected = hit;
        self.changed = now;
        let focus = hit.map(|idx| self.parts[idx].base);
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.from = part.current;
            part.from_light = part.light;
            part.to = focus.map_or(part.base, |s| part.base.focused(s, Some(i) == hit));
        }
        true
    }
    fn mesh(&self, age: f32, dark: bool) -> Arc<Mesh> {
        let mut mesh = Mesh::default();
        // Draw the raised sector last so its tinted surface covers adjacent rings.
        let rest = (0..self.parts.len()).filter(|&i| Some(i) != self.selected);
        for i in rest.chain(self.selected) {
            let part = &self.parts[i];
            let k = reveal(part.base.start, age);
            if k < 0.01 {
                continue;
            }
            let start = mesh.vertices.len();
            part.current
                .shape(self.center, k)
                .append_color(&mut mesh, part.color.gamma_multiply(k));
            if part.light > 0. {
                for vertex in &mut mesh.vertices[start..] {
                    vertex.color = super::hover_tint(vertex.color, dark, part.light);
                }
            }
        }
        Arc::new(mesh)
    }
    pub fn show(
        &mut self,
        p: &Painter,
        point: Option<Pos2>,
        now: f64,
        age: f32,
        dark: bool,
    ) -> Option<usize> {
        let moving = self.update(now, age, point.map(|v| v - self.center)) || age < 0.43;
        let mesh = if moving {
            p.ctx().request_repaint();
            self.mesh(age, dark)
        } else if self.selected.is_none() {
            self.base_mesh.clone()
        } else {
            if self
                .focused_mesh
                .as_ref()
                .is_none_or(|(was_dark, _)| *was_dark != dark)
            {
                self.focused_mesh = Some((dark, self.mesh(age, dark)));
            }
            self.focused_mesh.as_ref().unwrap().1.clone()
        };
        p.add(egui::Shape::Mesh(mesh));
        if let Some(i) = self.selected {
            let part = &self.parts[i];
            let k = reveal(part.base.start, age);
            let a = part.light * k;
            if a > 0.001 {
                let s = part.current;
                let scale = (s.width() / 52.).clamp(0.45, 1.32);
                s.shape(self.center, k)
                    .paint_glow(p, a, super::light_time(p), scale);
            }
        }
        self.selected
    }
    pub fn cursor(&self, p: &Painter, point: Option<Pos2>) {
        if let Some(pt) = point.filter(|_| self.selected.is_some() && p.ctx().input(|i| i.focused))
        {
            p.ctx().set_cursor_icon(egui::CursorIcon::None);
            paint::hand(p, pt, 0.9);
        }
    }
    pub fn hub(
        &self,
        p: &Painter,
        radius: f32,
        now: f64,
        dark: bool,
        label: impl Fn(Option<usize>) -> [String; 3],
    ) {
        use egui::{emath::Rot2, epaint::TextShape, FontFamily, FontId};
        let (paper, ink, muted) = if dark {
            (
                Color::from_rgb(42, 45, 53),
                Color::WHITE,
                Color::from_rgb(193, 201, 217),
            )
        } else {
            (
                Color::WHITE,
                Color::from_rgb(12, 15, 22),
                Color::from_rgb(68, 76, 90),
            )
        };
        let c = self.center;
        p.circle_filled(c + vec2(0., 1.4), radius + 0.6, Color::from_black_alpha(14));
        p.circle(
            c,
            radius,
            paper,
            Stroke::new(1., muted.gamma_multiply(0.18)),
        );
        let clip = Rect::from_center_size(c, vec2(1.84, 1.5) * radius);
        let p = p.with_clip_rect(clip.intersect(p.clip_rect()));
        let t = ease((now - self.changed) as f32 / 0.145);
        let dir = if self.previous < self.selected {
            1.
        } else {
            -1.
        };
        let draw = |idx, x: f32| {
            let [top, main, detail] = label(idx);
            let angle = x * 0.34;
            let pivot = c + vec2(1.85 * x, 0.18 * x * x) * radius;
            let rot = Rot2::from_angle(angle);
            let s = (radius / 92.).min(1.4);
            for (text, y, sz, width, col) in [
                (top, -0.42, 24., 1.47, muted),
                (main, 0., 32., 1.74, ink),
                (detail, 0.39, 15., 1.5, muted),
            ] {
                if text.is_empty() {
                    continue;
                }
                let col = col.gamma_multiply(1. - x.abs().powi(3));
                let layout = |size| {
                    p.layout_no_wrap(
                        text.clone(),
                        FontId::new(size, FontFamily::Name("dial".into())),
                        col,
                    )
                };
                let mut galley = layout(sz * s);
                if galley.size().x > width * radius {
                    galley = layout(sz * s * width * radius / galley.size().x);
                }
                let pos = pivot + rot * (vec2(0., y * radius) - galley.size() * 0.5);
                p.add(TextShape::new(pos, galley, col).with_angle(angle));
            }
        };
        if t < 1. {
            draw(self.previous, -dir * t);
        }
        draw(self.selected, dir * (1. - t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slice(i: usize, n: usize) -> Slice {
        Slice {
            start: TAU * i as f32 / n as f32,
            end: TAU * (i + 1) as f32 / n as f32,
            inner: 100.,
            outer: 168.,
        }
    }
    #[test]
    fn hover_enlarges_an_arc_and_keeps_children_aligned() {
        for n in [1, 2, 3, 8, 26] {
            for selected in 0..n {
                let focus = slice(selected, n);
                let mut extent = 0.;
                for i in 0..n {
                    let base = slice(i, n);
                    let moved = base.focused(focus, i == selected);
                    assert!(moved.end > moved.start);
                    if i == selected {
                        assert!(moved.outer > base.outer);
                        if n > 1 {
                            assert!(moved.span() > base.span());
                        }
                    }
                    let child = Slice {
                        end: base.angle(),
                        inner: 168.,
                        outer: 192.,
                        ..base
                    };
                    assert!((child.focused(focus, false).start - moved.start).abs() < 0.0001);
                    extent += moved.span();
                }
                assert!((extent - TAU).abs() < 0.0001);
            }
        }
    }
    #[test]
    fn interpolation_and_hit_testing_follow_the_visible_boundary() {
        let mut wheel = Wheel::new(Pos2::ZERO, (0..2).map(|i| (slice(i, 2), Color::BLUE)));
        let inside = Vec2::angled(0.7) * 140.;
        wheel.update(0., 1., Some(inside));
        wheel.update(0.08, 1., Some(inside));
        let partial = wheel.parts[0].current.span();
        wheel.update(0.21, 1., Some(inside));
        assert!(partial > slice(0, 2).span() && partial < wheel.parts[0].current.span());
        wheel.update(0.22, 1., Some(Vec2::angled(-0.2) * 140.));
        assert_eq!(wheel.selected, Some(0));
        wheel.update(0.23, 1., None);
        wheel.update(0.44, 1., None);
        assert_eq!(wheel.selected, None);
        assert_eq!(wheel.parts[0].current.span(), slice(0, 2).span());
    }

    #[test]
    fn neither_the_gap_nor_an_unrevealed_slice_can_be_clicked() {
        let mut wheel = Wheel::new(Pos2::ZERO, (0..2).map(|i| (slice(i, 2), Color::BLUE)));
        assert_eq!(wheel.hit(Vec2::new(140., 0.), 1.), None);
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            let p = ctx.debug_painter();
            let at = Some(egui::pos2(0., -140.));
            assert!(wheel.show(&p, at, 0., 0., false).is_none());
            assert_eq!(wheel.show(&p, at, 0.5, 0.5, false), Some(1));
        });
    }
}
