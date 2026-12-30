use super::*;

fn note(ui: &mut Ui, pal: &Palette, value: impl Into<String>) {
    ui.label(RichText::new(value.into()).color(pal.text_muted).size(13.));
}
fn primary(ui: &mut Ui, pal: &Palette, text: &str) -> bool {
    let bg = if ui.visuals().dark_mode {
        Color32::from_rgb(54, 107, 224)
    } else {
        pal.accent
    };
    ui.add_sized(
        [ui.available_width(), 36.],
        egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(bg)
            .corner_radius(9),
    )
    .clicked()
}
fn input(ui: &mut Ui, title: &str, text: &mut String, hint: &str, password: bool) {
    ui.label(title);
    let bg = if ui.visuals().dark_mode {
        Color32::from_gray(43)
    } else {
        Color32::from_gray(243)
    };
    Frame::new()
        .fill(bg)
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .id_salt(("ai-input", title))
                    .hint_text(hint)
                    .desired_width(f32::INFINITY)
                    .frame(false)
                    .password(password),
            );
        });
}
fn source_name(agent: Agent) -> &'static str {
    if agent == Agent::Api {
        tr("Свой API", "Custom API")
    } else {
        agent.name()
    }
}
fn warning(ui: &mut Ui, pal: &Palette) {
    note(ui,pal,tr("ИИ может ошибаться. Проверьте назначение и копии файлов перед удалением. Spicy ничего не удаляет автоматически.",
        "AI can make mistakes. Check the files and backups first. Spicy never deletes anything automatically."));
}
fn connection_label(ui: &mut Ui, c: &Connection) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(icon::CHECK_CIRCLE)
                .size(18.)
                .color(green(ui.visuals().dark_mode)),
        );
        ui.strong(source_name(c.agent));
        if !c.model.is_empty() {
            ui.label(&c.model);
        }
    });
}
impl Assistant {
    pub(super) fn settings_content(&mut self, ui: &mut Ui, pal: &Palette) -> Action {
        if let Some(c) = &self.active {
            connection_label(ui, c);
            if c.agent.http() {
                note(ui, pal, &c.base);
            }
            ui.separator();
            ui.label(tr("Нажмите правой кнопкой на файл или папку и выберите «Что это». Кнопка с метёлкой проверит все сегменты текущей диаграммы.",
                "Right-click a file or folder and select “What is this?”. Use the broom button to check the current chart."));
            note(
                ui,
                pal,
                tr(
                    "Подключение действует до закрытия Spicy.",
                    "This connection lasts until you close Spicy.",
                ),
            );
            ui.add_space(3.);
            if primary(ui, pal, tr("Готово", "Done")) {
                return Action::Close;
            }
            if ui
                .button(tr("Отключить агента", "Disconnect agent"))
                .clicked()
            {
                return Action::Disconnect;
            }
            return Action::Idle;
        }
        let Some(draft) = &mut self.draft else {
            return Action::Close;
        };
        let mut selection = None;
        for local in [true, false] {
            if local && !self.sources.iter().any(|s| !s.agent.http()) {
                continue;
            }
            note(
                ui,
                pal,
                if local {
                    tr("На этом компьютере", "On this computer")
                } else {
                    tr("Серверы моделей", "Model servers")
                },
            );
            ui.horizontal_wrapped(|ui| {
                for choice in self.sources.iter().filter(|c| c.agent.http() != local) {
                    let active = draft.agent == choice.agent;
                    let mut chip = egui::Button::new(source_name(choice.agent)).corner_radius(8);
                    if active {
                        chip = chip
                            .fill(crate::theme::blend(pal.surface, pal.accent, 0.22))
                            .stroke(Stroke::new(1., pal.accent));
                    }
                    let mut btn = ui.add(chip);
                    if let Some(exe) = &choice.executable {
                        btn = btn.on_hover_text(exe.display().to_string());
                    }
                    if btn.clicked() && !active {
                        selection = Some(choice.clone())
                    }
                }
            });
        }
        if let Some(next) = selection {
            *draft = next;
            self.error = None
        }
        ui.separator();
        if draft.agent.http() {
            input(
                ui,
                tr("Адрес API", "API base URL"),
                &mut draft.base,
                "https://…/v1",
                false,
            );
            if draft.agent == Agent::Api {
                input(
                    ui,
                    tr("Ключ API", "API key"),
                    &mut draft.key,
                    tr("Только на время сеанса", "Session only"),
                    true,
                );
            }
        } else {
            note(
                ui,
                pal,
                tr(
                    "Если вы уже вошли в агент, оставьте модель по умолчанию.",
                    "Uses your existing sign-in. No extra settings are needed if you’re signed in.",
                ),
            );
        }
        let required = draft.agent == Agent::Api;
        input(
            ui,
            tr("Модель", "Model"),
            &mut draft.model,
            if required {
                tr("Идентификатор модели", "Model ID")
            } else if draft.agent.http() {
                tr("Первая доступная модель", "First available model")
            } else {
                tr("По умолчанию", "Agent default")
            },
            false,
        );
        note(ui,pal,tr("При подключении уйдёт тестовый запрос. Для анализа агент получит имена, часть пути и размеры без содержимого файлов. Облачные запросы могут тарифицироваться.",
            "Connecting sends a test request. Analysis shares names, partial paths, sizes and counts, never file contents. Your agent may use a cloud service and bill your account."));
        ui.add_space(2.);
        if primary(ui, pal, tr("Подключить", "Connect")) {
            return Action::Connect;
        }
        Action::Idle
    }

    pub(super) fn working(&self, ui: &mut Ui, panel: Panel, pal: &Palette) -> Action {
        let (i, total) = self.progress;
        let text = match panel {
            Panel::Settings => tr("Проверяю подключение…", "Checking connection…"),
            Panel::Explain => tr("Изучаю назначение объекта…", "Identifying the item…"),
            Panel::Review => tr(
                "Ищу кандидатов на очистку…",
                "Looking for cleanup candidates…",
            ),
        };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text);
        });
        if panel == Panel::Review && total > 0 {
            ui.add(egui::ProgressBar::new(i as f32 / total as f32).text(format!("{i} / {total}")));
        } else if let Some((path, _)) = &self.target {
            note(ui, pal, path.display().to_string());
        }
        if ui.button(tr("Отмена", "Cancel")).clicked() {
            return Action::Cancel;
        }
        Action::Idle
    }

    pub(super) fn explain_content(&self, ui: &mut Ui, pal: &Palette) -> Action {
        if let Some((path, bytes)) = &self.target {
            ui.label(RichText::new(path.display().to_string()).strong());
            note(ui, pal, format_size(*bytes));
        }
        if let Some(answer) = &self.explanation {
            for (heading, text) in [
                (tr("Что внутри", "Contents"), &answer.contents),
                (tr("Для чего нужно", "Purpose"), &answer.purpose),
                (tr("Можно ли удалить", "Can I delete it?"), &answer.advice),
            ] {
                ui.separator();
                ui.strong(heading);
                ui.label(text);
            }
            let badge = if answer.candidate {
                tr(
                    "Кандидат на очистку после проверки",
                    "Cleanup candidate after verification",
                )
            } else {
                tr("Рекомендуется сохранить", "Keep this item")
            };
            let color = if answer.candidate {
                green(ui.visuals().dark_mode)
            } else {
                pal.accent
            };
            ui.colored_label(color, format!("{}   {badge}", icon::SHIELD_CHECK));
            warning(ui, pal);
        }
        if ui.button(t("btn.close")).clicked() {
            return Action::Close;
        }
        Action::Idle
    }

    pub(super) fn review_content(&self, ui: &mut Ui, pal: &Palette) -> Action {
        if let Some(r) = &self.report {
            if r.entries.is_empty() {
                ui.strong(tr(
                    "Кандидатов на очистку не найдено",
                    "No cleanup candidates found",
                ));
            } else {
                ui.label(
                    RichText::new(format!(
                        "{}   {}   ·   {}",
                        icon::BROOM,
                        format_size(r.bytes),
                        tr("для проверки", "to review")
                    ))
                    .color(green(ui.visuals().dark_mode))
                    .size(19.)
                    .strong(),
                );
            }
            note(
                ui,
                pal,
                format!(
                    "{} {}   ·   {} {}",
                    tr("Проверено", "Reviewed"),
                    r.checked,
                    tr("Выделено", "Highlighted"),
                    r.entries.len()
                ),
            );
            if !r.entries.is_empty() {
                note(ui,pal,tr("Зелёным выделены кандидаты. Объём рассчитан без повторного учёта вложенных объектов. Фактический выигрыш может отличаться.",
                    "Green marks candidates. Nested items count once. Actual space recovered may differ."));
                warning(ui, pal);
            }
            let action = ui
                .horizontal(|ui| {
                    if ui.button(tr("К диаграмме", "View chart")).clicked() {
                        return Action::Close;
                    }
                    if ui
                        .button(tr("Сбросить результат", "Clear results"))
                        .clicked()
                    {
                        return Action::Clear;
                    }
                    Action::Idle
                })
                .inner;
            for item in &r.entries {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(green(ui.visuals().dark_mode), format_size(item.bytes));
                    ui.strong(item.path.display().to_string());
                });
                ui.label(&item.reason);
            }
            return action;
        }
        if let Some(c) = &self.active {
            connection_label(ui, c)
        }
        let total = self.progress.1;
        ui.strong(format!(
            "{} {}    ·    {} {}",
            tr("Сегментов", "Segments"),
            total,
            tr("Запросов", "Requests"),
            total.div_ceil(ai::BATCH)
        ));
        ui.label(tr("Агент проверит все видимые файлы и папки на каждом кольце. В запрос войдут имена, часть пути, размеры и количество вложений. «Прочее» и свободное место пропускаются.",
            "The agent checks visible files and folders on every ring. It receives names, partial paths, sizes and counts. Other and free space are excluded."));
        note(ui,pal,tr("Spicy подсветит зелёным только возможные временные файлы и кэши. Запросы могут тарифицироваться.",
            "Spicy highlights only potential temporary files and caches in green. Requests may incur charges."));
        warning(ui, pal);
        if primary(
            ui,
            pal,
            tr("Проанализировать все сегменты", "Analyze all segments"),
        ) {
            return Action::Review;
        }
        Action::Idle
    }
}

pub(super) fn message(error: Error) -> &'static str {
    match error {
        Error::InvalidAddress=>tr("Укажите HTTPS-адрес API без ключа в URL. HTTP разрешён только на этом ПК.","Use an HTTPS API URL without credentials. HTTP is limited to this PC."),
        Error::InvalidModel=>tr("Проверьте название модели и адрес API.","Check the model ID and API address."),
        Error::NoModel=>tr("Укажите модель или загрузите её на сервер.","Enter a model ID or load a model on your server."),
        Error::NoLogin=>tr("Войдите в выбранный агент или проверьте ключ API.","Sign in to the selected agent or check your API key."),
        Error::Start=>tr("Не удалось запустить агент. Проверьте установку и версию CLI.","Could not start the agent. Check the CLI installation and version."),
        Error::Elevation=>tr("Не удалось запустить агент с обычными правами. Откройте Spicy без повышения прав или выберите API.","Cannot launch the agent with standard permissions. Start Spicy without elevation or use an API."),
        Error::Limit=>tr("Исчерпан лимит запросов агента.","Agent request limit reached."),
        Error::Timeout=>tr("Время ожидания ответа истекло.","Timed out waiting for a reply."),
        Error::InvalidAnswer|Error::TooLarge=>tr("Не удалось проверить ответ агента. Попробуйте другую модель.","Could not validate the agent response. Try another model."),
        Error::Unavailable=>tr("Агент недоступен. Проверьте подключение, вход и выбранную модель.","Agent unavailable. Check your connection, sign-in and model."),
        Error::Cancelled=>tr("Запрос отменён.","Request canceled."),
    }
}
