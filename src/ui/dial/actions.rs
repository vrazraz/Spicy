use crate::{i18n::Lang, ops::folders::Place, scan::search::Scope, theme::ThemeMode};
use egui_phosphor::regular as icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Drives,
    Pick,
    Place(Place),
    Temp,
    Theme(ThemeMode),
    Language(Option<Lang>),
    Search(Scope),
    Refresh(bool),
    Root,
    Back,
}

pub(crate) struct Menu {
    pub viewing: bool,
    pub lang: Lang,
}

pub(super) struct Item {
    pub label: &'static str,
    pub icon: &'static str,
    pub main: Action,
    pub options: [Action; 3],
}

pub(super) struct Caption {
    pub name: String,
    pub detail: &'static str,
}

impl Menu {
    pub fn tr(&self, ru: &'static str, en: &'static str) -> &'static str {
        if self.lang == Lang::Ru {
            ru
        } else {
            en
        }
    }

    pub(super) fn items(&self) -> [Item; 8] {
        use crate::ops::folders::Place as P;
        use Action::*;
        use ThemeMode as T;
        let tr = |ru, en| self.tr(ru, en);
        let item = |label, icon, main, options| Item {
            label,
            icon,
            main,
            options,
        };
        [
            item(
                tr("Диски", "Drives"),
                icon::HARD_DRIVES,
                Drives,
                [Place(P::Home), Drives, Pick],
            ),
            item(
                tr("Тема", "Theme"),
                icon::CIRCLE_HALF,
                Theme(T::System),
                [Theme(T::Light), Theme(T::System), Theme(T::Dark)],
            ),
            item(
                tr("Язык", "Language"),
                icon::TRANSLATE,
                Language(None),
                [
                    Language(Some(Lang::Ru)),
                    Language(None),
                    Language(Some(Lang::En)),
                ],
            ),
            item(
                tr("Места", "Places"),
                icon::FILES,
                Place(P::Documents),
                [Place(P::Desktop), Place(P::Documents), Place(P::Downloads)],
            ),
            item(
                tr("Папка", "Folder"),
                icon::FOLDER_OPEN,
                Pick,
                if self.viewing {
                    [Back, Pick, Root]
                } else {
                    [Place(P::Home), Pick, Temp]
                },
            ),
            item(
                tr("Медиа", "Media"),
                icon::IMAGE,
                Place(P::Pictures),
                [Place(P::Music), Place(P::Pictures), Place(P::Videos)],
            ),
            if self.viewing {
                item(
                    tr("Обновить", "Refresh"),
                    icon::ARROWS_CLOCKWISE,
                    Refresh(false),
                    [Refresh(false), Refresh(true), Root],
                )
            } else {
                item(
                    tr("Профиль", "Profile"),
                    icon::USER,
                    Place(P::Home),
                    [Place(P::Desktop), Place(P::Home), Temp],
                )
            },
            item(
                tr("Поиск", "Search"),
                icon::MAGNIFYING_GLASS,
                Search(Scope::All),
                [
                    Search(Scope::Files),
                    Search(Scope::All),
                    Search(Scope::Folders),
                ],
            ),
        ]
    }

    pub(super) fn caption(&self, a: Action) -> Caption {
        use crate::ops::folders::Place as P;
        use Action::*;
        use ThemeMode as T;
        let tr = |ru, en| self.tr(ru, en);
        let folder = tr("Сканировать папку", "Scan folder");
        let (name, detail) = match a {
            Drives => (tr("Диски", "Drives"), tr("Выбрать диск", "Choose a drive")),
            Theme(t) => (
                match t {
                    T::System => tr("Авто", "Auto"),
                    T::Dark => tr("Тёмная", "Dark"),
                    T::Light => tr("Светлая", "Light"),
                },
                tr("Тема окна", "Window theme"),
            ),
            Language(l) => (
                match l {
                    Some(Lang::En) => "EN",
                    Some(Lang::Ru) => "RU",
                    None => tr("Авто", "Auto"),
                },
                tr("Язык меню", "Menu language"),
            ),
            Pick => (
                tr("Обзор", "Browse"),
                tr("Выбрать папку", "Choose a folder"),
            ),
            Place(place) => (
                match place {
                    P::Home => tr("Профиль", "Home"),
                    P::Downloads => tr("Загрузки", "Downloads"),
                    P::Desktop => tr("Стол", "Desktop"),
                    P::Documents => tr("Док-ты", "Docs"),
                    P::Pictures => tr("Фото", "Pictures"),
                    P::Videos => tr("Видео", "Videos"),
                    P::Music => tr("Музыка", "Music"),
                },
                folder,
            ),
            Temp => ("Temp", tr("Временные файлы", "Temporary files")),
            Search(scope) => (
                match scope {
                    Scope::Files => tr("Файлы", "Files"),
                    Scope::Folders => tr("Папки", "Folders"),
                    Scope::All => tr("Всё", "All"),
                },
                if self.viewing {
                    tr("Поиск по имени", "Search by name")
                } else {
                    tr("Выбрать где искать", "Pick a search folder")
                },
            ),
            Refresh(full) => (
                if full {
                    tr("Полное", "Full")
                } else {
                    tr("Быстро", "Quick")
                },
                tr("Сканировать ещё раз", "Scan again"),
            ),
            Root => (tr("Корень", "Root"), tr("К началу", "Show scan root")),
            Back => (
                tr("Назад", "Back"),
                tr("К прошлой папке", "Previous folder"),
            ),
        };
        Caption {
            name: name.into(),
            detail,
        }
    }
}
