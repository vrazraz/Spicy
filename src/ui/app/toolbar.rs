//! Fixed navigation buttons flank the scrollable path. Preferences float beside UAC.
use super::{
    dial, file_ops, i18n, search, t, Action, Lang, NodePath, Palette, SpicyApp, State, ThemeMode,
};
use crate::scan::ChildRef;
use egui::{
    vec2, Align, Align2, Area, Context, FontId, Frame, Layout, Margin, Order, Rect, RichText,
    Sense, Ui, Vec2,
};
use egui_phosphor::regular as icon;

const GAP: f32 = 6.;
const FOOTER_SIDE: f32 = 34.;
pub(super) const LOGO_SPACE: f32 = 32. + GAP;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tool {
    Home,
    Back,
    Results,
    Folder,
    Refresh,
    Reload,
    Search,
    Assistant,
    Analyze,
    Stop,
    Language,
    Theme,
}

impl Tool {
    fn appearance(self, theme: ThemeMode) -> (&'static str, &'static str) {
        use Tool::*;
        let (glyph, key) = match self {
            Home => (icon::HOUSE, "btn.home"),
            Back => (icon::ARROW_LEFT, "btn.back"),
            Results => (icon::ARROW_LEFT, "btn.results"),
            Folder => (icon::FOLDER_OPEN, "btn.pick_folder"),
            Refresh => (icon::ARROW_CLOCKWISE, "btn.refresh"),
            Reload => (icon::ARROW_CLOCKWISE, "btn.reload_drives"),
            Search => (icon::MAGNIFYING_GLASS, "btn.search"),
            Assistant => (icon::SPARKLE, "ai.settings"),
            Analyze => (icon::BROOM, "ai.analyze"),
            Stop => (icon::STOP_CIRCLE, "btn.cancel"),
            Language => (icon::TRANSLATE, "btn.language"),
            Theme => match theme {
                ThemeMode::System => (icon::CIRCLE_HALF, "btn.light"),
                ThemeMode::Light => (icon::SUN, "btn.dark"),
                ThemeMode::Dark => (icon::MOON, "btn.system"),
            },
        };
        (glyph, t(key))
    }
}

impl SpicyApp {
    fn paint_logo(&self, painter: &egui::Painter, center: egui::Pos2, side: f32) {
        painter.image(
            self.logo.id(),
            Rect::from_center_size(center, Vec2::splat(side)),
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
    }

    fn toolbar_logo(&self, ui: &mut Ui, pal: &Palette, height: f32) {
        let rect = ui.allocate_space(vec2(LOGO_SPACE - GAP, height)).1;
        let side = (height - 3.).min(26.);
        self.paint_logo(
            ui.painter(),
            rect.left_center() + vec2(side * 0.5, 0.),
            side,
        );
        ui.painter().vline(
            rect.right(),
            rect.shrink(5.).y_range(),
            egui::Stroke::new(1., pal.divider),
        );
    }

    pub(super) fn toggle_search(&mut self) {
        self.search_open = !self.search_open;
        self.search_scope = search::Scope::All;
        if !self.search_open {
            self.search_query.clear();
            self.search_results.clear();
        }
    }

    fn activate_tool(&mut self, tool: Tool, ctx: &Context) -> Result<(), String> {
        use Tool::*;
        match tool {
            Home | Reload => self.choose_drive(),
            Back => self.go_back(),
            Results => self.state = State::Viewing,
            Folder => self.run_dial(Action::Pick)?,
            Refresh => self.run_dial(Action::Refresh(ctx.input(|i| i.modifiers.shift)))?,
            Search => self.toggle_search(),
            Assistant => self.assistant.settings(),
            Analyze => self.open_review(),
            Stop => self.cancel_scan(),
            Language => i18n::set_lang(match i18n::current() {
                Lang::Ru => Lang::En,
                Lang::En => Lang::Ru,
            }),
            Theme => {
                self.theme_mode = match self.theme_mode {
                    ThemeMode::System => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::System,
                }
            }
        }
        ctx.request_repaint();
        Ok(())
    }

    fn tool_button(&mut self, ui: &mut Ui, pal: &Palette, tool: Tool, side: f32) {
        use Tool::*;
        let enabled = match tool {
            Back => !self.history.is_empty() || !self.current.steps.is_empty(),
            Results => self.tree.is_some(),
            Analyze => {
                self.assistant.connected()
                    && self.sunburst_cache.as_ref().is_some_and(|s| {
                        s.segments
                            .iter()
                            .any(|part| matches!(part.kind, super::SegmentKind::Regular))
                    })
            }
            _ => true,
        };
        let active = match tool {
            Home => matches!(self.state, State::Idle),
            Search => self.search_open,
            Assistant => self.assistant.connected(),
            Analyze => self.assistant.has_report(),
            _ => false,
        };
        let (glyph, hint) = tool.appearance(self.theme_mode);
        let rect = ui.allocate_space(Vec2::splat(side)).1;
        let response = ui.interact(
            rect,
            ui.id().with(tool),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, hint));
        let hover = response.hovered() || response.has_focus();
        if enabled && hover {
            let inset = if response.is_pointer_button_down_on() {
                1.5
            } else {
                0.
            };
            dial::button_hover(ui, rect.shrink(inset));
        }
        let fg = if tool == Analyze && active {
            super::assistant::green(ui.visuals().dark_mode)
        } else if active {
            pal.accent
        } else {
            pal.text
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(side - 10.),
            if enabled { fg } else { fg.gamma_multiply(0.38) },
        );
        if hover && !ui.input(|i| i.pointer.any_down()) {
            hint_for(ui, &response, hint);
        }
        if enabled
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            if let Err(err) = self.activate_tool(tool, ui.ctx()) {
                self.scan_error = Some(err);
            }
        }
    }

    pub(super) fn navigation_bar(&mut self, ctx: &Context, pal: &Palette) {
        use Tool::*;
        if self.dial.visible() || matches!(self.state, State::Scanning) {
            // The full-screen views have no navigation bar.
            let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, "logo".into()));
            self.paint_logo(&painter, ctx.screen_rect().min + vec2(21., 18.), 22.);
            return;
        }
        egui::TopBottomPanel::top("navigation")
            .frame(
                Frame::NONE
                    .fill(pal.bg)
                    .inner_margin(Margin::symmetric(10, 5)),
            )
            .show(ctx, |ui| {
                let side = ui.text_style_height(&egui::TextStyle::Body) + 10.;
                let viewing = matches!(self.state, State::Viewing);
                let right: &[Tool] = if viewing && self.assistant.connected() {
                    &[Assistant, Analyze, Refresh, Folder, Search]
                } else if viewing {
                    &[Assistant, Refresh, Folder, Search]
                } else {
                    &[Assistant, Reload, Folder]
                };
                ui.spacing_mut().item_spacing.x = GAP;
                ui.horizontal(|ui| {
                    self.toolbar_logo(ui, pal, side);
                    self.tool_button(ui, pal, Home, side);
                    self.tool_button(ui, pal, if viewing { Back } else { Results }, side);
                    let width = ui.available_width() - right.len() as f32 * (side + GAP);
                    ui.allocate_ui_with_layout(
                        vec2(width.max(1.), side),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(width.max(1.));
                            ui.shrink_clip_rect(ui.max_rect());
                            if matches!(self.state, State::Viewing) {
                                self.breadcrumbs(ui, pal);
                            } else {
                                ui.label(RichText::new(t("label.disks")).color(pal.text));
                            }
                        },
                    );
                    for &tool in right {
                        self.tool_button(ui, pal, tool, side);
                    }
                });
            });
    }

    fn breadcrumbs(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        let mut target = None;
        egui::ScrollArea::horizontal()
            .id_salt("path")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .stick_to_right(true)
            .show(ui, |ui| {
                let mut crumb = |name: &str, depth: usize| {
                    if depth > 0 {
                        ui.label(RichText::new("›").color(pal.text_muted));
                    }
                    let current = depth == self.current.steps.len();
                    let label =
                        RichText::new(name).color(if current { pal.text } else { pal.text_muted });
                    let response = ui.add(egui::Label::new(label).extend().sense(if current {
                        Sense::hover()
                    } else {
                        Sense::click()
                    }));
                    if !current
                        && response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        target = Some(depth);
                    }
                };
                crumb(&self.scan_root_prefix, 0);
                let mut dir = tree.root();
                for (depth, &step) in self.current.steps.iter().enumerate() {
                    let Some(&ChildRef::Subdir(id)) = tree.children_of(dir).get(step as usize)
                    else {
                        break;
                    };
                    dir = &tree.dirs[id as usize];
                    crumb(tree.name(dir.name), depth + 1);
                }
            });
        if let Some(depth) = target {
            self.dive(NodePath {
                steps: self.current.steps[..depth].to_vec(),
            });
        }
    }

    pub(super) fn lower_tools(&mut self, ctx: &Context, pal: &Palette) -> Rect {
        if self.dial.visible() {
            return Rect::NOTHING;
        }
        let canvas = ctx.available_rect();
        let scanning = matches!(self.state, State::Scanning);
        let (pivot, pos) = if scanning {
            (Align2::RIGHT_TOP, canvas.right_top() + vec2(-18., 16.))
        } else {
            (Align2::RIGHT_BOTTOM, canvas.right_bottom() - vec2(18., 16.))
        };
        let area = Area::new(egui::Id::new(("preferences", scanning)))
            .movable(false)
            .order(Order::Foreground)
            .pivot(pivot)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.horizontal(|ui| {
                    self.tool_button(ui, pal, Tool::Theme, FOOTER_SIDE);
                    self.tool_button(ui, pal, Tool::Language, FOOTER_SIDE);
                    if scanning {
                        self.tool_button(ui, pal, Tool::Stop, FOOTER_SIDE);
                    } else {
                        self.elevation_button(ui, pal);
                    }
                });
            });
        area.response.rect.expand(7.)
    }

    fn elevation_button(&mut self, ui: &mut Ui, pal: &Palette) {
        if self.elevated {
            let check = Frame::NONE
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.checkbox(&mut self.verify_mft, t("btn.verify"))
                        .on_hover_text(t("label.verify"))
                });
            if check.inner.hovered() || check.inner.has_focus() {
                dial::button_hover(ui, check.response.rect);
            }
        } else {
            #[cfg(windows)]
            {
                ui.spacing_mut().button_padding.x = 14.;
                let label = format!("{}   {}", icon::SHIELD_CHECK, t("btn.mft"));
                let button = egui::Button::new(RichText::new(label).size(13.).color(pal.text))
                    .min_size(vec2(0., FOOTER_SIDE))
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE);
                let response = ui
                    .add(button)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(t("btn.restart_admin"));
                if response.hovered() || response.has_focus() {
                    dial::button_hover(ui, response.rect);
                }
                if response.clicked() {
                    match file_ops::restart_admin() {
                        Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(e) => self.scan_error = Some(e),
                    }
                }
            }
        }
    }
}

fn hint_for(ui: &Ui, response: &egui::Response, text: &str) {
    let (pivot, pos) = if response.rect.center().y < ui.ctx().screen_rect().center().y {
        (
            Align2::CENTER_TOP,
            response.rect.center_bottom() + vec2(0., 10.),
        )
    } else {
        (
            Align2::CENTER_BOTTOM,
            response.rect.center_top() - vec2(0., 10.),
        )
    };
    Area::new(response.id.with("hint"))
        .order(Order::Tooltip)
        .interactable(false)
        .pivot(pivot)
        .fixed_pos(pos)
        .constrain_to(ui.ctx().screen_rect().shrink(6.))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style())
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_max_width(245.);
                    ui.label(RichText::new(text).size(14.));
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumbs_and_navigation_stay_clickable_in_a_narrow_window() {
        use crate::scan::{self, Mode};
        use egui::{pos2, Event, RawInput};
        use std::sync::{atomic::AtomicBool, Arc};
        let ctx = Context::default();
        let mut app = SpicyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let root = std::env::current_dir().unwrap().join("src");
        let cancel = AtomicBool::new(false);
        let tree = scan::run(&root, Mode::Walk, &cancel, None, |_, _, _| {})
            .unwrap()
            .tree;
        let subdir = search::find(&tree, "walker.rs", &cancel)[0]
            .path
            .pop()
            .unwrap();
        app.tree = Some(Arc::new(tree));
        app.state = State::Viewing;
        app.scan_root_prefix = "Source".into();
        app.dive(subdir.clone());
        let click = |app: &mut SpicyApp, x| {
            let pos = pos2(x, 17.);
            let mut events = vec![Event::PointerMoved(pos)];
            for pressed in [true, false] {
                events.push(Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            for events in [vec![], vec![], events] {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_max(pos2(0., 0.), pos2(760., 520.))),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| app.navigation_bar(ctx, &Palette::dark()));
            }
        };
        click(&mut app, 83. + LOGO_SPACE);
        assert!(app.current.steps.is_empty());
        click(&mut app, 53. + LOGO_SPACE);
        assert_eq!(app.current.steps, subdir.steps);
        app.scan_root_prefix = "very long path ".repeat(30);
        click(&mut app, 737.);
        assert!(app.search_open);
        click(&mut app, 53. + LOGO_SPACE);
        assert!(app.current.steps.is_empty());
    }

    #[test]
    fn all_tools_have_an_icon_and_a_hint_in_every_theme() {
        use Tool::*;
        for tool in [
            Home, Back, Results, Folder, Refresh, Reload, Search, Stop, Language, Theme, Assistant,
            Analyze,
        ] {
            for theme in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                let (glyph, hint) = tool.appearance(theme);
                assert_eq!(glyph.chars().count(), 1);
                assert!(!hint.is_empty());
            }
        }
    }
}
