//! Indeterminate scan indicator. The ring moves independently of the counters.
use super::mesh::{halo, Wedge};
use super::paint::field;
use crate::i18n::{format_count, format_size, t};
use egui::{
    text::{LayoutJob, TextWrapping},
    vec2, Color32 as Color, FontFamily, FontId, Painter, Pos2, Stroke, Ui,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

fn orbit(p: &Painter, center: Pos2, scale: f32, dark: bool, time: f32) {
    let phase = TAU * (time / 2.4).fract();
    let head = phase - FRAC_PI_2;
    let (pearl, line) = if dark {
        (Color::from_rgb(60, 67, 83), Color::from_rgb(79, 87, 103))
    } else {
        (
            Color::from_rgb(229, 233, 241),
            Color::from_rgb(216, 222, 232),
        )
    };

    // Paint the wide sector last so its moving rim can spill into the gaps.
    let lead = TAU * (0.225 + 0.025 * (2. * phase).sin());
    let step = (TAU - lead) / 7.;
    for i in (0..8).rev() {
        let active = i == 0;
        let offset = if active {
            0.
        } else {
            0.5 * lead + (i as f32 - 0.5) * step
        };
        let lift = if active {
            1.
        } else {
            0.24 * (1. + offset.cos())
        };
        let wedge = Wedge {
            center,
            angle: head + offset,
            span: (if active { lead } else { step }) - 0.047,
            inner: (108. - 5. * lift) * scale,
            outer: (146. + 25. * lift) * scale,
            corner: 13. * scale,
        };
        if active {
            wedge.paint(
                p,
                Color::from_rgb(12, 15, 22),
                Color::from_gray(38),
                1.,
                time,
                scale,
            );
        } else {
            wedge.paint(p, pearl, line, 0., time, scale);
        }
    }
}

pub(in crate::ui) fn show(ui: &mut Ui, root: &str, files: u64, bytes: u64, current: &str) {
    let rect = ui.available_rect_before_wrap();
    let p = ui.painter_at(rect);
    let dark = ui.visuals().dark_mode;
    let scale = (rect.width() / 462.)
        .min(rect.height() / 502.)
        .clamp(0.35, 1.22);
    let center = rect.center() - vec2(0., 24. * scale);
    let (time, focused) = ui.input(|i| ((i.time % 600.) as f32, i.focused));
    ui.ctx()
        .request_repaint_after(Duration::from_millis(if focused { 16 } else { 100 }));
    field(&p, rect, center, dark);
    orbit(&p, center, scale, dark, time);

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
    halo(&p, center, 94. * scale, 0.35, time, scale);
    p.circle(
        center,
        94. * scale,
        paper,
        Stroke::new(scale, muted.gamma_multiply(0.18)),
    );
    let label = |text: String, y: f32, size: f32, width: f32, color| {
        let font = FontId::new(size * scale, FontFamily::Name("dial".into()));
        let mut job = LayoutJob::simple_singleline(text, font, color);
        job.wrap = TextWrapping::truncate_at_width((width * scale).min(rect.width() * 0.9));
        let galley = p.layout_job(job);
        let pos = center + vec2(0., y * scale) - 0.5 * galley.size();
        p.galley(pos, galley, color);
    };
    let name = root
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(root);
    label(
        egui_phosphor::regular::HARD_DRIVES.into(),
        -52.,
        28.,
        60.,
        ink,
    );
    let title_size = if name.chars().count() <= 6 { 35. } else { 21. };
    label(name.into(), -14., title_size, 164., ink);
    label(format_size(bytes), 22., 18., 158., ink);
    label(
        format!("{}  {}", t("label.files"), format_count(files)),
        47.,
        14.,
        148.,
        muted,
    );
    label(format!("{}…", t("label.scanning")), 210., 19., 300., ink);
    let path = if current.is_empty() { root } else { current };
    label(path.into(), 236., 14., 640., muted);
}
