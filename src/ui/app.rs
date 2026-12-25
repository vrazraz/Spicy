use crate::disks::{list_fixed_disks, Disk};
use crate::i18n::{self, format_count, format_size, t, Lang};
use crate::ops::file_ops;
#[cfg(test)]
use crate::scan::search::name_matches;
use crate::scan::{
    search::{self, Hit as SearchHit, LIMIT as SEARCH_MAX_RESULTS},
    spawn_scan, Backend, ChildRef, DirId, FsTree, NodePath, ResolvedNode, ScanEvent, Session,
    ROOT_DIR,
};
use crate::theme::{self, blend, Palette, ThemeMode};
use crate::ui::sunburst::{
    self, BakedSunburst, FilterCategory, FilterState, HoverInfo, SegmentKind, SunburstData,
};
use crossbeam_channel::Receiver;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TOOLTIP_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone)]
struct ContextTarget {
    absolute_path: NodePath,
    display_path: PathBuf,
    is_dir: bool,
}

struct SearchTask {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Vec<SearchHit>>,
}

impl Drop for SearchTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, PartialEq, Eq)]
enum HoverKind {
    Regular,
    Aggregate,
    FreeSpace,
}

#[derive(Clone, PartialEq, Eq)]
struct HoverKey {
    path: Vec<u32>,
    kind: HoverKind,
}

fn hover_key(h: &HoverInfo) -> HoverKey {
    HoverKey {
        path: h.path.steps.clone(),
        kind: match &h.kind {
            SegmentKind::Regular => HoverKind::Regular,
            SegmentKind::Aggregate { .. } => HoverKind::Aggregate,
            SegmentKind::FreeSpace { .. } => HoverKind::FreeSpace,
        },
    }
}

pub struct SpaciApp {
    disks: Vec<Disk>,
    state: State,
    theme_mode: ThemeMode,

    // Active scan plumbing
    rx: Option<Receiver<ScanEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    session: Session,
    scan_info: Option<(Backend, Duration, Option<String>)>,
    scan_error: Option<String>,
    ctx: egui::Context,
    elevated: bool,
    verify_mft: bool,
    search_task: Option<SearchTask>,

    // Scan results
    scan_root_prefix: String,      // e.g. "C:\"
    scan_total_bytes: Option<u64>, // disk total when scanning a disk root
    tree: Option<Arc<FsTree>>,
    current: NodePath, // navigation within the tree
    history: Vec<NodePath>,

    // Sunburst cache — rebuilt only when current view or filter changes
    sunburst_cache: Option<SunburstData>,
    sunburst_key: Option<(Vec<u32>, u64, FilterState)>,
    sunburst_baked: Option<BakedSunburst>,

    // Tooltip delay tracking
    hover_target_id: Option<HoverKey>,
    hover_since: Option<Instant>,

    // Context menu
    context_target: Option<ContextTarget>,

    // Search
    search_open: bool,
    search_query: String,
    search_results: Vec<SearchHit>,
    search_dirty: bool,

    // Filters
    filters_open: bool,
    filter: FilterState,

    // Level-change animation
    nav_anim_start: Option<Instant>,

    // Progress UI
    progress_files: u64,
    progress_bytes: u64,
    progress_current: String,
}

enum State {
    Idle,
    Scanning,
    Viewing,
}

impl SpaciApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Install Phosphor icon font (thin, linear, minimalist) alongside default fonts.
        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        cc.egui_ctx.set_fonts(fonts);

        // Slightly larger default text for readability; disable egui tween animations
        // (tooltip fade-in, button state transitions, etc.) for a snappier feel.
        let mut style = (*cc.egui_ctx.style()).clone();
        for (_, font) in style.text_styles.iter_mut() {
            font.size *= 1.05;
        }
        style.animation_time = 0.0;
        cc.egui_ctx.set_style(style);

        Self {
            disks: list_fixed_disks(),
            state: State::Idle,
            theme_mode: ThemeMode::System,
            rx: None,
            cancel: None,
            session: Session::default(),
            scan_info: None,
            scan_error: None,
            ctx: cc.egui_ctx.clone(),
            elevated: file_ops::elevated(),
            verify_mft: false,
            search_task: None,
            scan_root_prefix: String::new(),
            scan_total_bytes: None,
            tree: None,
            current: NodePath::root(),
            history: Vec::new(),
            sunburst_cache: None,
            sunburst_key: None,
            sunburst_baked: None,
            hover_target_id: None,
            hover_since: None,
            context_target: None,
            search_open: false,
            search_query: String::new(),
            search_results: Vec::new(),
            search_dirty: false,
            filters_open: false,
            filter: FilterState::default(),
            nav_anim_start: None,
            progress_files: 0,
            progress_bytes: 0,
            progress_current: String::new(),
        }
    }

    fn invalidate_sunburst(&mut self) {
        self.sunburst_cache = None;
        self.sunburst_key = None;
        self.sunburst_baked = None;
        self.hover_target_id = None;
        self.hover_since = None;
    }

    fn ensure_sunburst_cache(&mut self) {
        let Some(tree) = self.tree.clone() else {
            self.invalidate_sunburst();
            return;
        };
        let total_used = tree.total_size();
        let key = (self.current.steps.clone(), total_used, self.filter);
        if self.sunburst_key.as_ref() == Some(&key) {
            return;
        }
        let at_root = self.current.steps.is_empty();
        let free_bytes = if at_root {
            self.disks
                .iter()
                .find(|d| d.root.eq_ignore_ascii_case(&self.scan_root_prefix))
                .map(|d| d.free_bytes)
                .filter(|&v| v > 0)
        } else {
            None
        };
        let view_dir: Option<DirId> = match self.current.resolve(&tree) {
            Some(ResolvedNode::Dir(id, _)) => Some(id),
            _ => None,
        };
        if let Some(dir_id) = view_dir {
            self.sunburst_cache = Some(sunburst::build_sunburst(
                &tree,
                dir_id,
                free_bytes,
                &self.filter,
            ));
            self.sunburst_key = Some(key);
            // Segments changed (filter, dive, back, etc.) — the baked mesh holds
            // old vertex colors, so discard it so show() re-bakes on next frame.
            self.sunburst_baked = None;
            // Kick off a level-change crossfade whenever the cache is rebuilt.
            self.nav_anim_start = Some(Instant::now());
        }
    }

    fn start_scan(&mut self, path: PathBuf) {
        self.cancel_scan();
        self.search_task = None;
        self.search_open = false;
        self.search_dirty = false;
        self.search_query.clear();
        self.search_results.clear();
        self.scan_info = None;
        self.scan_error = None;
        self.context_target = None;
        let (tx, rx) = crossbeam_channel::unbounded::<ScanEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        if self.verify_mft || path.to_str() != Some(self.scan_root_prefix.as_str()) {
            self.session = Session::default();
        }
        self.scan_root_prefix = path.display().to_string();
        // If path is a disk root like "C:\", look up the disk's total size.
        self.scan_total_bytes = {
            let s = path.to_string_lossy();
            if s.len() == 3 && s.ends_with(":\\") {
                let letter = s.chars().next().unwrap().to_ascii_uppercase();
                self.disks
                    .iter()
                    .find(|d| d.letter.eq_ignore_ascii_case(&letter))
                    .map(|d| d.total_bytes)
            } else {
                None
            }
        };
        self.tree = None;
        self.current = NodePath::root();
        self.history.clear();
        self.invalidate_sunburst();
        self.progress_files = 0;
        self.progress_bytes = 0;
        self.progress_current.clear();
        let mode = if self.verify_mft {
            crate::scan::Mode::Verify
        } else {
            crate::scan::Mode::Auto
        };
        spawn_scan(
            path,
            tx,
            cancel.clone(),
            self.ctx.clone(),
            mode,
            std::mem::take(&mut self.session),
        );
        self.rx = Some(rx);
        self.cancel = Some(cancel);
        self.state = State::Scanning;
    }

    fn cancel_scan(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
        }
    }

    fn pump_scan_events(&mut self) {
        let Some(rx) = self.rx.clone() else { return };
        while let Ok(ev) = rx.try_recv() {
            match ev {
                ScanEvent::Progress {
                    files,
                    bytes,
                    current,
                } => {
                    self.progress_files = files;
                    self.progress_bytes = bytes;
                    self.progress_current = current;
                }
                ScanEvent::Done(node, backend, duration, reason, session) => {
                    self.session = session;
                    self.scan_info = Some((backend, duration, reason));
                    self.disks = list_fixed_disks();
                    self.tree = Some(node);
                    self.current = NodePath::root();
                    self.history.clear();
                    self.state = State::Viewing;
                    self.rx = None;
                    self.cancel = None;
                }
                ScanEvent::Cancelled => {
                    self.state = State::Idle;
                    self.rx = None;
                    self.cancel = None;
                }
                ScanEvent::Error(e) => {
                    self.scan_error = Some(e);
                    self.state = State::Idle;
                    self.rx = None;
                    self.cancel = None;
                }
            }
        }
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.history.pop() {
            self.current = prev;
            self.invalidate_sunburst();
        } else if let Some(parent) = self.current.pop() {
            self.current = parent;
            self.invalidate_sunburst();
        }
    }

    fn dive(&mut self, path: NodePath) {
        if let Some(tree) = &self.tree {
            if path.resolve(tree).is_some() {
                self.history.push(self.current.clone());
                self.current = path;
                self.invalidate_sunburst();
            }
        }
    }

    fn current_resolved(&self) -> Option<ResolvedNode<'_>> {
        let tree = self.tree.as_ref()?;
        self.current.resolve(tree)
    }

    fn update_window_title(&self, ctx: &egui::Context) {
        let title = match self.state {
            State::Idle => "Spaci".to_string(),
            State::Scanning => format!("Spaci — {} {}", t("label.scanning"), self.scan_root_prefix),
            State::Viewing => {
                if self.scan_root_prefix.is_empty() {
                    "Spaci".to_string()
                } else {
                    format!("Spaci — {}", self.scan_root_prefix)
                }
            }
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    fn update_search(&mut self) {
        if !self.search_open {
            self.search_task = None;
            self.search_results.clear();
            return;
        }
        if self.search_dirty {
            self.search_dirty = false;
            self.search_task = None;
            self.search_results.clear();
            if self.search_query.trim().is_empty() {
                return;
            }
            let Some(tree) = self.tree.clone() else {
                return;
            };
            let (tx, rx) = crossbeam_channel::bounded(1);
            let cancel = Arc::new(AtomicBool::new(false));
            self.search_task = Some(SearchTask {
                cancel: cancel.clone(),
                rx,
            });
            let query = self.search_query.clone();
            let ctx = self.ctx.clone();
            rayon::spawn(move || {
                let hits = search::find(&tree, &query, &cancel);
                drop(tree);
                if tx.send(hits).is_ok() {
                    ctx.request_repaint()
                }
            });
        }
        if let Some(task) = &self.search_task {
            if let Ok(hits) = task.rx.try_recv() {
                self.search_results = hits;
                self.search_task = None;
            }
        }
    }

    fn navigate_to_hit(&mut self, path: NodePath) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        // If the hit resolves to a dir, dive into it. If to a file, dive into its parent dir.
        let target_path = match path.resolve(&tree) {
            Some(ResolvedNode::Dir(_, _)) => path,
            Some(ResolvedNode::File(_)) => path.pop().unwrap_or_else(NodePath::root),
            None => return,
        };
        if target_path.steps == self.current.steps {
            return;
        }
        self.history.push(self.current.clone());
        self.current = target_path;
        self.invalidate_sunburst();
    }

    fn apply_incremental_delete(&mut self) {
        // Drop the previous snapshot before mutating the displayed tree.
        self.session = Session::default();
        let Some(target) = self.context_target.clone() else {
            return;
        };
        let Some(tree_arc) = self.tree.as_mut() else {
            return;
        };
        if let Some(task) = self.search_task.take() {
            task.cancel.store(true, Ordering::Relaxed);
            // Avoid cloning the entire tree when a search still owns an Arc.
            let _ = task.rx.recv();
        }
        self.search_dirty = self.search_open;
        self.search_results.clear();
        let tree_mut = Arc::make_mut(tree_arc);
        if tree_mut.remove(&target.absolute_path).is_none() {
            return;
        }
        // Walk current navigation back up if it now points into a removed subtree.
        while self.current.resolve(tree_mut).is_none() && !self.current.steps.is_empty() {
            if let Some(parent) = self.current.pop() {
                self.current = parent;
            } else {
                self.current = NodePath::root();
                break;
            }
        }
        self.context_target = None;
        self.invalidate_sunburst();
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        for df in &dropped {
            let Some(path) = df.path.clone() else {
                continue;
            };
            let target = if path.is_dir() {
                Some(path)
            } else if path.is_file() {
                path.parent().map(|p| p.to_path_buf())
            } else {
                None
            };
            if let Some(p) = target {
                self.start_scan(p);
                break; // only handle the first valid drop
            }
        }
    }
}

impl eframe::App for SpaciApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let palette = theme::apply(ctx, self.theme_mode);
        self.pump_scan_events();
        self.update_window_title(ctx);
        self.handle_dropped_files(ctx);

        // Keyboard shortcuts
        let (esc, back, toggle_search) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Backspace),
                i.modifiers.ctrl && i.key_pressed(egui::Key::F),
            )
        });
        if toggle_search && matches!(self.state, State::Viewing) {
            self.search_open = !self.search_open;
            if !self.search_open {
                self.search_query.clear();
                self.search_results.clear();
            }
        }
        if esc {
            if self.search_open {
                self.search_open = false;
                self.search_query.clear();
                self.search_results.clear();
            } else if matches!(self.state, State::Viewing) {
                self.go_back();
            }
        } else if back && matches!(self.state, State::Viewing) && !self.search_open {
            self.go_back();
        }

        // Top toolbar
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t("app.title"))
                            .color(palette.text)
                            .size(16.0)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    ui.add(egui::Separator::default().vertical().spacing(8.0));
                    ui.add_space(6.0);

                    let can_back = matches!(self.state, State::Viewing)
                        && (!self.history.is_empty() || !self.current.steps.is_empty());
                    let back_resp = ui
                        .add_enabled(
                            can_back,
                            egui::Button::new(
                                egui::RichText::new(egui_phosphor::regular::ARROW_LEFT).size(18.0),
                            ),
                        )
                        .on_hover_text(t("btn.back"));
                    if back_resp.clicked() {
                        self.go_back();
                    }

                    if matches!(self.state, State::Viewing) {
                        let refresh_resp = ui
                            .button(
                                egui::RichText::new(egui_phosphor::regular::ARROW_CLOCKWISE)
                                    .size(18.0),
                            )
                            .on_hover_text(t("btn.refresh"));
                        if refresh_resp.clicked() {
                            if ctx.input(|i| i.modifiers.shift) {
                                self.session = Session::default();
                            }
                            let root = PathBuf::from(&self.scan_root_prefix);
                            self.start_scan(root);
                        }
                        let search_resp = ui
                            .button(
                                egui::RichText::new(egui_phosphor::regular::MAGNIFYING_GLASS)
                                    .size(18.0),
                            )
                            .on_hover_text(t("btn.search"));
                        if search_resp.clicked() {
                            self.search_open = !self.search_open;
                            if !self.search_open {
                                self.search_query.clear();
                                self.search_results.clear();
                            }
                        }
                        let funnel_color = if self.filter.is_active() {
                            palette.accent
                        } else {
                            palette.text
                        };
                        let filter_resp = ui
                            .button(
                                egui::RichText::new(egui_phosphor::regular::FUNNEL)
                                    .size(18.0)
                                    .color(funnel_color),
                            )
                            .on_hover_text(t("btn.filters"));
                        if filter_resp.clicked() {
                            self.filters_open = !self.filters_open;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Theme toggle (Phosphor icons: sun / moon / half-circle)
                        let icon = match self.theme_mode {
                            ThemeMode::Light => egui_phosphor::regular::SUN,
                            ThemeMode::Dark => egui_phosphor::regular::MOON,
                            ThemeMode::System => egui_phosphor::regular::CIRCLE_HALF,
                        };
                        let resp = ui.button(egui::RichText::new(icon).size(18.0));
                        if resp.clicked() {
                            self.theme_mode = match self.theme_mode {
                                ThemeMode::System => ThemeMode::Light,
                                ThemeMode::Light => ThemeMode::Dark,
                                ThemeMode::Dark => ThemeMode::System,
                            };
                        }
                        // Language toggle
                        let lang_label = match i18n::current() {
                            Lang::Ru => "RU",
                            Lang::En => "EN",
                        };
                        if ui.button(lang_label).clicked() {
                            i18n::set_lang(match i18n::current() {
                                Lang::Ru => Lang::En,
                                Lang::En => Lang::Ru,
                            });
                        }
                    });
                });
            });

        // Search input row (Ctrl+F toggles). Sits just below the toolbar.
        if matches!(self.state, State::Viewing) && self.search_open {
            egui::TopBottomPanel::top("search_bar")
                .frame(
                    egui::Frame::NONE
                        .fill(palette.surface)
                        .inner_margin(egui::Margin::symmetric(14, 8)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(egui_phosphor::regular::MAGNIFYING_GLASS)
                                .size(16.0)
                                .color(palette.text_muted),
                        );
                        let resp = ui.add_sized(
                            [ui.available_width() - 80.0, 24.0],
                            egui::TextEdit::singleline(&mut self.search_query)
                                .hint_text(t("search.hint"))
                                .desired_width(f32::INFINITY),
                        );
                        if resp.changed() {
                            self.search_dirty = true;
                        }
                        if ui
                            .small_button(egui_phosphor::regular::X)
                            .on_hover_text(t("btn.close"))
                            .clicked()
                        {
                            self.search_open = false;
                            self.search_query.clear();
                            self.search_results.clear();
                        }
                        // Auto-focus on open
                        if !resp.has_focus() && self.search_query.is_empty() {
                            resp.request_focus();
                        }
                    });
                });
        }

        self.update_search();

        // Search results row — visible when we have hits.
        if matches!(self.state, State::Viewing)
            && self.search_open
            && !self.search_results.is_empty()
        {
            let max_h = (ctx.screen_rect().height() * 0.35).clamp(120.0, 340.0);
            let results = &self.search_results;
            let mut goto: Option<NodePath> = None;
            egui::TopBottomPanel::bottom("search_results")
                .min_height(60.0)
                .max_height(max_h)
                .frame(
                    egui::Frame::NONE
                        .fill(palette.surface)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}{}",
                            t("search.results"),
                            results.len(),
                            if results.len() >= SEARCH_MAX_RESULTS {
                                "+"
                            } else {
                                ""
                            }
                        ))
                        .color(palette.text_muted)
                        .size(12.0),
                    );
                    ui.add_space(4.0);
                    let row_height = ui.text_style_height(&egui::TextStyle::Body);
                    egui::ScrollArea::vertical().show_rows(
                        ui,
                        row_height,
                        results.len(),
                        |ui, range| {
                            for hit in &results[range] {
                                let icon = if hit.is_dir {
                                    egui_phosphor::regular::FOLDER
                                } else {
                                    egui_phosphor::regular::FILE
                                };
                                let text = format!(
                                    "{}  {}   —   {}",
                                    icon,
                                    hit.name,
                                    format_size(hit.size)
                                );
                                let resp = ui.add(
                                    egui::Label::new(egui::RichText::new(text).color(palette.text))
                                        .sense(egui::Sense::click())
                                        .truncate(),
                                );
                                if resp.clicked() {
                                    goto = Some(hit.path.clone());
                                }
                            }
                        },
                    );
                });
            if let Some(path) = goto {
                self.navigate_to_hit(path);
            }
        }

        // Filters panel — sits under toolbar; when search is open, it appears under search.
        if matches!(self.state, State::Viewing) && self.filters_open {
            egui::TopBottomPanel::top("filters")
                .frame(
                    egui::Frame::NONE
                        .fill(palette.surface)
                        .inner_margin(egui::Margin::symmetric(14, 10)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(t("filter.type"))
                                .color(palette.text_muted)
                                .size(12.0),
                        );
                        for (cat, label_key) in [
                            (FilterCategory::All, "filter.cat.all"),
                            (FilterCategory::Video, "filter.cat.video"),
                            (FilterCategory::Audio, "filter.cat.audio"),
                            (FilterCategory::Image, "filter.cat.image"),
                            (FilterCategory::Document, "filter.cat.document"),
                            (FilterCategory::Code, "filter.cat.code"),
                            (FilterCategory::Archive, "filter.cat.archive"),
                            (FilterCategory::Executable, "filter.cat.executable"),
                            (FilterCategory::Other, "filter.cat.other"),
                        ] {
                            if ui
                                .selectable_label(self.filter.category == cat, t(label_key))
                                .clicked()
                            {
                                self.filter.category = cat;
                            }
                        }

                        ui.add_space(16.0);
                        ui.label(
                            egui::RichText::new(t("filter.min_size"))
                                .color(palette.text_muted)
                                .size(12.0),
                        );
                        let buckets: [(u64, &str); 6] = [
                            (0, "—"),
                            (1024 * 1024, "1 МБ"),
                            (10 * 1024 * 1024, "10 МБ"),
                            (100 * 1024 * 1024, "100 МБ"),
                            (1024 * 1024 * 1024, "1 ГБ"),
                            (10 * 1024 * 1024 * 1024, "10 ГБ"),
                        ];
                        for (bytes, label) in buckets {
                            if ui
                                .selectable_label(self.filter.min_size_bytes == bytes, label)
                                .clicked()
                            {
                                self.filter.min_size_bytes = bytes;
                            }
                        }

                        ui.add_space(16.0);
                        if ui.button(t("filter.reset")).clicked() {
                            self.filter = FilterState::default();
                        }
                    });
                });
        }

        // Breadcrumbs row — only while viewing a scan.
        if matches!(self.state, State::Viewing) {
            egui::TopBottomPanel::top("breadcrumbs")
                .frame(
                    egui::Frame::NONE
                        .fill(palette.bg)
                        .inner_margin(egui::Margin::symmetric(14, 6)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let mut crumb_click: Option<usize> = None;
                        if let Some(tree) = &self.tree {
                            let root_is_current = self.current.steps.is_empty();
                            let root_rich = egui::RichText::new(&self.scan_root_prefix).color(
                                if root_is_current {
                                    palette.text
                                } else {
                                    palette.text_muted
                                },
                            );
                            let root_resp =
                                ui.add(egui::Label::new(root_rich).sense(egui::Sense::click()));
                            if root_resp.clicked() && !root_is_current {
                                crumb_click = Some(usize::MAX); // sentinel: go to root
                            }
                            let steps = self.current.steps.clone();
                            let mut dir_id: DirId = ROOT_DIR;
                            for (depth, step) in steps.iter().copied().enumerate() {
                                let dir = &tree.dirs[dir_id as usize];
                                let slot = dir.children_start + step;
                                if slot >= dir.children_end {
                                    break;
                                }
                                let child = tree.children[slot as usize];
                                let (name, next_dir): (&str, Option<DirId>) = match child {
                                    ChildRef::Subdir(s) => {
                                        (tree.name(tree.dirs[s as usize].name), Some(s))
                                    }
                                    ChildRef::File(f) => {
                                        (tree.name(tree.files[f as usize].name), None)
                                    }
                                };
                                ui.label(egui::RichText::new(" › ").color(palette.text_muted));
                                let is_last = depth == steps.len() - 1;
                                let rich = egui::RichText::new(name).color(if is_last {
                                    palette.text
                                } else {
                                    palette.text_muted
                                });
                                let resp =
                                    ui.add(egui::Label::new(rich).sense(egui::Sense::click()));
                                if resp.clicked() {
                                    crumb_click = Some(depth);
                                }
                                match next_dir {
                                    Some(d) => dir_id = d,
                                    None => break,
                                }
                            }
                        }
                        if let Some(depth) = crumb_click {
                            let new_path = if depth == usize::MAX {
                                NodePath::root()
                            } else {
                                NodePath {
                                    steps: self.current.steps[..=depth].to_vec(),
                                }
                            };
                            self.history.push(self.current.clone());
                            self.current = new_path;
                            self.invalidate_sunburst();
                        }
                    });
                });
        }

        // Left: disks panel
        egui::SidePanel::left("disks")
            .resizable(false)
            .default_width(180.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.surface)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(t("label.disks"))
                        .color(palette.text_muted)
                        .size(12.0),
                );
                ui.add_space(6.0);
                #[cfg(windows)]
                if !self.elevated && !matches!(self.state, State::Scanning) {
                    if ui
                        .small_button(t("btn.mft"))
                        .on_hover_text(t("btn.restart_admin"))
                        .clicked()
                    {
                        match file_ops::restart_admin() {
                            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                            Err(e) => self.scan_error = Some(e),
                        }
                    }
                    ui.add_space(6.0);
                }
                if self.elevated && !matches!(self.state, State::Scanning) {
                    ui.checkbox(&mut self.verify_mft, t("btn.verify"))
                        .on_hover_text(t("label.verify"));
                    ui.add_space(6.0);
                }
                let disks = self.disks.clone();
                for d in &disks {
                    let is_selected = !self.scan_root_prefix.is_empty()
                        && self
                            .scan_root_prefix
                            .trim_end_matches('\\')
                            .eq_ignore_ascii_case(d.root.trim_end_matches('\\'));
                    let label = format!(
                        "{}:  {} / {}",
                        d.letter,
                        format_size(d.used_bytes()),
                        format_size(d.total_bytes)
                    );
                    let (fill, stroke_color, text_color) = if is_selected {
                        (
                            blend(palette.surface, palette.accent, 0.14),
                            palette.accent,
                            palette.text,
                        )
                    } else {
                        (palette.surface, palette.divider, palette.text)
                    };
                    let resp = ui.add(
                        egui::Button::new(egui::RichText::new(label).color(text_color))
                            .fill(fill)
                            .stroke(egui::Stroke::new(
                                if is_selected { 1.5 } else { 1.0 },
                                stroke_color,
                            ))
                            .min_size(egui::vec2(150.0, 32.0)),
                    );
                    if resp.clicked() {
                        self.start_scan(PathBuf::from(&d.root));
                    }
                    // Used-bar at the bottom edge of the button
                    let rect = resp.rect;
                    let used_frac = if d.total_bytes > 0 {
                        d.used_bytes() as f32 / d.total_bytes as f32
                    } else {
                        0.0
                    };
                    let bar_rect = egui::Rect::from_min_size(
                        rect.left_bottom() - egui::vec2(0.0, 4.0),
                        egui::vec2(rect.width() * used_frac, 3.0),
                    );
                    ui.painter().rect_filled(bar_rect, 1.0, palette.accent);
                    ui.add_space(6.0);
                }
            });

        // Bottom status bar
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg)
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ctx, |ui| {
                if let Some(e) = &self.scan_error {
                    ui.colored_label(egui::Color32::from_rgb(218, 80, 70), e);
                }
                ui.horizontal(|ui| match self.state {
                    State::Idle => {
                        ui.label(egui::RichText::new(t("label.no_scan")).color(palette.text_muted));
                    }
                    State::Scanning => {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {}",
                                t("label.scanning"),
                                if self.progress_current.is_empty() {
                                    "…".to_string()
                                } else {
                                    truncate_middle(&self.progress_current, 80)
                                }
                            ))
                            .color(palette.text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(t("btn.cancel")).clicked() {
                                self.cancel_scan();
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {} • {}",
                                    format_count(self.progress_files),
                                    t("label.files").to_lowercase(),
                                    format_size(self.progress_bytes)
                                ))
                                .color(palette.text_muted),
                            );
                        });
                    }
                    State::Viewing => {
                        if let Some((backend, elapsed, reason)) = &self.scan_info {
                            let name = match backend {
                                Backend::Walk => t("label.walk"),
                                Backend::Mft => "NTFS MFT",
                                Backend::Usn => "MFT + USN",
                                Backend::Unchanged => t("label.unchanged"),
                            };
                            let response = ui.label(
                                egui::RichText::new(format!(
                                    "{name} · {:.3} s",
                                    elapsed.as_secs_f64()
                                ))
                                .color(palette.accent),
                            );
                            if let Some(reason) = reason {
                                response.on_hover_text(format!("MFT · {reason}"));
                            }
                        }
                        if let Some(ResolvedNode::Dir(_, d)) = self.current_resolved() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}: {} • {}: {}",
                                    t("label.files"),
                                    format_count(d.file_count as u64),
                                    t("label.dirs"),
                                    format_count(d.dir_count as u64),
                                ))
                                .color(palette.text_muted),
                            );
                        }
                    }
                });
            });

        // Central area
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(ctx, |ui| {
                match self.state {
                    State::Idle => {
                        centered_hint(ui, &palette, t("label.no_scan"));
                    }
                    State::Scanning => {
                        draw_scanning(
                            ui,
                            &palette,
                            self.progress_files,
                            self.progress_bytes,
                            &self.progress_current,
                        );
                    }
                    State::Viewing => {
                        self.ensure_sunburst_cache();
                        let Some(data) = self.sunburst_cache.as_ref() else {
                            centered_hint(ui, &palette, t("label.no_scan"));
                            return;
                        };
                        let Some(tree) = self.tree.clone() else {
                            return;
                        };
                        const NAV_ANIM_MS: u64 = 220;
                        let transition_progress = self.nav_anim_start.map(|t| {
                            (t.elapsed().as_secs_f32() / (NAV_ANIM_MS as f32 / 1000.0))
                                .clamp(0.0, 1.0)
                        });
                        // When the animation finishes, clear the timer.
                        if let Some(p) = transition_progress {
                            if p >= 1.0 {
                                self.nav_anim_start = None;
                            } else {
                                let ms = NAV_ANIM_MS
                                    .saturating_sub(
                                        self.nav_anim_start.unwrap().elapsed().as_millis() as u64,
                                    )
                                    .max(16);
                                ctx.request_repaint_after(Duration::from_millis(ms.min(16)));
                            }
                        }
                        let resp = sunburst::show(
                            ui,
                            data,
                            &mut self.sunburst_baked,
                            &palette,
                            self.scan_total_bytes,
                            transition_progress,
                        );

                        // Tooltip delay logic
                        let new_target_id = resp.hovered.as_ref().map(hover_key);
                        if new_target_id != self.hover_target_id {
                            self.hover_target_id = new_target_id;
                            self.hover_since = if self.hover_target_id.is_some() {
                                Some(Instant::now())
                            } else {
                                None
                            };
                        }
                        let should_show_tooltip = match self.hover_since {
                            Some(t) => t.elapsed() >= TOOLTIP_DELAY,
                            None => false,
                        };
                        if should_show_tooltip {
                            if let Some(hover) = &resp.hovered {
                                show_tooltip_for(ui, &palette, &tree, hover, &self.current);
                            }
                        } else if let Some(t) = self.hover_since {
                            let remaining = TOOLTIP_DELAY.saturating_sub(t.elapsed());
                            if !remaining.is_zero() {
                                ctx.request_repaint_after(remaining);
                            }
                        }

                        // Click: dive only on regular segments (ignore free-space / aggregate).
                        if let Some(click) = resp.clicked.clone() {
                            if matches!(click.kind, SegmentKind::Regular) {
                                let absolute = NodePath {
                                    steps: self
                                        .current
                                        .steps
                                        .iter()
                                        .copied()
                                        .chain(click.path.steps.iter().copied())
                                        .collect(),
                                };
                                self.dive(absolute);
                            }
                        }

                        // Right-click: capture target for context menu (regular segments only).
                        if let Some(rc) = resp.right_clicked.clone() {
                            match rc.kind {
                                SegmentKind::Regular => {
                                    let absolute = NodePath {
                                        steps: self
                                            .current
                                            .steps
                                            .iter()
                                            .copied()
                                            .chain(rc.path.steps.iter().copied())
                                            .collect(),
                                    };
                                    if let Some(resolved) = absolute.resolve(&tree) {
                                        let full_path = absolute.full_path(&tree);
                                        self.context_target = Some(ContextTarget {
                                            absolute_path: absolute.clone(),
                                            display_path: full_path,
                                            is_dir: resolved.is_dir(),
                                        });
                                    }
                                }
                                _ => self.context_target = None,
                            }
                        }

                        // Attach context menu when we have a target.
                        if self.context_target.is_some() {
                            let target = self.context_target.clone();
                            let mut pending_rescan = false;
                            resp.response.context_menu(|ui| {
                                let Some(t_) = &target else { return };
                                ui.set_min_width(220.0);
                                if ui
                                    .button(format!(
                                        "{}  {}",
                                        egui_phosphor::regular::FOLDER_OPEN,
                                        t("menu.open_explorer"),
                                    ))
                                    .clicked()
                                {
                                    let _ = file_ops::open_in_explorer(&t_.display_path, t_.is_dir);
                                    ui.close_menu();
                                }
                                if ui
                                    .button(format!(
                                        "{}  {}",
                                        egui_phosphor::regular::COPY,
                                        t("menu.copy_path"),
                                    ))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(t_.display_path.display().to_string());
                                    ui.close_menu();
                                }
                                ui.separator();
                                let delete_btn = ui.button(
                                    egui::RichText::new(format!(
                                        "{}  {}",
                                        egui_phosphor::regular::TRASH,
                                        t("menu.delete_recycle"),
                                    ))
                                    .color(egui::Color32::from_rgb(220, 90, 90)),
                                );
                                if delete_btn.clicked() {
                                    if file_ops::move_to_trash(&t_.display_path).is_ok() {
                                        pending_rescan = true;
                                    }
                                    ui.close_menu();
                                }
                            });
                            if pending_rescan {
                                // Drop the local Arc clone so Arc::make_mut in
                                // apply_incremental_delete sees a unique owner
                                // and can mutate in place (no big clone).
                                drop(tree);
                                self.apply_incremental_delete();
                            }
                        }
                    }
                }
            });
    }
}

fn truncate_middle(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let keep = (max - 1) / 2;
    let head: String = chars.iter().take(keep).collect();
    let tail: String = chars.iter().skip(chars.len() - keep).collect();
    format!("{}…{}", head, tail)
}

fn centered_hint(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.4);
        ui.label(
            egui::RichText::new(text)
                .color(palette.text_muted)
                .size(14.0),
        );
    });
}

fn draw_scanning(ui: &mut egui::Ui, palette: &Palette, files: u64, bytes: u64, current: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        ui.label(
            egui::RichText::new(t("label.scanning"))
                .color(palette.text)
                .size(18.0)
                .strong(),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!(
                "{} {} • {}",
                format_count(files),
                t("label.files").to_lowercase(),
                format_size(bytes)
            ))
            .color(palette.text_muted),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(truncate_middle(current, 100))
                .color(palette.text_muted)
                .monospace(),
        );
        ui.add_space(10.0);
        ui.add(egui::Spinner::new().size(28.0).color(palette.accent));
    });
}

fn show_tooltip_for(
    ui: &mut egui::Ui,
    palette: &Palette,
    tree: &FsTree,
    hover: &HoverInfo,
    base_path: &NodePath,
) {
    egui::show_tooltip_at_pointer(
        ui.ctx(),
        egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("spaci_tt")),
        egui::Id::new("spaci_tt_content"),
        |ui| {
            ui.set_max_width(420.0);
            match &hover.kind {
                SegmentKind::FreeSpace { size } => {
                    ui.label(egui::RichText::new(t("label.free_space")).color(palette.text));
                    ui.separator();
                    ui.label(
                        egui::RichText::new(
                            format!("{}: {}", t("label.size"), format_size(*size),),
                        )
                        .color(palette.text),
                    );
                }
                SegmentKind::Aggregate { count, size } => {
                    let absolute = combine_paths(base_path, &hover.path);
                    let parent_abs = absolute.full_path(tree).display().to_string();
                    ui.label(
                        egui::RichText::new(format!("{} / {}", parent_abs, t("label.other")))
                            .color(palette.text)
                            .monospace(),
                    );
                    ui.separator();
                    ui.label(
                        egui::RichText::new(
                            format!("{}: {}", t("label.size"), format_size(*size),),
                        )
                        .color(palette.text),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            t("label.files"),
                            format_count(*count as u64),
                        ))
                        .color(palette.text_muted),
                    );
                }
                SegmentKind::Regular => {
                    let absolute = combine_paths(base_path, &hover.path);
                    let Some(resolved) = absolute.resolve(tree) else {
                        return;
                    };
                    let abs = absolute.full_path(tree).display().to_string();
                    ui.label(egui::RichText::new(abs).color(palette.text).monospace());
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            t("label.size"),
                            format_size(resolved.size())
                        ))
                        .color(palette.text),
                    );
                    if let ResolvedNode::Dir(_, d) = &resolved {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {} • {}: {}",
                                t("label.files"),
                                format_count(d.file_count as u64),
                                t("label.dirs"),
                                format_count(d.dir_count as u64),
                            ))
                            .color(palette.text_muted),
                        );
                        if !d.accessible {
                            ui.label(
                                egui::RichText::new(t("label.inaccessible"))
                                    .color(palette.text_muted)
                                    .italics(),
                            );
                        }
                    }
                }
            }
        },
    );
}

fn combine_paths(base: &NodePath, rel: &NodePath) -> NodePath {
    NodePath {
        steps: base
            .steps
            .iter()
            .copied()
            .chain(rel.steps.iter().copied())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_search_and_reuse_mesh_in_headless_frames() {
        use eframe::App;
        let ctx = egui::Context::default();
        let mut app = SpaciApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        let render = |app: &mut SpaciApp, frame: &mut eframe::Frame| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 760.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.update(ctx, frame));
            assert!(!ctx
                .tessellate(output.shapes, output.pixels_per_point)
                .is_empty());
        };
        app.start_scan(std::env::current_dir().unwrap().join("src"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(app.state, State::Scanning) {
            assert!(Instant::now() < deadline);
            render(&mut app, &mut frame);
            std::thread::yield_now();
        }
        assert!(matches!(app.scan_info, Some((Backend::Walk, _, None))));
        render(&mut app, &mut frame);
        let mesh = app.sunburst_baked.as_ref().unwrap().mesh.clone();
        render(&mut app, &mut frame);
        assert!(Arc::ptr_eq(
            &mesh,
            &app.sunburst_baked.as_ref().unwrap().mesh
        ));
        app.search_open = true;
        app.search_query = "nothing-to-find".into();
        app.search_dirty = true;
        app.update_search();
        app.search_query = "WALKER.rs".into();
        app.search_dirty = true;
        while app.search_results.is_empty() {
            assert!(Instant::now() < deadline);
            render(&mut app, &mut frame);
            std::thread::yield_now();
        }
        assert_eq!(app.search_results[0].name, "walker.rs");
        app.start_scan(std::env::current_dir().unwrap().join("src"));
        assert!(app.search_results.is_empty());
        app.cancel_scan();
    }

    #[test]
    fn name_matches_ascii_substring() {
        assert!(name_matches("file.log", "log"));
        assert!(name_matches("file.log", "file"));
        assert!(name_matches("file.log", ".l"));
        assert!(!name_matches("file.log", "xyz"));
    }

    #[test]
    fn name_matches_is_case_insensitive_ascii() {
        // q_lower is passed pre-lowered by callers; verify the ASCII fast path.
        assert!(name_matches("README.md", "readme"));
        assert!(name_matches("INDEX.JS", "index.js"));
        assert!(name_matches("Cargo.toml", "cargo"));
    }

    #[test]
    fn name_matches_empty_query_matches_any_name() {
        assert!(name_matches("anything", ""));
    }

    #[test]
    fn name_matches_longer_query_than_name_fails() {
        assert!(!name_matches("hi", "hello"));
    }

    #[test]
    fn name_matches_unicode_fallback() {
        // Non-ASCII forces the unicode fallback (to_lowercase + contains).
        assert!(name_matches("файл.txt", "файл"));
        assert!(name_matches("ФАЙЛ.txt", "файл"));
        assert!(!name_matches("другое.txt", "файл"));
    }

    #[test]
    fn combine_paths_concatenates_steps() {
        let base = NodePath { steps: vec![1, 2] };
        let rel = NodePath { steps: vec![3, 4] };
        let combined = combine_paths(&base, &rel);
        assert_eq!(combined.steps, vec![1, 2, 3, 4]);
    }

    #[test]
    fn combine_paths_with_empty_base() {
        let combined = combine_paths(&NodePath::root(), &NodePath { steps: vec![5] });
        assert_eq!(combined.steps, vec![5]);
    }
}
