//! Orthographic projection of extruded sectors. Everything goes through egui's
//! existing vertex buffer. There is no second renderer, depth texture or scene.
use super::{Color, Part};
use crate::ui::dial::{
    hover_tint,
    mesh::{Detail, Wedge},
};
use egui::{
    ecolor::{gamma_u8_from_linear_f32, linear_f32_from_gamma_u8},
    emath::Rot2,
    vec2, Mesh, Pos2, Rect, Vec2,
};
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
pub(super) struct View {
    pub center: Pos2,
    pub turn: f32,
    pub pitch: f32,
    pub unit: f32,
    roll: Rot2,
    sin: f32,
    pub cos: f32,
}

impl View {
    pub(super) fn keep_orientation(&mut self, old: Self) {
        self.turn = old.turn;
        self.pitch = old.pitch;
        self.sin = old.sin;
        self.cos = old.cos;
    }
    pub fn new(center: Pos2, radius: f32) -> Self {
        let pitch = 36_f32.to_radians();
        Self {
            center,
            turn: 0.,
            pitch,
            unit: radius / 285.,
            roll: Rot2::from_angle(-7_f32.to_radians()),
            sin: pitch.sin(),
            cos: pitch.cos(),
        }
    }
    pub fn drag(&mut self, delta: Vec2) {
        let side = self.unit * (640. / 1.058);
        self.turn = (self.turn + delta.x * 220_f32.to_radians() / side).rem_euclid(TAU);
        self.pitch = (self.pitch + delta.y * 100_f32.to_radians() / side)
            .clamp(22_f32.to_radians(), 48_f32.to_radians());
        (self.sin, self.cos) = self.pitch.sin_cos();
    }
    // x, y are already turned in the disk plane. Positive z lifts towards the viewer.
    pub fn project(self, xy: Vec2, z: f32) -> Pos2 {
        self.center + self.roll * vec2(xy.x, xy.y * self.cos - z * self.sin)
    }
    pub fn hub(self) -> Pos2 {
        self.project(Vec2::ZERO, 38. * self.unit)
    }
    pub fn glow(self, w: &Wedge, z: f32, color: Color, light: f32, p: &egui::Painter) {
        let scale = ((w.outer - w.inner) / 52.).clamp(0.45, 1.32);
        let mut m = w.segment_glow(
            color,
            light,
            crate::ui::dial::light_time(p),
            scale,
            p.ctx().pixels_per_point().recip(),
        );
        for v in &mut m.vertices {
            v.pos = self.project(v.pos.to_vec2(), z);
        }
        p.add(m);
    }
}

// Lighting is evaluated once per vertex in linear RGB. At rest the material
// has the soft palette of the landing page, with a brighter upper-left edge.
struct Material {
    pigment: [f32; 3],
    light: f32,
    dark: bool,
}
impl Material {
    fn new(part: &Part, dark: bool) -> Self {
        let [r, g, b, _] = part.color.to_array();
        let rgb = [r, g, b].map(linear_f32_from_gamma_u8);
        let grey = rgb[0] * 0.26 + rgb[1] * 0.57 + rgb[2] * 0.17;
        let pigment = rgb.map(|c| grey + (c - grey) * (0.50 + 0.50 * part.light));
        Self {
            pigment,
            light: part.light,
            dark,
        }
    }
    fn shade(&self, gain: f32, sheen: f32) -> Color {
        let [r, g, b] = self
            .pigment
            .map(|c| gamma_u8_from_linear_f32((c * gain + sheen) * 0.94));
        hover_tint(Color::from_rgb(r, g, b), self.dark, self.light)
    }
}

// Pair outer and inner contour points. Split the index stream, not the
// geometry, at the horizon so even a full circle can pass behind and in
// front of its children. This order also determines which face gets a click.
struct Strip {
    owner: usize,
    first: u32,
    mirror: u32,
    start: u32,
    end: u32,
    layer: i32,
    y: f32,
    bounds: Rect,
    indices: std::ops::Range<usize>,
}

#[derive(Default)]
pub(super) struct Batch {
    strips: Vec<Strip>,
}

const STRIDE: u32 = 4;
fn quad(m: &mut Mesh, a: u32, b: u32, c: u32, d: u32) {
    m.add_triangle(a, b, c);
    m.add_triangle(c, b, d);
}

fn edge(m: &mut Mesh, a: u32, b: u32, right: Vec2) {
    quad(m, a, b, a + 1, b + 1);
    // The contour is clockwise in screen coordinates. Cull a whole wall
    // by its winding; collapsing just one endpoint cuts a triangular notch
    // where the projected arc turns from the far to the near side.
    let rim = |i: u32| m.vertices[(i + 1) as usize].pos;
    let front = (rim(a) - rim(b)).dot(right) > 0.;
    if front {
        quad(m, a + 1, b + 1, a + 2, b + 2);
    }
    let row = if front { 2 } else { 1 };
    let fringe = |m: &mut Mesh, i: u32| {
        // Only the silhouettes need two transparent endpoints. Keep the
        // usual four vertices per point everywhere else.
        let aa = m.vertices[(i + 3) as usize].pos;
        let here = m.vertices[(i + row) as usize].pos;
        let other = m.vertices[(i + 3 - row) as usize].pos;
        if aa.distance_sq(here) <= aa.distance_sq(other) {
            return i + 3;
        }
        let end = m.vertices.len() as u32;
        m.colored_vertex(aa + (here - other), Color::TRANSPARENT);
        quad(m, i + row, i + 3 - row, end, i + 3);
        end
    };
    let aa = fringe(m, a);
    let bb = fringe(m, b);
    quad(m, a + row, b + row, aa, bb);
}

// Project the current silhouette onto the table. Bin arcs by angle and soften
// the footprint over neighbouring bins. The shadow stays in the cached mesh,
// outside every pickable index range, without an off-screen blur texture.
fn shadow<const N: usize>(mesh: &mut Mesh, view: View, parts: &[Part], dark: bool) {
    let step = TAU / N as f32;
    let mut radii = [0_f32; N];
    for part in parts {
        let (w, _) = part.surface(view);
        let start = (w.angle - w.span * 0.5).rem_euclid(TAU);
        let first = (start / step).round() as usize;
        let last = ((start + w.span) / step).round() as usize;
        for i in first..=last {
            radii[i % N] = radii[i % N].max(w.outer * part.reveal);
        }
    }
    if radii.iter().all(|&r| r < 1.) {
        return;
    }
    for j in 0..N {
        let dir = Vec2::angled(step * j as f32);
        let r = |offset: usize| radii[(j + N + offset - 2) % N];
        let radius = (r(0) + 4. * r(1) + 6. * r(2) + 4. * r(3) + r(4)) / 16.;
        for (ratio, opacity) in [(0., 0.14), (0.88, 0.13), (1., 0.09), (1.10, 0.)] {
            let pos = view.project(dir * (radius * ratio), -42. * view.unit);
            let alpha = opacity * if dark { 3.3 } else { 1. };
            mesh.colored_vertex(pos, Color::from_black_alpha((alpha * 255.) as u8));
        }
    }
    crate::ui::dial::mesh::ribbon(mesh, 0, N, 4);
}

impl Batch {
    pub fn build(&mut self, mesh: &mut Mesh, view: View, parts: &[Part], dark: bool) {
        // Mesh::clear in epaint 0.31 drops the vertex allocation.
        mesh.vertices.clear();
        mesh.indices.clear();
        self.strips.clear();
        if parts.len() <= 8 {
            shadow::<40>(mesh, view, parts, dark);
        } else {
            shadow::<144>(mesh, view, parts, dark);
        }
        let bottom = -30. * view.unit;
        for (index, part) in parts.iter().enumerate() {
            if part.reveal < 0.001 {
                continue;
            }
            let (w, z) = part.surface(view);
            let Some(contour) = w.contour(Detail::Chart) else {
                continue;
            };
            let mat = Material::new(part, dark);
            let points = &contour.points;
            let first = mesh.vertices.len() as u32;
            let mirror = points.len() as u32 - 1;
            let bevel = (view.unit * 1.1).min(contour.corner * 0.55);
            let mut bounds = Rect::NOTHING;
            mesh.reserve_vertices(points.len() * STRIDE as usize);
            for point in points {
                let v = point.p.to_vec2();
                let n = point.n;
                let cap = view.project(v - n * bevel, z);
                let rim = view.project(v, z - bevel);
                let base = view.project(v, bottom);
                let d = (cap - view.center) / view.unit;
                let grad = (0.52 - (d.y + d.x * 0.48) * 0.0015).clamp(0., 1.);
                let normal = view.roll * vec2(n.x, n.y * view.cos);
                let diffuse = (-normal.x * 0.44 - normal.y * 0.62 + n.y * view.sin * 0.65).max(0.);
                let stripe = (normal.x * 0.69 + normal.y * 0.21 + n.y * view.sin * 0.68)
                    .max(0.)
                    .powi(10);
                let wall = 0.31 + 0.43 * diffuse;
                let facing = n.y > 0.;
                let surface = mat.shade(0.89 + 0.24 * grad, 0.036 * grad);
                let lip = mat.shade(
                    if facing { wall } else { 0.79 + 0.35 * diffuse },
                    0.095 * stripe + 0.024 * diffuse,
                );
                mesh.colored_vertex(cap, surface);
                mesh.colored_vertex(rim, lip);
                mesh.colored_vertex(base, mat.shade(wall * 0.49, 0.032 * stripe));
                let silhouette = if facing { base } else { rim };
                mesh.colored_vertex(silhouette + normal * 0.88, Color::TRANSPARENT);
                bounds.extend_with(cap);
                bounds.extend_with(rim);
                bounds.extend_with(base);
            }
            // Outline produced with Detail::Chart has one step per straight side.
            let count = contour.outer_count - 1;
            debug_assert_eq!(points.len(), (count + 1) * 2);
            let mut start = 0;
            while start < count {
                let front = |i: usize| points[i].p.y + points[i + 1].p.y >= 0.;
                let near = front(start);
                let mut end = start + 1;
                while end < count && front(end) == near {
                    end += 1;
                }
                let layer = part.level as i32 + 1;
                self.strips.push(Strip {
                    owner: index,
                    first,
                    mirror,
                    start: start as u32,
                    end: end as u32,
                    layer: if near { layer } else { -layer },
                    y: points[(start + end) / 2].p.y,
                    bounds,
                    indices: 0..0,
                });
                start = end;
            }
        }
        self.strips
            .sort_unstable_by(|a, b| a.layer.cmp(&b.layer).then_with(|| a.y.total_cmp(&b.y)));
        let right = view.roll * Vec2::X;
        mesh.reserve_triangles(mesh.vertices.len() * 6 / STRIDE as usize);
        for s in &mut self.strips {
            let outer = |i| s.first + i * STRIDE;
            let inner = |i| outer(s.mirror - i);
            s.indices.start = mesh.indices.len();
            if s.start == 0 {
                edge(mesh, inner(0), outer(0), right);
            }
            for i in s.start..s.end {
                edge(mesh, outer(i), outer(i + 1), right);
                edge(mesh, inner(i + 1), inner(i), right);
            }
            if s.end == s.mirror / 2 {
                edge(mesh, outer(s.end), inner(s.end), right);
            }
            for i in s.start..s.end {
                quad(mesh, outer(i), outer(i + 1), inner(i), inner(i + 1));
            }
            s.indices.end = mesh.indices.len();
        }
    }

    pub fn pick(&self, mesh: &Mesh, p: Pos2) -> Option<usize> {
        for s in self.strips.iter().rev().filter(|s| s.bounds.contains(p)) {
            for t in mesh.indices[s.indices.clone()].rchunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| &mesh.vertices[i as usize]);
                if a.color.a() == 0 || b.color.a() == 0 || c.color.a() == 0 {
                    continue;
                }
                let side = |v: Pos2, w: Pos2| (w - v).rot90().dot(p - v);
                let (u, v, w) = (side(a.pos, b.pos), side(b.pos, c.pos), side(c.pos, a.pos));
                if (u + v + w).abs() > 0.00001
                    && ((u >= 0. && v >= 0. && w >= 0.) || (u <= 0. && v <= 0. && w <= 0.))
                {
                    return Some(s.owner);
                }
            }
        }
        None
    }
}
