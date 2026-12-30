use once_cell::sync::Lazy;
use std::sync::RwLock;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn auto_detect() -> Self {
        if let Some(tag) = sys_locale::get_locale() {
            if tag.to_lowercase().starts_with("ru") {
                return Lang::Ru;
            }
        }
        Lang::En
    }
}

static CURRENT: Lazy<RwLock<Lang>> = Lazy::new(|| RwLock::new(Lang::auto_detect()));

pub fn set_lang(l: Lang) {
    if let Ok(mut g) = CURRENT.write() {
        *g = l;
    }
}

pub fn current() -> Lang {
    *CURRENT.read().unwrap()
}

pub fn t(key: &str) -> &'static str {
    match current() {
        Lang::Ru => ru(key),
        Lang::En => en(key),
    }
}

fn ru(key: &str) -> &'static str {
    match key {
        "btn.home" => "На главную · Выбор диска",
        "btn.results" => "Вернуться к результатам (Esc)",
        "btn.language" => "Переключить на английский",
        "btn.light" => "Включить светлую тему",
        "btn.dark" => "Включить тёмную тему",
        "btn.system" => "Использовать тему Windows",
        "btn.refresh" => "Обновить\nУдерживайте Shift для полного сканирования.",
        "btn.back" => "Назад",
        "btn.close" => "Закрыть",
        "btn.search" => "Поиск (Ctrl+F)",
        "search.hint" => "Поиск по имени…",
        "scope.files" => "Файлы",
        "scope.folders" => "Папки",
        "search.results" => "Найдено",
        "btn.pick_folder" => "Выбрать папку для сканирования",
        "btn.cancel" => "Отменить сканирование (Esc)",
        "btn.restart_admin" => "Перезапустить от имени администратора",
        "btn.mft" => "Запуск от администратора",
        "btn.reload_drives" => "Обновить список дисков",
        "label.walk" => "Обход папок",
        "label.unchanged" => "Без изменений",
        "btn.verify" => "Проверять MFT",
        "label.verify" => "Повторно обойти папки. При расхождении размеров больше 1% использовать результат обхода.",
        "label.disks" => "Диски",
        "label.total" => "Всего",
        "label.files" => "Файлов",
        "label.dirs" => "Папок",
        "label.size" => "Размер",
        "label.path" => "Путь",
        "label.scanning" => "Сканирую",
        "label.no_scan" => "Выберите диск или папку для сканирования.",
        "label.other" => "Прочее",
        "label.inaccessible" => "Недоступно",
        "label.free_space" => "Свободное место",
        "label.context_menu" => "Контекстное меню",
        "ai.settings" => "Настройки ИИ-агента",
        "ai.explain" => "Что это",
        "ai.analyze" => "Анализ сегментов для очистки",
        "menu.open_explorer" => "Открыть в Проводнике",
        "menu.copy_path" => "Копировать путь",
        "menu.delete_recycle" => "Удалить в корзину",
        "theme.light" => "Светлая",
        "theme.dark" => "Тёмная",
        "theme.system" => "Системная",
        "lang.ru" => "Русский",
        "lang.en" => "English",
        _ => "",
    }
}

fn en(key: &str) -> &'static str {
    match key {
        "btn.home" => "Home · Choose a drive",
        "btn.results" => "Return to results (Esc)",
        "btn.language" => "Switch to Russian",
        "btn.light" => "Use light theme",
        "btn.dark" => "Use dark theme",
        "btn.system" => "Use Windows theme",
        "btn.refresh" => "Refresh\nHold Shift for a full scan.",
        "btn.back" => "Back",
        "btn.close" => "Close",
        "btn.search" => "Search (Ctrl+F)",
        "search.hint" => "Search by name…",
        "scope.files" => "Files",
        "scope.folders" => "Folders",
        "search.results" => "Results",
        "btn.pick_folder" => "Choose a folder to scan",
        "btn.cancel" => "Cancel scan (Esc)",
        "btn.restart_admin" => "Restart as administrator",
        "btn.mft" => "Run as administrator",
        "btn.reload_drives" => "Refresh drives",
        "label.walk" => "Folder scan",
        "label.unchanged" => "No changes detected",
        "btn.verify" => "Verify MFT",
        "label.verify" => {
            "Also scan folders. Use the folder scan if total sizes differ by more than 1%."
        }
        "label.disks" => "Disks",
        "label.total" => "Total",
        "label.files" => "Files",
        "label.dirs" => "Folders",
        "label.size" => "Size",
        "label.path" => "Path",
        "label.scanning" => "Scanning",
        "label.no_scan" => "Pick a drive or folder to start scanning.",
        "label.other" => "Other",
        "label.inaccessible" => "Inaccessible",
        "label.free_space" => "Free space",
        "label.context_menu" => "Context menu",
        "ai.settings" => "AI agent settings",
        "ai.explain" => "What is this?",
        "ai.analyze" => "Analyze segments for cleanup",
        "menu.open_explorer" => "Open in Explorer",
        "menu.copy_path" => "Copy path",
        "menu.delete_recycle" => "Move to Recycle Bin",
        "theme.light" => "Light",
        "theme.dark" => "Dark",
        "theme.system" => "System",
        "lang.ru" => "Русский",
        "lang.en" => "English",
        _ => "",
    }
}

pub fn format_size(bytes: u64) -> String {
    const UNITS_RU: &[&str] = &["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];
    const UNITS_EN: &[&str] = &["B", "KB", "MB", "GB", "TB", "PB"];
    let units = match current() {
        Lang::Ru => UNITS_RU,
        Lang::En => UNITS_EN,
    };
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", bytes, units[i])
    } else if v >= 100.0 {
        format!("{:.0} {}", v, units[i])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, units[i])
    } else {
        format!("{:.2} {}", v, units[i])
    }
}

/// Format a used/total pair sharing the same unit (chosen by `total`).
/// Returns `(used_number_only, total_with_unit)` — e.g. `("372", "464 ГБ")`.
pub fn format_size_pair(used: u64, total: u64) -> (String, String) {
    const UNITS_RU: &[&str] = &["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];
    const UNITS_EN: &[&str] = &["B", "KB", "MB", "GB", "TB", "PB"];
    let units = match current() {
        Lang::Ru => UNITS_RU,
        Lang::En => UNITS_EN,
    };
    let mut total_v = total as f64;
    let mut i = 0;
    while total_v >= 1024.0 && i < units.len() - 1 {
        total_v /= 1024.0;
        i += 1;
    }
    let divisor = 1024f64.powi(i as i32);
    let used_v = used as f64 / divisor;
    let unit = units[i];

    let fmt = |v: f64| -> String {
        if v >= 100.0 {
            format!("{:.0}", v)
        } else if v >= 10.0 {
            format!("{:.1}", v)
        } else {
            format!("{:.2}", v)
        }
    };

    (fmt(used_v), format!("{} {}", fmt(total_v), unit))
}

pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, b) in bytes.iter().enumerate() {
        let rem = bytes.len() - i;
        if i > 0 && rem.is_multiple_of(3) {
            out.push(' ');
        }
        out.push(*b as char);
    }
    out
}
