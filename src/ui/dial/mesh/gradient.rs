//! Moving rim lights. The timing is shared by chart sectors and controls.
use egui::{ecolor::hsv_from_rgb, Color32};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub(super) struct Gradient([Color32; 13]);

// Original mint and violet lights for buttons, menus, the loader and the hub.
pub(super) const UI: Gradient = Gradient([
    rgb(0x09d7ba),
    rgb(0x61f6dc),
    rgb(0xe8fdff),
    rgb(0xc39aff),
    rgb(0x9a5cff),
    rgb(0x8549fc),
    rgb(0x9d66ff),
    rgb(0xadb4ff),
    rgb(0x85f2e4),
    rgb(0x09d7ba),
    rgb(0x41e8cc),
    rgb(0x9affee),
    rgb(0x09d7ba),
]);

// Hue in degrees, leading accent, specular glint, trailing accent. Include
// the nine root hues plus intermediate colours used by drives and subfolders.
const RED: [u32; 3] = [0xff3866, 0xfff1dc, 0xff9a33];
const SILVER: [u32; 3] = [0x89b6de, 0xf5fbff, 0xc0b8ea];
const ANCHORS: &[(f32, [u32; 3])] = &[
    (0., RED),
    (12., [0xff4c58, 0xfff5dd, 0xffb932]),
    (36., [0xff6e24, 0xfff9dc, 0xffd43d]),
    (60., [0xffa526, 0xffffdf, 0xcbed26]),
    (92., [0xb8ed21, 0xf6ffdf, 0x32db73]),
    (130., [0x73ef48, 0xeaffed, 0x0edbad]),
    (166., [0x27ed90, 0xdffff8, 0x00cbed]),
    (190., [0x19f3d3, 0xe4fcff, 0x218dff]),
    (218., [0x1ed2ff, 0xeaf5ff, 0x7561ff]),
    (251., [0x598fff, 0xf0edff, 0xc05cff]),
    (274., [0x8658ff, 0xfbeaff, 0xfa60dd]),
    (309., [0xc458ff, 0xffebf7, 0xff5488]),
    (337., [0xff43b5, 0xffedf0, 0xff7954]),
    (360., RED),
];

impl Gradient {
    pub(super) fn for_segment(color: Color32) -> Self {
        // Match the chart's HSL hue in sRGB, before lighting or hover tint.
        let [r, g, b, _] = color.to_array();
        let (h, s, _) = hsv_from_rgb([r, g, b].map(|v| f32::from(v) / 255.));
        let hue = h * 360.;
        let next = ANCHORS.partition_point(|(angle, _)| *angle <= hue);
        let (start, a) = ANCHORS[next - 1];
        let (end, b) = ANCHORS[next];
        let t = (hue - start) / (end - start);
        // Keep the grey file aggregate and the slate free-space wedge neutral.
        let chroma = ((s - 0.15) / 0.30).clamp(0., 1.);
        let [lead, peak, tail] = std::array::from_fn(|i| {
            let accent = rgb(a[i]).lerp_to_gamma(rgb(b[i]), t);
            rgb(SILVER[i]).lerp_to_gamma(accent, chroma)
        });
        Self([
            lead,
            lead.lerp_to_gamma(peak, 0.4),
            peak,
            tail.lerp_to_gamma(peak, 0.4),
            tail,
            tail,
            tail,
            tail.lerp_to_gamma(lead, 0.5),
            lead.lerp_to_gamma(peak, 0.45),
            lead,
            lead.lerp_to_gamma(peak, 0.25),
            lead.lerp_to_gamma(peak, 0.55),
            lead,
        ])
    }

    pub(super) fn sample(&self, progress: f32, time: f32) -> (Color32, f32) {
        const WEIGHTS: [f32; 13] = [
            0.96, 0.91, 0.76, 0.95, 1., 0.57, 0.08, 0.05, 0.33, 0.96, 0.43, 0.15, 0.96,
        ];
        let t = (progress * 2. - time * 0.31).rem_euclid(1.) * 12.;
        let i = (t as usize).min(WEIGHTS.len() - 2);
        let f = t - i as f32;
        let color = self.0[i].lerp_to_gamma(self.0[i + 1], f);
        (color, WEIGHTS[i] + (WEIGHTS[i + 1] - WEIGHTS[i]) * f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::ecolor::rgb_from_hsv;

    #[test]
    fn palette_matches_anchors_and_interpolates_across_red() {
        for &(hue, colors) in ANCHORS {
            let [r, g, b] = rgb_from_hsv((hue / 360., 1., 1.)).map(|v| (255. * v).round() as u8);
            let gradient = Gradient::for_segment(Color32::from_rgb(r, g, b));
            for (stop, expected) in [0, 2, 4].into_iter().zip(colors) {
                for (a, b) in gradient.0[stop]
                    .to_array()
                    .into_iter()
                    .zip(rgb(expected).to_array())
                {
                    assert!(a.abs_diff(b) <= 2, "hue {hue}, stop {stop}");
                }
            }
        }
        let mid = Gradient::for_segment(rgb(0xff6600));
        assert_eq!(
            mid.0[0],
            rgb(ANCHORS[1].1[0]).lerp_to_gamma(rgb(ANCHORS[2].1[0]), 0.5)
        );
    }

    #[test]
    fn neutral_segments_keep_silver_and_all_rims_keep_the_original_animation() {
        for color in [Color32::GRAY, rgb(0x5a6068), Color32::BLACK] {
            let g = Gradient::for_segment(color);
            assert_eq!(g.0[0], rgb(SILVER[0]));
            assert_eq!(g.0[0], g.0[12]);
            for time in [0., 0.5, 0.9, 3.3] {
                assert_eq!(g.sample(0.16, time).1, UI.sample(0.16, time).1);
            }
        }
        assert_eq!(UI.sample(0., 0.).0, rgb(0x09d7ba));
    }
}
