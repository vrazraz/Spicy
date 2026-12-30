use super::{
    combine_paths, format_size, i18n, sunburst, t, FsTree, Lang, NodePath, Palette, SegmentKind,
    SpicyApp,
};
use crate::ai::{
    self, Agent, Connection, Error, Event, Explanation, Item, Reply, Report, Request, Task,
};
use egui::{
    vec2, Align, Color32, Context, Frame, Layout, RichText, ScrollArea, Stroke, TextEdit, Ui,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

mod panels;
pub(super) fn green(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(40, 210, 140)
    } else {
        Color32::from_rgb(0, 116, 75)
    }
}

fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == Lang::Ru {
        ru
    } else {
        en
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Panel {
    Settings,
    Explain,
    Review,
}
#[derive(Default)]
pub(super) struct Assistant {
    active: Option<Connection>,
    draft: Option<Connection>,
    sources: Vec<Connection>,
    panel: Option<Panel>,
    task: Option<Task>,
    progress: (usize, usize),
    error: Option<Error>,
    target: Option<(PathBuf, u64)>,
    explanation: Option<Explanation>,
    report: Option<Report>,
}

impl Assistant {
    pub(super) fn is_open(&self) -> bool {
        self.panel.is_some()
    }
    pub(super) fn connected(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn has_report(&self) -> bool {
        self.report.is_some()
    }
    pub(super) fn settings(&mut self) {
        self.panel = Some(Panel::Settings);
        self.error = None;
        if !self.connected() {
            self.sources = ai::detect();
            self.draft = self.sources.first().cloned();
        }
    }
    fn close(&mut self) {
        self.task = None;
        self.draft = None;
        self.panel = None;
        self.error = None;
        self.explanation = None;
        self.target = None;
    }
    pub(super) fn reset_view(&mut self) {
        self.report = None;
        if self.panel != Some(Panel::Settings) {
            self.close()
        }
    }
    fn launch(&mut self, ctx: &Context, agent: Connection, request: Request) {
        self.error = None;
        self.task = Some(Task::start(ctx.clone(), agent, request, i18n::current()));
    }
    pub(super) fn explain(&mut self, ctx: &Context, tree: &FsTree, path: &NodePath) {
        let (Some(agent), Some(item)) = (self.active.clone(), Item::new(tree, path, 0, true))
        else {
            return;
        };
        self.close();
        self.target = Some((item.path.clone(), item.bytes));
        self.panel = Some(Panel::Explain);
        self.launch(ctx, agent, Request::Explain(item));
    }
    pub(super) fn status(&mut self, ui: &mut Ui) {
        let Some(r) = &self.report else { return };
        let title = if r.entries.is_empty() {
            tr("Нет кандидатов", "No candidates").to_owned()
        } else {
            format!("{} · {}", r.entries.len(), format_size(r.bytes))
        };
        ui.separator();
        if ui
            .small_button(
                RichText::new(format!("{}  {title}", icon::BROOM))
                    .color(green(ui.visuals().dark_mode)),
            )
            .on_hover_text(t("ai.analyze"))
            .clicked()
        {
            self.panel = Some(Panel::Review)
        }
    }
    pub(super) fn hint(&self, ui: &mut Ui, path: &Path, palette: &Palette) {
        if let Some(item) = self
            .report
            .as_ref()
            .and_then(|r| r.entries.iter().find(|e| e.path == path))
        {
            ui.label(
                RichText::new(tr("Кандидат на очистку", "Cleanup candidate"))
                    .color(green(palette.surface.r() < 128))
                    .strong(),
            );
            ui.label(RichText::new(&item.reason).color(palette.text));
        }
    }
}

impl SpicyApp {
    pub(super) fn open_review(&mut self) {
        if !self.assistant.connected() {
            return;
        }
        self.ensure_sunburst_cache();
        let Some(data) = &self.sunburst_cache else {
            return;
        };
        let count = data
            .segments
            .iter()
            .filter(|s| matches!(s.kind, SegmentKind::Regular))
            .count();
        if count > 0 {
            self.assistant.close();
            self.assistant.progress = (0, count);
            self.assistant.panel = Some(Panel::Review);
        }
    }
    fn run_review(&mut self, ctx: &Context) {
        let (Some(connection), Some(tree), Some(data)) = (
            self.assistant.active.clone(),
            &self.tree,
            &self.sunburst_cache,
        ) else {
            return;
        };
        let items: Vec<_> = data
            .segments
            .iter()
            .enumerate()
            .filter(|(_, s)| matches!(s.kind, SegmentKind::Regular))
            .filter_map(|(idx, s)| {
                Item::new(tree, &combine_paths(&self.current, &s.path), idx, false)
            })
            .collect();
        if items.is_empty() {
            return;
        }
        self.assistant.progress = (0, items.len());
        self.assistant
            .launch(ctx, connection, Request::Review(items));
    }
    fn set_report(&mut self, report: Option<Report>) {
        if let Some(data) = &mut self.sunburst_cache {
            let mut marked = Vec::new();
            if let Some(r) = &report {
                if !r.entries.is_empty() {
                    marked.resize(data.segments.len(), false);
                    for entry in &r.entries {
                        marked[entry.id] = true
                    }
                }
            }
            sunburst::highlight(data, self.sunburst_baked.as_mut(), &marked);
        }
        self.assistant.report = report;
    }
    pub(super) fn poll_assistant(&mut self) {
        while let Some(task) = &self.assistant.task {
            let response = match task.rx.try_recv() {
                Ok(Event::Progress(i, total)) => {
                    self.assistant.progress = (i, total);
                    continue;
                }
                Ok(Event::Done(result)) => result,
                Err(crossbeam_channel::TryRecvError::Empty) => return,
                Err(crossbeam_channel::TryRecvError::Disconnected) => Err(Error::Unavailable),
            };
            self.assistant.task = None;
            match response {
                Ok(Reply::Connected(connection)) => {
                    self.assistant.draft = None;
                    self.assistant.active = Some(connection);
                }
                Ok(Reply::Explained(answer)) => self.assistant.explanation = Some(answer),
                Ok(Reply::Reviewed(report)) => self.set_report(Some(report)),
                Err(err) => self.assistant.error = Some(err),
            }
        }
    }
    pub(super) fn assistant_dialog(&mut self, ctx: &Context, pal: &Palette) {
        let Some(panel) = self.assistant.panel else {
            return;
        };
        let card = Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1., pal.divider))
            .corner_radius(16)
            .inner_margin(22);
        let response = egui::Modal::new("spicy-assistant".into())
            .frame(card)
            .backdrop_color(Color32::from_black_alpha(125))
            .show(ctx, |ui| {
                let width = (ctx.screen_rect().width() - 72.).clamp(270., 454.);
                ui.set_width(width);
                ui.set_max_height((ctx.screen_rect().height() - 84.).max(195.));
                ui.spacing_mut().item_spacing = vec2(8., 8.);
                ui.spacing_mut().button_padding = vec2(12., 7.);
                let mut action = Action::Idle;
                ui.horizontal(|ui| {
                    let title = match panel {
                        Panel::Settings => tr("ИИ-агент", "AI agent"),
                        Panel::Explain => t("ai.explain"),
                        Panel::Review => tr("Анализ сегментов", "Segment analysis"),
                    };
                    ui.label(RichText::new(icon::SPARKLE).size(25.).color(pal.accent));
                    ui.label(RichText::new(title).size(20.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new(icon::X).size(18.)).frame(false))
                            .on_hover_text(t("btn.close"))
                            .clicked()
                        {
                            action = Action::Close
                        }
                    });
                });
                ui.add_space(3.);
                let body = ScrollArea::vertical()
                    .id_salt("assistant-body")
                    .max_height((ctx.screen_rect().height() - 136.).max(140.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let a = &mut self.assistant;
                        let next = if a.task.is_some() {
                            a.working(ui, panel, pal)
                        } else if panel == Panel::Settings {
                            a.settings_content(ui, pal)
                        } else if panel == Panel::Explain {
                            a.explain_content(ui, pal)
                        } else {
                            a.review_content(ui, pal)
                        };
                        if let Some(e) = a.error {
                            ui.colored_label(ui.visuals().error_fg_color, panels::message(e));
                        }
                        next
                    })
                    .inner;
                if matches!(action, Action::Close) {
                    action
                } else {
                    body
                }
            });
        let action = if response.should_close() {
            Action::Close
        } else {
            response.inner
        };
        match action {
            Action::Idle => return,
            Action::Close => self.assistant.close(),
            Action::Connect => {
                if let Some(c) = self.assistant.draft.clone() {
                    self.assistant.launch(ctx, c, Request::Connect)
                }
            }
            Action::Disconnect => {
                self.set_report(None);
                self.assistant = Assistant::default();
                self.assistant.settings();
            }
            Action::Clear => {
                self.set_report(None);
                self.assistant.close();
            }
            Action::Review => self.run_review(ctx),
            Action::Cancel => {
                self.assistant.task = None;
                if panel != Panel::Settings {
                    self.assistant.close()
                }
            }
        }
        ctx.request_repaint();
    }
}
enum Action {
    Idle,
    Close,
    Connect,
    Disconnect,
    Clear,
    Review,
    Cancel,
}
