//! A single angular map keeps every level of a sunburst aligned as a slice grows.
mod solid;
use super::mesh::Wedge;
use super::motion::{delta, ease};
use super::paint;
use egui::{vec2, Color32 as Color, Mesh, Painter, Pos2, Rect, Stroke, Vec2};
use solid::{Batch, View};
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
            outer: self.outer + if selected { w * HOVER_GAIN } else { 0. },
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
}

struct Part {
    base: Slice,
    from: Slice,
    current: Slice,
    to: Slice,
    color: Color,
    level: usize,
    height: f32,
    from_light: f32,
    light: f32,
    reveal: f32,
    twist: f32,
}

impl Part {
    fn surface(&self, view: View) -> (Wedge, f32) {
        let s = self.current;
        let r = 0.78 + 0.22 * self.reveal;
        let gap = (2.05 * view.unit).min(0.13 * s.span() * s.inner);
        let corner = ((5.6 - 0.56 * self.level as f32).max(1.35) * view.unit)
            .min((s.span() * s.inner - 2. * gap) * 0.32)
            .min(s.width() * 0.28);
        let wedge = Wedge {
            center: Pos2::ZERO,
            angle: s.angle() - view.turn - self.twist,
            span: s.span() - 4. * gap / (s.inner + s.outer),
            inner: s.inner * r,
            outer: s.outer * r,
            corner: corner * r,
        };
        let top = -30. + self.height * (0.04 + 0.96 * self.reveal) + 15. * self.light;
        (wedge, top * view.unit)
    }
}

pub(in crate::ui) struct Wheel {
    view: View,
    parts: Vec<Part>,
    selected: Option<usize>,
    previous: Option<usize>,
    changed: f64,
    pub base_mesh: Arc<Mesh>,
    batch: Batch,
    last_frame: Option<(f32, f32, bool)>,
    last_point: Option<Pos2>,
    hub_radius: f32,
}

impl Wheel {
    pub(in crate::ui) fn recolor(&mut self, colors: impl Iterator<Item = Color>) {
        for (part, color) in self.parts.iter_mut().zip(colors) {
            part.color = color;
        }
        self.last_frame = None;
    }

    pub fn new(
        center: Pos2,
        radius: f32,
        hub_radius: f32,
        parts: impl IntoIterator<Item = (Slice, Color, usize)>,
    ) -> Self {
        let parts = parts
            .into_iter()
            .enumerate()
            .map(|(i, (base, color, level))| {
                let depth = [64., 53., 44., 36., 29., 24.]
                    .get(level)
                    .copied()
                    .unwrap_or(22.);
                let height = depth
                    + ((i + 1) as f32 * 9.37).sin() * 3.8
                    + (16.2 * (base.span() / TAU).sqrt()).min(6.);
                Part {
                    base,
                    color,
                    level,
                    height,
                    from: base,
                    current: base,
                    to: base,
                    from_light: 0.,
                    light: 0.,
                    reveal: 0.,
                    twist: 0.,
                }
            })
            .collect();
        Self {
            view: View::new(center, radius),
            parts,
            selected: None,
            previous: None,
            changed: -1.,
            base_mesh: Default::default(),
            batch: Batch::default(),
            last_frame: None,
            last_point: None,
            hub_radius,
        }
    }
    #[cfg(test)]
    pub fn rest_anchor(&self, i: usize) -> Pos2 {
        let part = &self.parts[i];
        let s = part.base;
        self.view.project(
            Vec2::angled(s.angle() - self.view.turn) * ((s.inner + s.outer) * 0.5),
            (part.height - 30.) * self.view.unit,
        )
    }
    pub(in crate::ui) fn anchor(&self, i: usize) -> Pos2 {
        let (w, z) = self.parts[i].surface(self.view);
        self.view
            .project(Vec2::angled(w.angle) * ((w.inner + w.outer) * 0.5), z)
    }
    pub(in crate::ui) fn hub_anchor(&self, left: bool) -> Pos2 {
        let side = if left { -1. } else { 1. };
        self.view.hub() + self.hub_size() * vec2(side * 0.86, -0.36)
    }
    pub(in crate::ui) fn keep_orientation(&mut self, old: &Self) {
        self.view.keep_orientation(old.view);
    }
    pub fn face(&self, i: usize) -> (Slice, f32, impl Fn(Vec2) -> Pos2) {
        let view = self.view;
        let part = &self.parts[i];
        let (w, z) = part.surface(view);
        let slice = Slice {
            start: w.angle - w.span * 0.5,
            end: w.angle + w.span * 0.5,
            inner: w.inner,
            outer: w.outer,
        };
        (slice, part.reveal, move |v| view.project(v, z))
    }
    fn hub_size(&self) -> Vec2 {
        self.hub_radius * vec2(1., self.view.cos + 0.02)
    }
    pub fn over_hub(&self, point: Pos2) -> bool {
        ((point - self.view.hub()) / self.hub_size()).length_sq() <= 1.
    }
    // The projected draw order reverses at the left and right tangents.
    // Intersecting bands would appear to swap places there. Only consume
    // part of the nearest gap, keeping room for the bevel and the AA edge.
    fn expanded(&self, i: usize) -> Slice {
        let focus = self.parts[i].base;
        let mut raised = focus.focused(focus, true);
        for part in &self.parts {
            let other = part.base;
            if other.end <= focus.start || other.start >= focus.end {
                continue;
            }
            if other.inner >= focus.outer {
                raised.outer = raised
                    .outer
                    .min(focus.outer + (other.inner - focus.outer) * 0.45);
            }
            if other.outer <= focus.inner {
                raised.inner = raised
                    .inner
                    .max(focus.inner - (focus.inner - other.outer) * 0.45);
            }
        }
        raised
    }
    fn select(&mut self, hit: Option<usize>, now: f64) -> bool {
        if hit == self.selected {
            return false;
        }
        self.previous = self.selected;
        self.selected = hit;
        self.changed = now;
        self.last_frame = None;
        let focus = hit.map(|i| (self.parts[i].base, self.expanded(i)));
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.from = part.current;
            part.from_light = part.light;
            part.to = match focus {
                Some((_, raised)) if Some(i) == hit => raised,
                Some((s, _)) => part.base.focused(s, false),
                None => part.base,
            };
        }
        true
    }
    fn rebuild(&mut self, now: f64, progress: f32, dark: bool, initial: bool) -> bool {
        let k = ease((now - self.changed) as f32 / 0.19);
        let key = (k, progress, dark);
        if self.last_frame == Some(key) {
            return k < 1. || progress < 1.;
        }
        self.last_frame = Some(key);
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.current = part.from.mix(part.to, k);
            let target = if self.selected == Some(i) { 1. } else { 0. };
            part.light = part.from_light + (target - part.from_light) * k;
            let phase = (part.base.angle() + FRAC_PI_2).rem_euclid(TAU) / TAU;
            let delay = part.level.min(5) as f32 * 0.058 + phase * (360. / 1060.);
            part.reveal = ease((progress * 1.43 - delay) / 0.77);
            part.twist = (1. - part.reveal) * if initial { 24_f32 } else { 11_f32 }.to_radians();
        }
        // Keep one allocation through drags, entrance and hover. If egui still
        // holds a previous frame, start empty instead of copying all vertices.
        if Arc::get_mut(&mut self.base_mesh).is_none() {
            self.base_mesh = Default::default();
        }
        self.batch.build(
            Arc::get_mut(&mut self.base_mesh).unwrap(),
            self.view,
            &self.parts,
            dark,
        );
        k < 1. || (!initial && progress < 1.) || self.parts.iter().any(|s| s.reveal < 1.)
    }

    pub fn show(
        &mut self,
        p: &Painter,
        response: &egui::Response,
        progress: f32,
        initial: bool,
        dark: bool,
    ) -> Option<usize> {
        let now = p.ctx().input(|i| i.time);
        let drag = response.dragged_by(egui::PointerButton::Primary);
        if drag {
            self.view.drag(response.drag_delta());
            self.last_frame = None;
            p.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let moving = self.rebuild(now, progress, dark, initial);
        p.add(egui::Shape::Mesh(self.base_mesh.clone()));
        let point = response.hover_pos().filter(|&v| !drag && !self.over_hub(v));
        let hit = point.and_then(|pt| {
            // Stabilize hover on a moving edge, but always resolve an actual
            // click against the visible faces, including right-click menus.
            if self.last_point == point
                && self.selected.is_some()
                && progress >= 1.
                && !response.clicked()
                && !response.secondary_clicked()
            {
                self.selected
            } else {
                self.batch.pick(&self.base_mesh, pt)
            }
        });
        self.last_point = point;
        if self.select(hit, now) {
            p.ctx().request_repaint();
        } else if moving {
            // Match the running outline's cadence on high refresh rate displays.
            p.ctx()
                .request_repaint_after(std::time::Duration::from_millis(8));
        }
        if let Some(i) = hit {
            let part = &self.parts[i];
            let light = part.light * part.reveal;
            if light > 0.001 {
                let (w, z) = part.surface(self.view);
                self.view.glow(&w, z, part.color, light, p);
            }
        }
        hit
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
        highlight: bool,
        now: f64,
        dark: bool,
        label: impl Fn(Option<usize>) -> [String; 3],
    ) {
        use egui::{emath::Rot2, epaint::TextShape, FontFamily, FontId};
        let (paper, ink, muted) = if dark {
            (
                Color::from_rgb(19, 20, 24),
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
        let c = self.view.hub();
        let axes = self.hub_size();
        let radius = axes.x;
        if highlight {
            super::mesh::ellipse_halo(p, c, axes, super::light_time(p));
        }
        for (dy, alpha) in [(4., 18), (2., 26)] {
            p.add(egui::Shape::ellipse_filled(
                c + vec2(0., dy),
                axes + Vec2::splat(1.),
                Color::from_black_alpha(alpha),
            ));
        }
        p.add(egui::Shape::ellipse_filled(c, axes, paper));
        p.add(egui::Shape::ellipse_stroke(
            c,
            axes,
            Stroke::new(1., muted.gamma_multiply(0.18)),
        ));
        let clip = Rect::from_center_size(c, vec2(1.84, 1.68) * axes);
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
            let s = (axes.y / 80.).min(1.4);
            for (text, y, sz, width, col) in [
                (top, -0.46, 21., 1.47, muted),
                (main, 0., 32., 1.74, ink),
                (detail, 0.45, 15., 1.5, muted),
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
                let pos = pivot + rot * (vec2(0., y * axes.y) - galley.size() * 0.5);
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
    fn wheel(n: usize) -> Wheel {
        Wheel::new(
            egui::pos2(360., 300.),
            168.,
            94.,
            (0..n).map(|i| (slice(i, n), Color::LIGHT_BLUE, 0)),
        )
    }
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
    fn projected_faces_follow_rotation_and_pitch_limits() {
        let mut wheel = wheel(8);
        for shift in [vec2(0., 0.), vec2(510., 1000.), vec2(-163., -1000.)] {
            wheel.view.drag(shift);
            wheel.last_frame = None;
            wheel.rebuild(1., 1., true, false);
            assert!((21.99..48.01).contains(&wheel.view.pitch.to_degrees()));
            assert!(wheel.over_hub(wheel.view.hub()));
            for i in 0..8 {
                let pt = wheel.anchor(i);
                assert!(!wheel.over_hub(pt));
                assert_eq!(wheel.batch.pick(&wheel.base_mesh, pt), Some(i));
            }
        }
    }

    #[test]
    fn entrance_gap_shadow_and_hole_are_not_selectable_but_walls_are() {
        let mut wheel = wheel(2);
        wheel.rebuild(0., 0., false, true);
        assert!(wheel.base_mesh.indices.is_empty());
        // Turn the seam parallel to the projected walls. Across the sight
        // line, a visible wall would legitimately fill the gap between caps.
        wheel.view.turn = FRAC_PI_2;
        wheel.rebuild(1., 1., false, true);
        let pick = |v, z| wheel.batch.pick(&wheel.base_mesh, wheel.view.project(v, z));
        assert_eq!(pick(Vec2::ZERO, 0.), None);
        assert_eq!(pick(vec2(0., 130.), 0.), None);
        let near = Vec2::angled(1.0);
        assert_eq!(pick(near * 168., 0.), Some(0));
        assert_eq!(pick(near * 176., -32. * wheel.view.unit), None);
    }

    #[test]
    fn hover_grows_lifts_and_releases_the_current_face() {
        let mut wheel = wheel(4);
        wheel.rebuild(0., 1., true, false);
        let start = wheel.parts[0].surface(wheel.view);
        wheel.select(Some(0), 0.);
        wheel.rebuild(0.06, 1., true, false);
        let mid = wheel.parts[0].surface(wheel.view);
        wheel.rebuild(0.21, 1., true, false);
        let end = wheel.parts[0].surface(wheel.view);
        assert!(start.1 < mid.1 && mid.1 < end.1);
        assert!(start.0.outer < mid.0.outer && mid.0.outer < end.0.outer);
        assert!(start.0.span < mid.0.span && mid.0.span < end.0.span);
        assert_eq!(wheel.batch.pick(&wheel.base_mesh, wheel.anchor(0)), Some(0));
        wheel.select(None, 0.25);
        wheel.rebuild(0.5, 1., true, false);
        assert_eq!(wheel.parts[0].surface(wheel.view).1, start.1);
        assert_eq!(wheel.parts[0].current.span(), slice(0, 4).span());
    }

    #[test]
    fn hover_keeps_nested_faces_separate_across_the_left_and_right_tangents() {
        let mut wheel = Wheel::new(
            Pos2::ZERO,
            205.,
            94.,
            (0..3).map(|level| {
                let inner = 100. + level as f32 * 36.;
                (
                    Slice {
                        start: -FRAC_PI_2,
                        end: TAU - FRAC_PI_2,
                        inner,
                        outer: inner + 33.,
                    },
                    Color::GOLD,
                    level,
                )
            }),
        );
        let mut now = 0.;
        for drag in [Vec2::ZERO, vec2(6., 180.), vec2(-12., -310.)] {
            wheel.view.drag(drag);
            wheel.last_frame = None;
            for selected in [0, 1, 2, 0] {
                wheel.select(Some(selected), now);
                for dt in [0.01, 0.05, 0.21] {
                    wheel.rebuild(now + dt, 1., true, false);
                    for pair in wheel.parts.windows(2) {
                        assert!(pair[0].current.outer < pair[1].current.inner);
                    }
                    let (wedge, z) = wheel.parts[selected].surface(wheel.view);
                    for angle in [-0.035, 0., 0.035] {
                        for sign in [-1., 1.] {
                            let point = wheel
                                .view
                                .project(Vec2::angled(angle) * (sign * (wedge.outer - 2.)), z);
                            assert_eq!(wheel.batch.pick(&wheel.base_mesh, point), Some(selected));
                        }
                    }
                }
                now += 0.3;
            }
        }
    }

    #[test]
    fn switching_targets_mid_animation_never_crosses_a_band_or_shrinks_a_sibling() {
        let mut wheel = Wheel::new(
            Pos2::ZERO,
            231.,
            94.,
            (0..6).map(|i| {
                let inner = 100. + (i / 2) as f32 * 44.;
                (
                    Slice {
                        inner,
                        outer: inner + 43.,
                        ..slice(i % 2, 2)
                    },
                    Color::GOLD,
                    i / 2,
                )
            }),
        );
        for (step, id) in [0, 2, 4, 1, 3, 5, 0].into_iter().enumerate() {
            let now = step as f64 * 0.04;
            wheel.select(Some(id), now);
            wheel.rebuild(now + 0.04, 1., false, false);
            for i in 0..4 {
                assert!(wheel.parts[i].current.outer < wheel.parts[i + 2].current.inner);
            }
            let sibling = &wheel.parts[id ^ 1];
            assert_eq!(sibling.to.width(), sibling.base.width());
        }
        // No band on the outside of the last level, so keep the full expansion.
        assert_eq!(wheel.expanded(4).outer, 231. + 43. * HOVER_GAIN);
    }

    #[test]
    fn dense_and_full_rings_have_finite_indexed_geometry_and_reuse_storage() {
        for n in [1, 2, 26, 100] {
            let mut wheel = wheel(n);
            for t in [0.1, 0.45, 1.] {
                wheel.rebuild(1., t, false, false);
                assert!(wheel.base_mesh.is_valid());
                assert!(wheel.base_mesh.vertices.iter().all(|v| v.pos.is_finite()));
            }
            let vertices = wheel.base_mesh.vertices.as_ptr();
            let indices = wheel.base_mesh.indices.as_ptr();
            wheel.rebuild(2., 1., true, false);
            assert_eq!(wheel.base_mesh.vertices.as_ptr(), vertices);
            assert_eq!(wheel.base_mesh.indices.as_ptr(), indices);
            assert!(wheel.base_mesh.bytes_used() < 260_000);
        }
    }
}
