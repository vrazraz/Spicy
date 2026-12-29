//! Rounded dial sectors. The fill, hairline and soft light share one perimeter
//! so that the highlights follow the corners even as the sector stretches.
use egui::{Color32, Mesh, Painter, Pos2, Vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub(in crate::ui) struct Wedge {
    pub center: Pos2,
    pub angle: f32,
    pub span: f32,
    pub inner: f32,
    pub outer: f32,
    pub corner: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Point {
    pub p: Pos2,
    pub n: Vec2,
}

pub(super) struct Contour {
    pub points: Vec<Point>,
    pub outer_count: usize,
    pub corner: f32,
}

pub(super) enum Detail {
    Chart,
    Highlight,
}

impl Contour {
    fn arc(&mut self, origin: Pos2, r: f32, from: f32, sweep: f32, steps: usize) {
        for j in 0..steps {
            let n = Vec2::angled(from + sweep * (j as f32 / steps as f32));
            self.points.push(Point {
                p: origin + r * n,
                n,
            });
        }
    }

    fn side(&mut self, from: Pos2, to: Pos2, angle: f32, steps: usize) {
        let n = Vec2::angled(angle);
        for j in 0..steps {
            let p = from.lerp(to, j as f32 / steps as f32) + self.corner * n;
            self.points.push(Point { p, n });
        }
    }

    fn connect(&self, mesh: &mut Mesh, stride: usize) {
        let count = self.points.len();
        let first = mesh.vertices.len() - count * stride;
        ribbon(mesh, first, count, stride);
        // Pair matching points on the two arcs. A fan would fill the hole.
        let inner_last = count / 2 + self.outer_count - 1;
        for j in 0..self.outer_count - 1 {
            let start = (first + j * stride) as u32;
            let end = (first + (inner_last - j) * stride) as u32;
            mesh.add_triangle(start, start + stride as u32, end);
            mesh.add_triangle(end, start + stride as u32, end - stride as u32);
        }
    }
}

impl Wedge {
    pub(super) fn contour(&self, detail: Detail) -> Option<Contour> {
        let width = self.outer - self.inner;
        if width <= 0.01 || self.inner <= 0. || self.span <= 0.0001 {
            return None;
        }
        let a = self.angle - self.span * 0.5;
        let b = a + self.span;
        // Fillet centres lie one radius from the radial side, and on
        // concentric circles inset one radius from each circular side.
        let sine = (0.5 * self.span).min(FRAC_PI_2).sin();
        let corner = self
            .corner
            .max(0.25)
            .min(width * 0.5)
            .min(self.inner * sine / (1. - sine).max(f32::EPSILON));
        let ro = self.outer - corner;
        let ri = self.inner + corner;
        let x = (corner / ro).min(1.).asin();
        let y = (corner / ri).min(1.).asin();
        let o1 = self.center + ro * Vec2::angled(a + x);
        let o2 = self.center + ro * Vec2::angled(b - x);
        let i1 = self.center + ri * Vec2::angled(a + y);
        let i2 = self.center + ri * Vec2::angled(b - y);

        let (arc_steps, cap_steps, side_steps) = match detail {
            Detail::Highlight => (
                ((self.span * self.outer / 5.).ceil() as usize).clamp(4, 128),
                ((corner * 0.65).ceil() as usize).clamp(3, 16),
                ((o1.distance(i1) / 5.).ceil() as usize).clamp(1, 64),
            ),
            Detail::Chart => {
                // A chord's deviation from its arc is at most r * angle² / 8.
                // The chart needs no extra samples along the straight edges.
                let steps = |r: f32, sweep: f32| (sweep * (r / (8. * 0.22)).sqrt()).ceil() as usize;
                (
                    steps(self.outer.max(8.), self.span - 2. * x).clamp(1, 384),
                    steps(corner, FRAC_PI_2 + x).clamp(1, 16),
                    1,
                )
            }
        };
        let half_count = cap_steps * 2 + arc_steps + side_steps;
        let mut outline = Contour {
            points: Vec::with_capacity(half_count * 2),
            outer_count: half_count - side_steps + 1,
            corner,
        };
        // Every interval owns its first vertex. The inner arc runs in the
        // opposite direction, with normals pointing into the hole.
        outline.arc(o1, corner, a - FRAC_PI_2, FRAC_PI_2 + x, cap_steps);
        outline.arc(
            self.center,
            self.outer,
            a + x,
            self.span - 2. * x,
            arc_steps,
        );
        outline.arc(o2, corner, b - x, FRAC_PI_2 + x, cap_steps);
        outline.side(o2, i2, b + FRAC_PI_2, side_steps);
        outline.arc(i2, corner, b + FRAC_PI_2, FRAC_PI_2 - y, cap_steps);
        outline.arc(
            self.center,
            -self.inner,
            b - y + PI,
            2. * y - self.span,
            arc_steps,
        );
        outline.arc(i1, corner, a + y + PI, FRAC_PI_2 - y, cap_steps);
        outline.side(i1, o1, a - FRAC_PI_2, side_steps);
        Some(outline)
    }

    pub fn paint(
        &self,
        painter: &Painter,
        fill: Color32,
        edge: Color32,
        glow: f32,
        time: f32,
        scale: f32,
    ) {
        if fill.a() == 0 || scale <= 0. {
            return;
        }
        let pixel = painter.ctx().pixels_per_point().recip();
        let mesh = self.mesh(Some((fill, edge)), glow, time, scale, pixel);
        if !mesh.indices.is_empty() {
            painter.add(mesh);
        }
    }

    pub(super) fn mesh(
        &self,
        surface: Option<(Color32, Color32)>,
        glow: f32,
        time: f32,
        scale: f32,
        pixel: f32,
    ) -> Mesh {
        let mut mesh = Mesh::default();
        let Some(c) = self.contour(Detail::Highlight) else {
            return mesh;
        };
        let n = c.points.len();
        let (fill, edge) = surface.unwrap_or((Color32::TRANSPARENT, Color32::TRANSPARENT));
        let opacity = surface.map_or(1., |(fill, _)| fill.a() as f32 / 255.);
        let lit = glow > 0.001;
        let stride = if lit { 10 } else { 3 };
        mesh.reserve_vertices(n * stride);
        mesh.reserve_triangles(n * stride * 2);
        let axis = Vec2::angled(self.angle + FRAC_PI_2);
        let radius = (self.outer + self.inner) * 0.5;
        let extent = (radius * (self.span * 0.5).sin()).max(0.1);
        let dark = fill.r() as u16 * 3 < fill.a() as u16;
        let hairline = (0.65 * scale).max(pixel * 0.55).min(c.corner * 0.8);
        let length = if lit {
            (0..n)
                .map(|j| c.points[j].p.distance(c.points[(j + 1) % n].p))
                .sum::<f32>()
        } else {
            1.
        };
        let mut distance = 0.;
        for (j, &Point { p, n: normal }) in c.points.iter().enumerate() {
            let base = if dark {
                let t = ((p - self.center).dot(axis) / extent).clamp(-1., 1.);
                fill.lerp_to_gamma(
                    Color32::WHITE.gamma_multiply(fill.a() as f32 / 255.),
                    t * t * 0.085,
                )
            } else {
                fill
            };
            let mut vertex = |d: f32, color| mesh.colored_vertex(p + normal * d, color);
            if lit {
                let (color, weight) = spark(distance / length, time);
                let strength = weight * glow.min(1.);
                let shine = color.gamma_multiply(opacity);
                let depth = (8. * scale).min(c.corner * 0.85);
                vertex(-depth, base);
                vertex(-depth * 0.58, base.lerp_to_gamma(shine, 0.10 * strength));
                vertex(-depth * 0.27, base.lerp_to_gamma(shine, 0.40 * strength));
                vertex(-depth * 0.08, base.lerp_to_gamma(shine, 0.77 * strength));
                vertex(
                    0.,
                    edge.lerp_to_gamma(
                        shine.lerp_to_gamma(Color32::WHITE.gamma_multiply(opacity), 0.60),
                        strength,
                    ),
                );
                for (d, alpha) in [(1., 0.98), (2.6, 0.76), (5., 0.40), (8., 0.13), (12., 0.)] {
                    vertex(d * scale, color.gamma_multiply(alpha * strength));
                }
                distance += p.distance(c.points[(j + 1) % n].p);
            } else {
                vertex(-hairline, base);
                vertex(0., edge);
                vertex(hairline, Color32::TRANSPARENT);
            }
        }
        if surface.is_some() {
            c.connect(&mut mesh, stride);
        } else {
            // The innermost row fades to transparent. Leave the area between
            // the two arcs completely unmeshed so the cached fill shows through.
            ribbon(&mut mesh, 0, n, stride);
        }
        mesh
    }
}

pub(super) fn ribbon(mesh: &mut Mesh, first: usize, count: usize, stride: usize) {
    for j in 0..count {
        let a = (first + j * stride) as u32;
        let b = (first + ((j + 1) % count) * stride) as u32;
        for k in 0..stride as u32 - 1 {
            mesh.add_triangle(a + k, b + k, a + k + 1);
            mesh.add_triangle(a + k + 1, b + k, b + k + 1);
        }
    }
}

/// Two moving highlights, fading between mint, white and violet.
/// Parameterize by arc length so the light never stalls on a corner.
fn spark(progress: f32, time: f32) -> (Color32, f32) {
    const STOPS: [(Color32, f32); 13] = [
        (Color32::from_rgb(9, 215, 186), 0.96),
        (Color32::from_rgb(97, 246, 220), 0.91),
        (Color32::from_rgb(232, 253, 255), 0.76),
        (Color32::from_rgb(195, 154, 255), 0.95),
        (Color32::from_rgb(154, 92, 255), 1.),
        (Color32::from_rgb(133, 73, 252), 0.57),
        (Color32::from_rgb(157, 102, 255), 0.08),
        (Color32::from_rgb(173, 180, 255), 0.05),
        (Color32::from_rgb(133, 242, 228), 0.33),
        (Color32::from_rgb(9, 215, 186), 0.96),
        (Color32::from_rgb(65, 232, 204), 0.43),
        (Color32::from_rgb(154, 255, 238), 0.15),
        (Color32::from_rgb(9, 215, 186), 0.96),
    ];
    let t = (progress * 2. - time * 0.31).rem_euclid(1.) * 12.;
    let i = (t as usize).min(STOPS.len() - 2);
    let (a, wa) = STOPS[i];
    let (b, wb) = STOPS[i + 1];
    let f = t - i as f32;
    (a.lerp_to_gamma(b, f), wa + (wb - wa) * f)
}

pub(super) fn halo(painter: &Painter, center: Pos2, radius: f32, glow: f32, time: f32, scale: f32) {
    let rect = egui::Rect::from_center_size(center, Vec2::splat(2. * radius));
    capsule_halo(painter, rect, glow, time, scale);
}

/// A horizontal capsule with a circular halo as the zero-length case.
pub(super) fn capsule_halo(painter: &Painter, rect: egui::Rect, glow: f32, time: f32, scale: f32) {
    halo_mesh(painter, rect, glow, time, scale, 1.);
}

pub(super) fn ellipse_halo(p: &Painter, center: Pos2, axes: Vec2, time: f32) {
    let rect = egui::Rect::from_center_size(center, Vec2::splat(2. * axes.x));
    halo_mesh(p, rect, 1., time, 1., axes.y / axes.x);
}

fn halo_mesh(painter: &Painter, rect: egui::Rect, glow: f32, time: f32, scale: f32, aspect: f32) {
    let radius = rect.height() * 0.5;
    if glow <= 0.001 || radius <= 0. || scale <= 0. {
        return;
    }
    let center = rect.center();
    let straight = (rect.width() - rect.height()).max(0.);
    let arc = PI * radius;
    let perimeter = TAU * radius + 2. * straight;
    let cap_steps = (radius * 1.5).clamp(24., 64.) as usize;
    let line_steps = (straight / 5.).ceil().min(64.) as usize;
    let count = 2 * (cap_steps + line_steps);
    let mut mesh = Mesh::default();
    let rings = [
        (-0.5, 0.),
        (0.5, 1.),
        (1.9, 0.95),
        (3.5, 0.55),
        (6., 0.21),
        (10., 0.),
    ];
    mesh.reserve_vertices(count * rings.len());
    mesh.reserve_triangles(count * (rings.len() - 1) * 2);
    let mut sample = |x: f32, n: Vec2, distance: f32| {
        // Phase zero is the rightmost point. Use actual path length for
        // continuous motion where the semicircles meet the straight edges.
        let progress = (distance - arc * 0.5) / perimeter;
        let (color, weight) = spark(progress - 0.095, time);
        let origin = center + Vec2::new(x, 0.);
        for (d, alpha) in rings {
            mesh.colored_vertex(
                origin + Vec2::new(n.x, n.y * aspect) * (radius + d * scale),
                color.gamma_multiply(glow * weight * alpha),
            );
        }
    };
    for (sign, start) in [(1., 0.), (-1., arc + straight)] {
        let x = sign * straight * 0.5;
        for j in 0..cap_steps {
            let t = j as f32 / cap_steps as f32;
            let n = sign * Vec2::angled(PI * t - FRAC_PI_2);
            sample(x, n, start + arc * t);
        }
        for j in 0..line_steps {
            let d = straight * (j as f32 / line_steps as f32);
            sample(x - sign * d, Vec2::new(0., sign), start + arc + d);
        }
    }
    ribbon(&mut mesh, 0, count, rings.len());
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wedge(span: f32, width: f32) -> Wedge {
        Wedge {
            center: egui::pos2(320., 280.),
            angle: -1.18,
            span,
            inner: 100.,
            outer: 100. + width,
            corner: 16.,
        }
    }

    #[test]
    fn rounded_caps_stay_in_the_sector_even_during_the_opening_sweep() {
        for (span, width) in [(1.52, 96.), (0.55, 40.), (0.18, 32.), (0.015, 0.75)] {
            let w = wedge(span, width);
            let contour = w.contour(Detail::Highlight).unwrap();
            for v in &contour.points {
                let d = v.p - w.center;
                assert!((w.inner - 0.001..=w.outer + 0.001).contains(&d.length()));
                assert!((d.angle() - w.angle).abs() <= span * 0.5 + 0.0001);
                assert!((v.n.length() - 1.).abs() < 0.001);
            }
            let mesh = w.mesh(Some((Color32::BLACK, Color32::GRAY)), 1., 2.5, 1., 1.);
            assert!(mesh.is_valid() && !mesh.indices.is_empty());
            assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
        }
        assert!(wedge(0., 90.).contour(Detail::Highlight).is_none());
        assert!(wedge(1., 0.).contour(Detail::Highlight).is_none());
    }

    #[test]
    fn mesh_tracks_the_hole_and_keeps_both_ends_rounded() {
        let w = wedge(1.52, 96.);
        let outline = w.contour(Detail::Highlight).unwrap();
        let first = outline.points[0];
        let last = outline.points[outline.outer_count - 1];
        assert!(first.p.distance(w.center) < w.outer - 10.);
        assert!(last.p.distance(w.center) < w.outer - 10.);
        let mesh = w.mesh(Some((Color32::WHITE, Color32::GRAY)), 0., 0., 1., 1.);
        for tri in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.vertices[i as usize].pos);
            assert!(w.center.distance(a + (b - a) / 3. + (c - a) / 3.) > w.inner - 1.4);
        }
    }

    #[test]
    fn glow_only_fades_to_transparent_without_covering_the_sector_center() {
        let w = wedge(1.52, 96.);
        let mesh = w.mesh(None, 1., 2.5, 1., 1.);
        assert!(mesh.is_valid() && !mesh.indices.is_empty());
        let count = w.contour(Detail::Highlight).unwrap().points.len();
        let stride = mesh.vertices.len() / count;
        for row in mesh.vertices.chunks_exact(stride) {
            assert_eq!(row[0].color, Color32::TRANSPARENT);
            assert_eq!(row[stride - 1].color, Color32::TRANSPARENT);
            assert!(row.iter().any(|v| v.color.a() > 0));
        }
        let center = w.center + Vec2::angled(w.angle) * ((w.inner + w.outer) * 0.5);
        for tri in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.vertices[i as usize].pos);
            // The triangle is contained by a disc around its first vertex.
            // Keep every such disc away from the middle of the sector.
            assert!(a.distance(center) > a.distance(b).max(a.distance(c)));
        }
    }
}
