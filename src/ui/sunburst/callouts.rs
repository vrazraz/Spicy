//! Two landing-page callouts, anchored to the visible tops of root sectors.
use super::{SegmentKind, SunburstData, Wheel};
use crate::{i18n::format_size, scan::NodePath};
use egui::{
    pos2, text::LayoutJob, text::TextWrapping, vec2, Color32, FontFamily, FontId, Painter, Pos2,
    Rect, Stroke, StrokeKind,
};

pub(super) fn show(
    p: &Painter,
    rect: Rect,
    data: &SunburstData,
    wheel: &Wheel,
    describe: &impl Fn(&NodePath) -> (String, u64),
    pointer: Option<Pos2>,
    dark: bool,
) -> Option<usize> {
    let radius = wheel.radius();
    let center = wheel.center();
    let safe = rect.intersect(p.clip_rect()).shrink(12.);
    if radius < 145. || safe.width() < 560. {
        return None;
    }
    let (paper, ink, muted, edge, line) = if dark {
        (12, 252, 190, 44, 167)
    } else {
        (255, 19, 89, 231, 115)
    };
    let paper = Color32::from_gray(paper);
    let font = (radius * 0.052).round().clamp(12., 15.);
    let mut hit = None;
    for side in [1., -1.] {
        let target = center + vec2(0.68, -0.79) * (side * radius);
        let room = if side > 0. {
            safe.right() - target.x
        } else {
            target.x - safe.left()
        };
        if room < 128. || !safe.shrink(20.).y_range().contains(target.y) {
            continue;
        }
        // The resting position follows the camera but ignores magnification.
        // Hovering a sector must never move the badge out from under the mouse.
        let Some((i, _)) = data
            .segments
            .iter()
            .enumerate()
            .filter(|(_, s)| s.level == 1 && matches!(s.kind, SegmentKind::Regular))
            .filter_map(|(i, s)| {
                let v = (wheel.rest_anchor(i) - center) * side;
                if v.x < 0.04 * radius || v.y >= 0. {
                    return None;
                }
                let alignment = v.normalized().dot(vec2(1., -1.));
                Some((i, (s.end - s.start) * alignment))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            continue;
        };
        let seg = &data.segments[i];
        let (name, bytes) = describe(&seg.path);
        let size = p.layout_no_wrap(
            format_size(bytes),
            FontId::proportional(font * 0.9),
            Color32::from_gray(muted),
        );
        // Two 13pt insets, a 9pt swatch and two gaps of 8pt and 7pt.
        let fixed = 50. + size.size().x;
        if room < fixed + 40. {
            continue;
        }
        let mut job = LayoutJob::simple_singleline(
            name,
            FontId::new(font, FontFamily::Name("dial".into())),
            Color32::from_gray(ink),
        );
        job.wrap = TextWrapping::truncate_at_width((room - fixed).min(150.));
        let title = p.layout_job(job);
        let width = fixed + title.size().x;
        let badge = Rect::from_center_size(
            target + vec2(side * width * 0.5, 0.),
            vec2(width, font + 24.),
        );
        let over = pointer.is_some_and(|pt| badge.contains(pt));
        if over {
            hit = Some(i);
        }
        let color = if over || wheel.selected() == Some(i) {
            seg.color
        } else {
            seg.color.lerp_to_gamma(Color32::from_gray(128), 0.42)
        };
        let anchor = wheel.anchor(i);
        let bend = pos2(target.x - side * 24., target.y);
        let leader = Stroke::new(1.2, Color32::from_gray(line).gamma_multiply(0.86));
        p.line_segment([anchor, bend], leader);
        p.line_segment([bend, target], leader);
        p.circle(anchor, 4.6, color, Stroke::new(2., paper));
        let border = if over {
            color
        } else {
            Color32::from_gray(edge)
        };
        p.rect(
            badge,
            10,
            paper,
            Stroke::new(1., border),
            StrokeKind::Inside,
        );
        let left = badge.left_center();
        p.rect_filled(
            Rect::from_center_size(left + vec2(17.5, 0.), vec2(9., 9.)),
            3,
            color,
        );
        p.galley(
            left + vec2(30., -title.size().y * 0.5),
            title,
            Color32::WHITE,
        );
        p.galley(
            badge.right_center() - vec2(size.size().x + 13., size.size().y * 0.5),
            size,
            Color32::WHITE,
        );
    }
    hit
}
