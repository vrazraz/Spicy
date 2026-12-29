//! Startup disk picker. Equal sectors keep even a small drive easy to select.
use super::paint::field;
use super::radial::{available_radius, reveal, Slice, Wheel, HOVER_GAIN};
use crate::disks::Disk;
use crate::i18n::{self, format_size, format_size_pair, Lang};
use egui::{
    vec2, Align2, Color32 as Color, FontFamily, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke,
    Ui, Vec2,
};
use egui_phosphor::regular::HARD_DRIVES;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const COLORS: [Color; 8] = [
    Color::from_rgb(33, 96, 222),
    Color::from_rgb(115, 67, 208),
    Color::from_rgb(1, 122, 145),
    Color::from_rgb(199, 59, 98),
    Color::from_rgb(7, 124, 93),
    Color::from_rgb(182, 83, 8),
    Color::from_rgb(80, 81, 192),
    Color::from_rgb(165, 52, 145),
];

#[derive(Default)]
pub(in crate::ui) struct Picker {
    cached: Option<Cached>,
}

struct Cached {
    rect: Rect,
    count: usize,
    wheel: Wheel,
    opened: f64,
}

struct Layout {
    center: Pos2,
    outer: f32,
    inner: f32,
    hint: Pos2,
}

impl Layout {
    fn new(rect: Rect) -> Self {
        // Keep the complete caption above the floating elevation button,
        // including when both controls extend past the horizontal midpoint.
        let max_scale = 1. + HOVER_GAIN * 0.48;
        let outer = (rect.height() * 0.29)
            .min((rect.height() - 140.) / (2. * max_scale))
            .min(available_radius(rect) / max_scale)
            .max(12.);
        let inner = 0.52 * outer;
        let edge = outer * max_scale + 16.;
        let hint_limit = rect.bottom() - 73.;
        let center = egui::pos2(
            rect.center().x,
            (rect.center().y - 16.).min(hint_limit - edge - 24.),
        );
        let hint = egui::pos2(center.x, (center.y + edge + 38.).min(hint_limit));
        Self {
            center,
            outer,
            inner,
            hint,
        }
    }

    fn part(&self, i: usize, count: usize) -> (Slice, Color) {
        let step = TAU / count as f32;
        let slice = Slice {
            start: -FRAC_PI_2 + step * i as f32,
            end: -FRAC_PI_2 + step * (i + 1) as f32,
            inner: self.inner,
            outer: self.outer,
        };
        // Keep the two slices that meet at twelve o'clock distinguishable.
        let color = if i > 0 && i + 1 == count && i.is_multiple_of(COLORS.len()) {
            COLORS[2]
        } else {
            COLORS[i % COLORS.len()]
        };
        (slice, color)
    }
}

fn dial_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("dial".into()))
}

fn usage_track(p: &Painter, center: Pos2, slice: Slice, fraction: f32, alpha: f32) {
    let radius = slice.outer - (0.12 * (slice.outer - slice.inner)).clamp(7., 16.);
    let span = slice.span() - 2. * (0.21 * (slice.outer - slice.inner) + 5.) / radius;
    if span * radius < 46. {
        return;
    }
    let start = slice.angle() - span * 0.5;
    let weight = (radius / 64.).clamp(2., 3.5);
    for (amount, opacity) in [(1., 0.23), (fraction, 0.86)] {
        let sweep = span * amount;
        if sweep * radius < 0.5 {
            continue;
        }
        let steps = ((sweep * radius / 6.).ceil() as usize).clamp(2, 180);
        let points = (0..=steps)
            .map(|j| center + Vec2::angled(start + sweep * j as f32 / steps as f32) * radius)
            .collect();
        p.add(Shape::line(
            points,
            Stroke::new(weight, Color::WHITE.gamma_multiply(alpha * opacity)),
        ));
    }
}

fn label(p: &Painter, center: Pos2, slice: Slice, disk: &Disk, alpha: f32, ink: Color) {
    if alpha <= 0. {
        return;
    }
    let width = slice.outer - slice.inner;
    let radius = slice.inner + 0.46 * width;
    let point = center + Vec2::angled(slice.angle()) * radius;
    // Bound the lettering by the distance to both moving radial edges. A
    // crowded ring drops its secondary line before shrinking the drive letter.
    let chord = 2. * radius * (0.5 * slice.span().min(PI)).sin();
    let room = (chord - 7.).min(width * 0.84).max(8.);
    let size = (room * 0.48).clamp(10., 39.);
    let text = if room >= 22. {
        format!("{}:", disk.letter)
    } else {
        disk.letter.to_string()
    };
    let ratio = (disk.total_bytes > 0).then(|| disk.used_bytes() as f32 / disk.total_bytes as f32);
    let detail = ((room - 39.) / 9.).clamp(0., 1.);
    let text_color = ink.gamma_multiply(alpha);
    let mut shift = 0.;
    if let Some(fraction) = ratio.filter(|_| detail > 0.) {
        shift = size * 0.32 * detail;
        let pct = format!("{:.0}%", 100. * fraction);
        p.text(
            point + vec2(0., size * 0.58),
            Align2::CENTER_CENTER,
            pct,
            dial_font((size * 0.47).max(11.)),
            text_color.gamma_multiply(detail * 0.91),
        );
        usage_track(p, center, slice, fraction, alpha * detail);
    }
    p.text(
        point - vec2(0., shift),
        Align2::CENTER_CENTER,
        text,
        dial_font(size),
        text_color,
    );
}

impl Picker {
    pub fn show(&mut self, ui: &mut Ui, disks: &[Disk]) -> Option<usize> {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_rect_before_wrap().size(), Sense::click());
        let p = ui.painter_at(rect);
        let dark = ui.visuals().dark_mode;
        let ink = if dark {
            Color::WHITE
        } else {
            Color::from_rgb(12, 15, 22)
        };
        let muted = if dark {
            Color::from_rgb(193, 201, 217)
        } else {
            Color::from_rgb(68, 76, 90)
        };
        let layout = Layout::new(rect);
        let center = layout.center;
        let ru = i18n::current() == Lang::Ru;
        field(&p, rect, center, dark);
        let count = disks.len();
        if count == 0 {
            self.cached = None;
            p.text(
                center - vec2(0., 50.),
                Align2::CENTER_CENTER,
                HARD_DRIVES,
                dial_font(38.),
                muted,
            );
            let title = if ru {
                "Диски не найдены"
            } else {
                "No drives found"
            };
            let note = if ru {
                "Нажмите на значок папки справа"
            } else {
                "Click the folder icon on the right"
            };
            p.text(center, Align2::CENTER_CENTER, title, dial_font(25.), ink);
            p.text(
                center + vec2(0., 34.),
                Align2::CENTER_CENTER,
                note,
                dial_font(16.),
                muted,
            );
            return None;
        }

        let now = ui.input(|i| i.time);
        if self
            .cached
            .as_ref()
            .is_none_or(|c| c.count != count || c.rect != rect)
        {
            let opened = self
                .cached
                .as_ref()
                .filter(|c| c.count == count)
                .map_or(now, |c| c.opened);
            let wheel = Wheel::new(center, (0..count).map(|i| layout.part(i, count)));
            self.cached = Some(Cached {
                rect,
                count,
                wheel,
                opened,
            });
        }
        let state = self.cached.as_mut()?;
        let age = (now - state.opened) as f32;
        let wheel = &mut state.wheel;
        let hover = response.hover_pos();
        let selected = wheel.show(&p, hover, now, age, dark);
        for (i, disk) in disks.iter().enumerate() {
            let start = -FRAC_PI_2 + (TAU / count as f32) * i as f32;
            let amount = reveal(start, age);
            let slice = wheel.slice(i);
            let half = slice.span() * 0.5 * amount;
            label(
                &p,
                center,
                Slice {
                    start: slice.angle() - half,
                    end: slice.angle() + half,
                    outer: slice.inner + amount * (slice.outer - slice.inner),
                    ..slice
                },
                disk,
                ((amount - 0.65) / 0.35).clamp(0., 1.),
                if dark && selected == Some(i) {
                    Color::from_rgb(12, 15, 22)
                } else {
                    Color::WHITE
                },
            );
        }
        wheel.hub(
            &p,
            layout.inner - 0.07 * (layout.outer - layout.inner) - 5.,
            now,
            dark,
            |idx| {
                if let Some(disk) = idx.and_then(|i| disks.get(i)) {
                    let free = format_size(disk.free_bytes);
                    [
                        HARD_DRIVES.into(),
                        format!("{}:", disk.letter),
                        if ru {
                            format!("Свободно {free}")
                        } else {
                            format!("{free} free")
                        },
                    ]
                } else {
                    let total = disks
                        .iter()
                        .fold(0_u64, |sum, d| sum.saturating_add(d.total_bytes));
                    [
                        HARD_DRIVES.into(),
                        i18n::t("label.disks").into(),
                        format!("{} {}", i18n::t("label.total"), format_size(total)),
                    ]
                }
            },
        );
        if let Some(i) = selected {
            let disk = &disks[i];
            let (used, total) = format_size_pair(disk.used_bytes(), disk.total_bytes);
            let free = format_size(disk.free_bytes);
            super::segment_hint(ui, |ui, palette| {
                let (usage, space) = if ru {
                    (
                        format!("Занято {used} из {total}"),
                        format!("Свободно {free}"),
                    )
                } else {
                    (format!("{used} of {total} used"), format!("{free} free"))
                };
                ui.label(
                    egui::RichText::new(format!("{}:   {usage}", disk.letter)).color(palette.text),
                );
                ui.label(egui::RichText::new(space).color(palette.text_muted));
            });
        }
        let hint = if ru {
            "Нажмите на сектор, чтобы начать сканирование"
        } else {
            "Click a drive to start scanning"
        };
        p.text(
            layout.hint,
            Align2::CENTER_CENTER,
            hint,
            dial_font((layout.outer / 11.).clamp(14., 18.)),
            muted,
        );
        wheel.cursor(&p, hover);
        selected.filter(|_| response.clicked())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_drive_counts_fill_one_turn_and_leave_room_for_the_caption() {
        for size in [
            vec2(760., 432.),
            vec2(760., 480.),
            vec2(1100., 719.),
            vec2(790., 1400.),
        ] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let layout = Layout::new(rect);
            let rim = layout.outer + HOVER_GAIN * (layout.outer - layout.inner) + 16.;
            assert_eq!(layout.center.x, rect.center().x);
            assert!(layout.center.x + rim <= rect.right() + 0.001);
            assert!(layout.center.y - rim > rect.top());
            assert!(layout.center.y + rim < layout.hint.y - 19.);
            assert!(layout.hint.y <= rect.bottom() - 70.);
            for count in 1..=26 {
                let mut next = -FRAC_PI_2;
                for i in 0..count {
                    let (part, color) = layout.part(i, count);
                    assert!((part.start - next).abs() < 0.0001);
                    if count > 1 {
                        assert_ne!(color, layout.part((i + 1) % count, count).1);
                    }
                    next = part.end;
                }
                assert!((next - (TAU - FRAC_PI_2)).abs() < 0.0001);
            }
            assert!(layout.part(0, 2).0.angle().abs() < 0.0001);
            assert!((layout.part(1, 2).0.angle() - PI).abs() < 0.0001);
        }
    }
}
