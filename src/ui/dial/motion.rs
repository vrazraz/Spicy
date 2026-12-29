//! Time-based dial layout. All quantities use the reference's 800 × 1000 space.
use egui::Vec2;
use std::f32::consts::{PI, TAU};

pub(super) type Selection = Option<(usize, Option<usize>)>;

pub(super) fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}
pub(super) fn reveal(seconds: f32, i: usize) -> f32 {
    ease((seconds - 0.04 * i as f32) / 0.15)
}
pub(super) fn delta(a: f32, b: f32) -> f32 {
    (a - b + PI).rem_euclid(TAU) - PI
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Band {
    pub angle: f32,
    pub span: f32,
    pub inner: f32,
    pub outer: f32,
}
fn layout(focus: Option<usize>) -> [Band; 8] {
    std::array::from_fn(|i| {
        let neutral = -67.5 + 45. * i as f32;
        if let Some(focus) = focus {
            let offset = (i + 8 - focus) % 8;
            let dist = offset.min(8 - offset);
            // The neighboring sectors give up width symmetrically, so the
            // center angle of the expanded sector always stays under the hand.
            let span = [90_f32, 64., 37.25, 22.5, 22.5][dist];
            let shift = [0., 32., 37.625, 22.5, 0.][dist];
            Band {
                angle: (neutral + if offset > 4 { -shift } else { shift }).to_radians(),
                span: span.to_radians(),
                inner: [98., 103., 104., 104., 104.][dist],
                outer: [193., 180., 168., 157., 157.][dist],
            }
        } else {
            Band {
                angle: neutral.to_radians(),
                span: TAU / 8.,
                inner: 104.,
                outer: 164.,
            }
        }
    })
}

pub(super) struct Motion {
    bands: [Band; 8],
    start: [Band; 8],
    target: [Band; 8],
    pub resized: f64,
    pub selection: Selection,
    pub previous: Selection,
    pub changed: f64,
    pub branch: Option<usize>,
    pub branch_at: f64,
    pub pull: Vec2,
}
impl Default for Motion {
    fn default() -> Self {
        let bands = layout(None);
        Self {
            bands,
            start: bands,
            target: bands,
            resized: -1.,
            selection: None,
            previous: None,
            changed: -1.,
            branch: None,
            branch_at: -1.,
            pull: Vec2::ZERO,
        }
    }
}
impl Motion {
    pub fn bands(&self) -> &[Band; 8] {
        &self.bands
    }
    pub fn tick(&mut self, now: f64) {
        let t = ease((now - self.resized) as f32 / 0.19);
        for ((band, a), b) in self.bands.iter_mut().zip(&self.start).zip(&self.target) {
            let mix = |a: f32, b: f32| a + (b - a) * t;
            *band = Band {
                angle: mix(a.angle, b.angle),
                span: mix(a.span, b.span),
                inner: mix(a.inner, b.inner),
                outer: mix(a.outer, b.outer),
            };
        }
    }
    pub fn select(&mut self, next: Selection, now: f64) {
        if next == self.selection {
            return;
        }
        let group = next.map(|x| x.0);
        if group != self.selection.map(|x| x.0) {
            self.start = self.bands;
            self.target = layout(group);
            self.resized = now;
        }
        let expanded = next.and_then(|(i, sub)| sub.map(|_| i));
        if self.branch != expanded {
            self.branch = expanded;
            self.branch_at = now;
        }
        self.previous = self.selection;
        self.selection = next;
        self.changed = now;
    }
    pub fn point(&mut self, offset: Vec2, now: f64) {
        let r = offset.length();
        self.pull = offset.normalized() * (r / 180.).min(1.) * 7.;
        if !(78. ..=288.).contains(&r) {
            self.select(None, now);
            return;
        }
        let heading = offset.angle();
        let mut slot = self
            .bands
            .iter()
            .position(|b| delta(heading, b.angle).abs() <= b.span * 0.5)
            .unwrap_or_else(|| ((heading / TAU * 8. + 2.).floor() as i32).rem_euclid(8) as usize);
        if let Some(i) = self.branch {
            if r >= 168. && delta(heading, self.target[i].angle).abs() < PI * 0.25 + 0.02 {
                slot = i;
            }
        }
        let sub = if r >= 200. || self.branch == Some(slot) && r >= 168. {
            let d = delta(heading, (-67.5 + 45. * slot as f32).to_radians());
            Some(if d < -PI / 12. {
                0
            } else if d > PI / 12. {
                2
            } else {
                1
            })
        } else {
            None
        };
        self.select(Some((slot, sub)), now);
    }
}
