use super::motion::*;
use egui::Vec2;
use std::f32::consts::TAU;

#[test]
fn hover_blends_thirty_percent_without_changing_sector_opacity() {
    use egui::Color32;
    let c = Color32::from_rgb(40, 120, 200);
    assert_eq!(
        super::hover_tint(c, false, 1.),
        Color32::from_rgb(28, 84, 140)
    );
    let light = super::hover_tint(c, true, 1.);
    for (actual, expected) in light.to_array().into_iter().zip([105, 161, 217, 255]) {
        assert!(actual.abs_diff(expected) <= 1);
    }
    for dark in [false, true] {
        assert_eq!(super::hover_tint(c, dark, 0.), c);
        let faded = c.gamma_multiply(0.35);
        assert_eq!(super::hover_tint(faded, dark, 1.).a(), faded.a());
        let scaled = super::hover_tint(c, dark, 1.).gamma_multiply(0.35);
        for (a, b) in super::hover_tint(faded, dark, 1.)
            .to_array()
            .into_iter()
            .zip(scaled.to_array())
        {
            assert!(a.abs_diff(b) <= 1);
        }
        assert_eq!(
            super::hover_tint(Color32::TRANSPARENT, dark, 1.),
            Color32::TRANSPARENT
        );
    }
}

#[test]
fn segment_hint_follows_the_cursor_inside_the_window_with_inverse_colors() {
    use egui::{pos2, CentralPanel, Context, Event, RawInput, Rect, Visuals};
    let screen = Rect::from_min_max(pos2(0., 0.), pos2(760., 520.));
    let ctx = Context::default();
    for dark in [true, false] {
        ctx.set_visuals(if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        });
        for cursor in [
            pos2(240., 190.),
            pos2(290., 195.),
            pos2(755., 515.),
            pos2(6., 6.),
        ] {
            let mut card = Rect::NOTHING;
            // The first pass measures the floating area.
            for _ in 0..2 {
                let input = RawInput {
                    screen_rect: Some(screen),
                    events: vec![Event::PointerMoved(cursor)],
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        super::segment_hint(ui, |ui, palette| {
                            assert_eq!(palette.surface.r() > 200, dark);
                            assert!(palette.surface.r().abs_diff(palette.text.r()) > 190);
                            ui.label("Folder");
                            ui.label("123 MB");
                            card = ui.min_rect().expand2(egui::vec2(13., 10.));
                        });
                    });
                });
            }
            assert!(screen.contains_rect(card));
            assert!((15. ..=31.).contains(&card.distance_to_pos(cursor)));
        }
    }
}

fn at(degrees: f32, r: f32) -> Vec2 {
    Vec2::angled(degrees.to_radians()) * r
}

#[test]
fn a_continuous_clockwise_sweep_keeps_the_selected_direction_fixed() {
    let mut wheel = Motion::default();
    assert_eq!(wheel.bands()[0].angle.to_degrees(), -67.5);
    wheel.point(at(-67.5, 137.), 0.);
    wheel.tick(0.21);
    let sectors = wheel.bands();
    assert!((sectors.iter().map(|s| s.span).sum::<f32>() - TAU).abs() < 0.0001);
    assert!((sectors[0].span.to_degrees() - 90.).abs() < 0.01);
    assert!((sectors[0].angle.to_degrees() + 67.5).abs() < 0.01);
    assert_eq!(sectors[0].outer, 193.);
    assert_eq!(sectors[4].outer, 157.);
    assert_eq!(wheel.selection, Some((0, None)));
    wheel.point(at(-27., 170.), 0.25);
    assert_eq!(wheel.selection, Some((0, None)));
    wheel.point(at(-19., 170.), 0.28);
    assert_eq!(wheel.selection, Some((1, None)));
    wheel.tick(0.49);
    assert!((wheel.bands()[1].angle.to_degrees() + 22.5).abs() < 0.01);
}
#[test]
fn pull_out_locks_the_primary_until_returning_inside() {
    let mut wheel = Motion::default();
    wheel.point(at(-112.5, 128.), 0.);
    wheel.tick(0.22);
    for (angle, sub) in [(-142.5, 0), (-112.5, 1), (-82.5, 2)] {
        wheel.point(at(angle, 225.), 0.25);
        assert_eq!(wheel.selection, Some((7, Some(sub))));
    }
    wheel.point(at(-87., 182.), 0.28);
    assert_eq!(wheel.selection, Some((7, Some(2))));
    wheel.point(at(-95., 128.), 0.32);
    assert_eq!(wheel.selection, Some((7, None)));
    wheel.point(at(-95., 24.), 0.4);
    assert_eq!(wheel.selection, None);
    wheel.tick(0.63);
    assert!(wheel.bands().iter().all(|s| s.outer == 164.));
}
#[test]
fn sectors_follow_the_reference_cascade() {
    assert!(reveal(0.10, 0) > 0.7);
    assert_eq!(reveal(0.10, 6), 0.);
    assert_eq!(reveal(0.43, 7), 1.);
}

use super::{Action, Dial, Input, Menu};
use crate::{i18n::Lang, theme::ThemeMode};
const MENU: Menu = Menu {
    viewing: false,
    lang: Lang::Ru,
};
fn cursor(p: Vec2, pressed: bool, released: bool) -> Input {
    Input {
        point: Some(p),
        pressed,
        released,
        down: pressed,
        focused: true,
        ..Default::default()
    }
}
#[test]
fn clicking_the_hub_cancels_without_running_a_sector() {
    let mut dial = Dial::default();
    dial.open(0.);
    dial.advance(0.6, cursor(Vec2::ZERO, true, false), &MENU);
    dial.advance(0.65, cursor(Vec2::ZERO, false, true), &MENU);
    assert_eq!(
        dial.advance(0.9, cursor(Vec2::ZERO, false, false), &MENU),
        None
    );
    assert!(!dial.visible());
}

#[test]
fn a_stationary_pointer_selects_the_sector_that_settled_under_it() {
    let mut dial = Dial::default();
    dial.open(0.);
    for (t, angle) in [(0.2, -67.5), (0.5, 75.), (0.8, 75.)] {
        dial.advance(t, cursor(at(angle, 140.), false, false), &MENU);
    }
    assert_eq!(dial.motion.selection, Some((3, None)));
}

#[test]
fn single_frame_click_uses_the_selected_tool() {
    let mut dial = Dial::default();
    dial.open(0.);
    let p = at(-22.5, 150.);
    dial.advance(0.4, cursor(p, true, true), &MENU);
    assert_eq!(
        dial.advance(0.7, cursor(p, false, false), &MENU),
        Some(Action::Theme(ThemeMode::System))
    );
    assert!(!dial.visible());
}

#[test]
fn dragging_back_to_center_cancels_the_selection() {
    let mut dial = Dial::default();
    dial.open(0.);
    dial.advance(0.1, cursor(Vec2::ZERO, true, false), &MENU);
    dial.advance(0.5, cursor(at(-67.5, 140.), false, false), &MENU);
    assert!(dial.motion.selection.is_some());
    dial.advance(0.6, cursor(Vec2::ZERO, false, true), &MENU);
    assert_eq!(
        dial.advance(0.85, cursor(Vec2::ZERO, false, false), &MENU),
        None
    );
    assert!(!dial.visible());
}

#[test]
fn drag_through_primary_commits_outer_action_once_after_close() {
    let mut dial = Dial::default();
    dial.open(0.);
    dial.advance(0.1, cursor(Vec2::ZERO, true, false), &MENU);
    dial.advance(0.35, cursor(at(-22.5, 145.), false, false), &MENU);
    dial.advance(0.65, cursor(at(7.5, 225.), false, false), &MENU);
    let action = dial.advance(0.7, cursor(at(7.5, 225.), false, true), &MENU);
    assert_eq!(action, None);
    let idle = || cursor(Vec2::ZERO, false, false);
    assert_eq!(
        dial.advance(0.91, idle(), &MENU),
        Some(Action::Theme(ThemeMode::Dark))
    );
    assert_eq!(dial.advance(1.2, idle(), &MENU), None);
}

#[test]
fn escape_while_dragging_does_not_dispatch_a_scan() {
    let mut dial = Dial::default();
    dial.open(0.);
    dial.advance(0.1, cursor(Vec2::ZERO, true, false), &MENU);
    dial.advance(0.5, cursor(at(112., 142.), false, false), &MENU);
    dial.dismiss(0.55);
    assert_eq!(
        dial.advance(0.8, cursor(at(112., 142.), false, true), &MENU),
        None
    );
    assert!(!dial.visible());
}

#[test]
fn edge_crossings_remain_gap_free_during_retargeting() {
    let mut m = Motion::default();
    for i in 0..100 {
        let now = i as f64 * 0.016;
        m.tick(now);
        if i % 4 == 0 {
            m.point(at(144. * i as f32, 153.), now);
        }
        let bands = m.bands();
        for j in 0..8 {
            let a = bands[j];
            let b = bands[(j + 1) % 8];
            assert!(delta(a.angle + 0.5 * a.span, b.angle - 0.5 * b.span).abs() < 0.0001);
        }
    }
}
