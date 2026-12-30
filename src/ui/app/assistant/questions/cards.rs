use super::*;
use crate::theme::blend;
use egui::{pos2, Painter, Rect, Sense, UiBuilder};

pub struct Placement {
    pub chart: Rect,
    pub(super) lanes: [Option<Rect>; 2],
    single: bool,
}

impl Questions {
    pub(in crate::ui::app) fn layout(&self, outer: Rect, controls: Rect) -> Placement {
        let mut placement = Placement {
            chart: outer,
            lanes: [None, None],
            single: outer.width() < 1060.,
        };
        let Some(first) = self.entries.first() else {
            return placement;
        };
        // Cards sit in free space beside the chart. Only shrink the chart
        // when it would run under a card. Never cover clickable sectors.
        let width = if placement.single {
            (outer.width() * 0.34).clamp(264., 312.)
        } else {
            (outer.width() * 0.25).clamp(272., 334.)
        };
        let margin = 12.;
        for (side, left) in [true, false].into_iter().enumerate() {
            let occupied = if placement.single {
                first.left == left
            } else {
                self.entries.iter().any(|q| q.left == left)
            };
            if !occupied {
                continue;
            }
            let mut lane = outer.shrink(margin);
            if left {
                lane.max.x = lane.min.x + width;
                placement.chart.min.x = lane.max.x + margin;
            } else {
                lane.min.x = lane.max.x - width;
                placement.chart.max.x = lane.min.x - margin;
            }
            if lane.intersects(controls) {
                if controls.center().y < lane.center().y {
                    lane.min.y = controls.bottom() + 4.;
                } else {
                    lane.max.y = controls.top() - 4.;
                }
            }
            placement.lanes[side] = Some(lane);
        }
        // Keep the hub centered on wide monitors, and shift it just far
        // enough on smaller ones. The remaining space stays interactive.
        // Search results can make the chart very short. Preserve horizontal
        // room for the right-click hint and for dragging the wheel.
        let r = placement
            .chart
            .height()
            .max(440.)
            .min(placement.chart.width())
            * 0.5;
        let x = outer
            .center()
            .x
            .max(placement.chart.left() + r)
            .min(placement.chart.right() - r);
        let radius = (x - placement.chart.left()).min(placement.chart.right() - x);
        placement.chart.min.x = x - radius;
        placement.chart.max.x = x + radius;
        placement
    }

    pub(in crate::ui::app) fn show(
        &mut self,
        canvas: &mut Ui,
        layout: Placement,
        baked: Option<&BakedSunburst>,
        pal: &Palette,
    ) {
        let mut remove = None;
        let mut animating = false;
        let time = canvas.input(|i| i.time) as f32;
        for (side, lane) in layout.lanes.into_iter().enumerate() {
            let Some(mut lane) = lane else {
                self.heights[side] = 0.;
                continue;
            };
            let left = side == 0;
            // Center short stacks. When the answers overflow, use all the
            // available height and let the user scroll this side independently.
            lane.min.y += (lane.height() - self.heights[side].max(94.)).max(0.) * 0.46;
            let mut column = canvas.new_child(
                UiBuilder::new()
                    .id_salt(("question-lane", side))
                    .max_rect(lane),
            );
            column.shrink_clip_rect(lane);
            column.spacing_mut().item_spacing.y = 10.;
            let painter = canvas.painter();
            let scroll = ScrollArea::vertical()
                .id_salt("question-scroll")
                .auto_shrink([false, true])
                .animated(false)
                .show(&mut column, |ui| {
                    for q in self
                        .entries
                        .iter_mut()
                        .rev()
                        .filter(|q| layout.single || q.left == left)
                    {
                        let anchor = baked.and_then(|b| q.anchor.point(b, left));
                        let tint = q.tint(ui.visuals().dark_mode);
                        let card = ui
                            .push_id(q.id, |ui| q.card(ui, pal, tint, time, anchor.is_some()))
                            .inner;
                        if card.inner {
                            remove = Some(q.id);
                        }
                        if q.focus {
                            card.response.scroll_to_me(Some(Align::TOP));
                            q.focus = false;
                        }
                        let visible = card.response.rect.intersect(lane);
                        if visible.height() < 4. {
                            continue;
                        }
                        animating |= q.state.pending();
                        if let Some(start) = anchor {
                            let dy = (visible.height() * 0.5 - 24.).max(0.);
                            let y = visible.center().y;
                            let edge = if left {
                                visible.right()
                            } else {
                                visible.left()
                            };
                            let end = pos2(edge, start.y.clamp(y - dy, y + dy));
                            leader(
                                painter,
                                start,
                                end,
                                tint,
                                pal,
                                card.response.contains_pointer(),
                            );
                        }
                    }
                });
            if (self.heights[side] - scroll.content_size.y).abs() > 0.5 {
                self.heights[side] = scroll.content_size.y;
                canvas.ctx().request_repaint();
            }
        }
        if let Some(id) = remove {
            // Dropping only this Task signals its process or closes its socket.
            self.entries.retain(|q| q.id != id);
            canvas.ctx().request_repaint();
        } else if animating {
            canvas
                .ctx()
                .request_repaint_after(std::time::Duration::from_millis(24));
        }
    }
}

fn leader(p: &Painter, start: Pos2, end: Pos2, tint: Color32, pal: &Palette, hover: bool) {
    use egui::epaint::CubicBezierShape;
    let d = (end.x - start.x) * 0.42;
    let points = [start, start + vec2(d, 0.), end - vec2(d, 0.), end];
    let w = if hover { 2. } else { 1.3 };
    for stroke in [
        Stroke::new(w + 2., pal.surface.gamma_multiply(0.56)),
        Stroke::new(w, tint),
    ] {
        p.add(CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            stroke,
        ));
    }
    p.circle_filled(start, 6., pal.surface);
    p.circle_filled(start, 3.6, tint);
    p.circle_filled(end, 2.6, tint);
}

impl Question {
    fn tint(&self, dark: bool) -> Color32 {
        const DARK: [[u8; 3]; 5] = [
            [122, 178, 255],
            [191, 154, 255],
            [86, 214, 200],
            [255, 171, 112],
            [255, 142, 184],
        ];
        const LIGHT: [[u8; 3]; 5] = [
            [35, 100, 208],
            [121, 70, 192],
            [0, 123, 117],
            [172, 83, 16],
            [176, 50, 102],
        ];
        let colors = if dark { DARK } else { LIGHT };
        let [r, g, b] = colors[(self.id as usize - 1) % colors.len()];
        Color32::from_rgb(r, g, b)
    }
    fn card(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        tint: Color32,
        time: f32,
        linked: bool,
    ) -> egui::InnerResponse<bool> {
        let pending = self.state.pending();
        let cancel = tr("Остановить запрос", "Stop request");
        let mut remove = false;
        Frame::new()
            .corner_radius(14)
            .stroke(Stroke::new(1., blend(pal.divider, tint, 0.42)))
            .fill(blend(pal.surface, tint, 0.04))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(6., 6.);
                ui.spacing_mut().button_padding = vec2(3., 3.);
                let title = self
                    .path
                    .file_name()
                    .unwrap_or(self.path.as_os_str())
                    .to_string_lossy();
                ui.horizontal(|ui| {
                    let (area, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                    sparkles(
                        ui.painter(),
                        area.center(),
                        tint,
                        pending.then_some(time + self.id as f32),
                    );
                    let buttons = if pending { 32. } else { 62. };
                    ui.allocate_ui_with_layout(
                        vec2((ui.available_width() - buttons).max(32.), 24.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(title.as_ref()).size(15.).strong())
                                    .truncate(),
                            )
                            .on_hover_text(self.path.display().to_string());
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut button = |glyph: &str, hint: &str| {
                            ui.add_sized(
                                [23., 23.],
                                egui::Button::new(
                                    RichText::new(glyph).size(17.).color(pal.text_muted),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(hint)
                            .clicked()
                        };
                        remove = button(icon::X, if pending { cancel } else { t("btn.close") });
                        if !pending {
                            let (glyph, hint) = if self.collapsed {
                                (icon::CARET_DOWN, tr("Развернуть ответ", "Expand answer"))
                            } else {
                                (icon::CARET_UP, tr("Свернуть ответ", "Collapse answer"))
                            };
                            if button(glyph, hint) {
                                self.collapsed = !self.collapsed;
                            }
                        }
                    });
                });
                let mut size = format_size(self.bytes);
                if !linked {
                    size.push_str(tr("  ·  Вне диаграммы", "  ·  Off chart"));
                }
                ui.horizontal(|ui| {
                    ui.add_space(30.);
                    ui.label(RichText::new(size).size(12.).color(pal.text_muted))
                        .on_hover_text(self.path.display().to_string());
                });
                match &self.state {
                    State::Thinking(_) | State::Queued(..) => {
                        ui.horizontal(|ui| {
                            let label = if matches!(self.state, State::Queued(..)) {
                                tr("В очереди…", "Queued…")
                            } else {
                                tr("Думаю…", "Thinking…")
                            };
                            let pulse = (time * 3.6).sin() * 0.17 + 0.17;
                            ui.label(
                                RichText::new(label)
                                    .color(blend(tint, pal.text, pulse))
                                    .size(14.),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let stop =
                                    format!("{}  {}", icon::STOP_CIRCLE, tr("Остановить", "Stop"));
                                remove |= ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(stop).size(13.).color(pal.text),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(cancel)
                                    .clicked();
                            });
                        });
                    }
                    _ if self.collapsed => {}
                    State::Failed(err) => {
                        ui.colored_label(ui.visuals().error_fg_color, panels::message(*err));
                    }
                    State::Answer(answer) => {
                        ui.separator();
                        for (heading, text) in [
                            (tr("Что внутри", "Contents"), &answer.contents),
                            (tr("Для чего нужно", "Purpose"), &answer.purpose),
                            (tr("Можно ли удалить", "Can I delete it?"), &answer.advice),
                        ] {
                            ui.label(RichText::new(heading).strong().size(13.).color(tint));
                            ui.label(RichText::new(text).size(13.))
                                .on_hover_cursor(egui::CursorIcon::Text);
                        }
                        ui.separator();
                        let verdict = if answer.candidate {
                            tr("Проверьте перед очисткой", "Check before cleanup")
                        } else {
                            tr("Лучше сохранить", "Keep this item")
                        };
                        ui.label(
                            RichText::new(format!("{}  {verdict}", icon::SHIELD_CHECK))
                                .size(13.)
                                .color(tint),
                        );
                        ui.label(
                            RichText::new(tr("ИИ может ошибаться.", "AI can make mistakes."))
                                .size(12.)
                                .color(pal.text_muted),
                        );
                    }
                }
                remove
            })
    }
}

// Three four-point stars, breathing out of phase. Geometry changes at a
// fixed cadence only while the corresponding question is still pending.
fn sparkles(p: &Painter, center: Pos2, tint: Color32, time: Option<f32>) {
    use std::f32::consts::TAU;
    let mut mesh = egui::Mesh::default();
    for (i, (x, y, size)) in [(-2., 2., 9.5), (6., -6., 4.7), (-7., -7., 2.9)]
        .into_iter()
        .enumerate()
    {
        let wave = time.map_or(1., |t| 0.5 + 0.5 * (t * 4.6 - i as f32 * 1.9).sin());
        let r = size * (0.60 + wave * 0.40);
        let origin = center + vec2(x, y + (1. - wave) * 1.8);
        let color = tint.gamma_multiply(0.48 + 0.52 * wave);
        let start = mesh.vertices.len() as u32;
        mesh.colored_vertex(origin, color);
        for j in 0..24 {
            let (sin, cos) = (TAU * j as f32 / 24.).sin_cos();
            mesh.colored_vertex(origin + vec2(cos.powi(3), sin.powi(3)) * r, color);
            mesh.add_triangle(start, start + 1 + j, start + 1 + (j + 1) % 24);
        }
    }
    p.add(mesh);
}
