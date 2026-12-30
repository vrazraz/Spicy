mod assistant;
mod toolbar;

use super::dial::{self, drives::Picker, Action, Dial};
use crate::disks::{list_fixed_disks, Disk};
use crate::i18n::{self, format_count, format_size, t, Lang};
use crate::ops::file_ops;
use crate::ops::folders;
#[cfg(test)]
use crate::scan::search::name_matches;
use crate::scan::{
    search::{self, Hit as SearchHit, LIMIT as SEARCH_MAX_RESULTS},
    spawn_scan, Backend, DirId, FsTree, NodePath, ResolvedNode, ScanEvent, Session,
};
use crate::theme::{self, Palette, ThemeMode};
use crate::ui::sunburst::{self, BakedSunburst, HoverInfo, SegmentKind, SunburstData};
use crossbeam_channel::Receiver;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const PRODUCT_NAME: &str = env!("PRODUCT_NAME");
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

pub struct SpicyApp {
    assistant: assistant::Assistant,
    logo: egui::TextureHandle,
    disks: Vec<Disk>,
    state: State,
    theme_mode: ThemeMode,
    dial: Dial,
    picker: Picker,
    search_scope: search::Scope,
    search_after_scan: Option<search::Scope>,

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

    // Reuse the sunburst until the path or scan data changes.
    sunburst_cache: Option<SunburstData>,
    sunburst_key: Option<(Vec<u32>, u64)>,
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

impl SpicyApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Install Phosphor icon font (thin, linear, minimalist) alongside default fonts.
        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        dial::install(&mut fonts);
        // The first frame only uses a handful of digits, letters and icons.
        cc.egui_ctx.options_mut(|o| o.preload_font_glyphs = false);
        cc.egui_ctx.set_fonts(fonts);

        // Slightly larger default text for readability; disable egui tween animations
        // (tooltip fade-in, button state transitions, etc.) for a snappier feel.
        let mut style = (*cc.egui_ctx.style()).clone();
        for (_, font) in style.text_styles.iter_mut() {
            font.size *= 1.05;
        }
        style.animation_time = 0.0;
        cc.egui_ctx.set_style(style);

        // Cache the top-left logo at multiple scales for high DPI.
        let icon = super::app_icon();
        let logo = cc.egui_ctx.load_texture(
            PRODUCT_NAME,
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
        );
        Self {
            assistant: assistant::Assistant::default(),
            logo,
            disks: list_fixed_disks(),
            state: State::Idle,
            theme_mode: ThemeMode::System,
            dial: Dial::default(),
            picker: Picker::default(),
            search_scope: search::Scope::All,
            search_after_scan: None,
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
            nav_anim_start: None,
            progress_files: 0,
            progress_bytes: 0,
            progress_current: String::new(),
        }
    }

    fn invalidate_sunburst(&mut self) {
        self.assistant.reset_view();
        self.context_target = None;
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
        if self
            .sunburst_key
            .as_ref()
            .is_some_and(|(path, total)| *total == total_used && *path == self.current.steps)
        {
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
            let data = sunburst::build_sunburst(&tree, dir_id, free_bytes);
            self.assistant.questions.bind(&tree, &self.current, &data);
            self.sunburst_cache = Some(data);
            self.sunburst_key = Some((self.current.steps.clone(), total_used));
            self.sunburst_baked = None;
            // Reveal each new level without modifying the baked vertices.
            self.nav_anim_start = Some(Instant::now());
        }
    }

    fn start_scan(&mut self, path: PathBuf) {
        self.cancel_scan();
        self.dial = Dial::default();
        self.picker = Picker::default();
        self.ctx.request_repaint();
        self.search_after_scan = None;
        self.search_scope = search::Scope::All;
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
                    if let Some(scope) = self.search_after_scan.take() {
                        self.search_scope = scope;
                        self.search_open = true;
                    }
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

    fn current_resolved(&self) -> Option<ResolvedNode<'_>> {
        let tree = self.tree.as_ref()?;
        self.current.resolve(tree)
    }

    fn update_window_title(&self, ctx: &egui::Context) {
        let title = match self.state {
            State::Scanning => format!(
                "{PRODUCT_NAME} — {} {}",
                t("label.scanning"),
                self.scan_root_prefix
            ),
            State::Viewing if !self.scan_root_prefix.is_empty() => {
                format!("{PRODUCT_NAME} — {}", self.scan_root_prefix)
            }
            _ => PRODUCT_NAME.to_owned(),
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
            let scope = self.search_scope;
            let ctx = self.ctx.clone();
            rayon::spawn(move || {
                let hits = match scope {
                    search::Scope::All => search::find(&tree, &query, &cancel),
                    _ => search::find_in(&tree, &query, &cancel, scope),
                };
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

    fn dive(&mut self, path: NodePath) {
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        // Chart segments and search results both navigate to directories.
        let target_path = match path.resolve(tree) {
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

    fn choose_drive(&mut self) {
        self.state = State::Idle;
        self.dial = Dial::default();
        self.picker = Picker::default();
        self.disks = list_fixed_disks();
        self.scan_error = None;
        self.ctx.request_repaint();
    }

    fn run_dial(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::Drives => self.choose_drive(),
            Action::Pick => {
                if let Some(path) = folders::pick()? {
                    self.start_scan(path);
                }
            }
            Action::Place(place) => self.start_scan(folders::known(place)?),
            Action::Temp => self.start_scan(std::env::temp_dir()),
            Action::Theme(mode) => self.theme_mode = mode,
            Action::Language(lang) => i18n::set_lang(lang.unwrap_or_else(Lang::auto_detect)),
            Action::Search(scope) => {
                if matches!(self.state, State::Viewing) {
                    self.search_open = true;
                    self.search_scope = scope;
                    self.search_dirty = true;
                } else if let Some(path) = folders::pick()? {
                    self.start_scan(path);
                    self.search_after_scan = Some(scope);
                }
            }
            Action::Refresh(full) => {
                if full {
                    self.session = Session::default();
                }
                self.start_scan(PathBuf::from(&self.scan_root_prefix));
            }
            Action::Root => {
                if !self.current.steps.is_empty() {
                    self.dive(NodePath::root());
                }
            }
            Action::Back => self.go_back(),
        }
        self.ctx.request_repaint();
        Ok(())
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

impl eframe::App for SpicyApp {
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        // egui sizes each row of the font atlas to the GPU texture limit (often
        // 16384). The only other app texture is the 128 px logo. Let the atlas
        // grow vertically as needed instead of reserving thousands of empty columns.
        if let Some(limit) = input.max_texture_side {
            let scale = input.viewport().native_pixels_per_point.unwrap_or(1.);
            input.max_texture_side = Some(limit.min(if scale > 1. { 2048 } else { 1024 }));
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let palette = theme::apply(ctx, self.theme_mode);
        self.poll_assistant();
        self.pump_scan_events();
        self.update_window_title(ctx);
        let ai_open = self.assistant.is_open();
        if !ai_open {
            self.handle_dropped_files(ctx);
        }

        // Keyboard shortcuts
        let (mut esc, back, toggle_search) = if ai_open {
            (false, false, false)
        } else {
            ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::Escape),
                    i.key_pressed(egui::Key::Backspace),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::F),
                )
            })
        };
        let now = ctx.input(|i| i.time);
        let space = ctx.input(|i| {
            i.modifiers.is_none()
                && i.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Space,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
        });
        if !ai_open
            && (space && !ctx.wants_keyboard_input())
            && !matches!(self.state, State::Scanning)
        {
            if self.dial.visible() {
                self.dial.dismiss(now);
            } else {
                self.dial.open(now);
            }
        }
        if esc && self.dial.visible() {
            self.dial.dismiss(now);
            esc = false;
        } else if esc && matches!(self.state, State::Idle) {
            if self.tree.is_some() {
                self.state = State::Viewing;
            }
            esc = false;
        } else if esc && matches!(self.state, State::Scanning) {
            self.cancel_scan();
            esc = false;
        }
        if toggle_search && matches!(self.state, State::Viewing) && !self.dial.visible() {
            self.toggle_search();
        }
        if esc {
            if self.search_open {
                self.search_open = false;
                self.search_query.clear();
                self.search_results.clear();
            } else if matches!(self.state, State::Viewing) {
                self.go_back();
            }
        } else if back
            && matches!(self.state, State::Viewing)
            && !self.search_open
            && !self.dial.visible()
        {
            self.go_back();
        }

        self.navigation_bar(ctx, &palette);
        // Search input row (Ctrl+F toggles).
        if matches!(self.state, State::Viewing) && self.search_open && !self.dial.visible() {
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
                        if self.search_scope != search::Scope::All {
                            let scope = if self.search_scope == search::Scope::Files {
                                t("scope.files")
                            } else {
                                t("scope.folders")
                            };
                            if ui.small_button(format!("{scope} ×")).clicked() {
                                self.search_scope = search::Scope::All;
                                self.search_dirty = true;
                            }
                        }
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
                            .button(egui::RichText::new(egui_phosphor::regular::X).size(20.))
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
            && !self.dial.visible()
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
                self.dive(path);
            }
        }

        // Scan status and errors only. The picker and loader have their own captions.
        if matches!(self.state, State::Viewing) || self.scan_error.is_some() {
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
                        State::Idle | State::Scanning => {}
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
                            self.assistant.status(ui);
                        }
                    });
                });
        }
        let controls = self.lower_tools(ctx, &palette);
        // Central area
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(ctx, |canvas| {
                let layout = self.assistant.questions.layout(canvas.max_rect(), controls);
                let mut chart = canvas.new_child(egui::UiBuilder::new().max_rect(layout.chart));
                let ui = &mut chart;
                match (&self.state, self.dial.visible()) {
                    (State::Idle, false) => {
                        if let Some(index) = self.picker.show(ui, &self.disks) {
                            self.start_scan(PathBuf::from(&self.disks[index].root));
                        }
                    }
                    (State::Idle | State::Viewing, true) => {
                        let menu = dial::Menu {
                            viewing: matches!(self.state, State::Viewing),
                            lang: i18n::current(),
                        };
                        if let Some(action) = self.dial.show(ui, &menu, ui.visuals().dark_mode) {
                            if let Err(e) = self.run_dial(action) {
                                self.scan_error = Some(e);
                            }
                        }
                    }
                    (State::Scanning, _) => {
                        dial::loader::show(
                            ui,
                            &self.scan_root_prefix,
                            self.progress_files,
                            self.progress_bytes,
                            &self.progress_current,
                        );
                    }
                    (State::Viewing, false) => {
                        self.ensure_sunburst_cache();
                        let Some(data) = self.sunburst_cache.as_ref() else {
                            centered_hint(ui, &palette, t("label.no_scan"));
                            return;
                        };
                        let Some(tree) = self.tree.clone() else {
                            return;
                        };
                        const NAV_ANIM_MS: u64 = 610;
                        let transition_progress = self.nav_anim_start.map(|t| {
                            (t.elapsed().as_secs_f32() / (NAV_ANIM_MS as f32 / 1000.0))
                                .clamp(0.0, 1.0)
                        });
                        // When the animation finishes, clear the timer.
                        if let Some(p) = transition_progress {
                            if p >= 1.0 {
                                self.nav_anim_start = None;
                            } else {
                                ctx.request_repaint();
                            }
                        }
                        // One continuous background under the chart and all
                        // questions, even when the chart needs to move aside.
                        let bounds = canvas.max_rect();
                        dial::field(
                            &canvas.painter_at(bounds),
                            bounds,
                            bounds.center(),
                            ui.visuals().dark_mode,
                        );
                        let resp = sunburst::show(
                            ui,
                            controls,
                            data,
                            &mut self.sunburst_baked,
                            self.scan_total_bytes
                                .filter(|_| self.current.steps.is_empty()),
                            transition_progress,
                            |relative| {
                                let absolute = combine_paths(&self.current, relative);
                                absolute
                                    .resolve(&tree)
                                    .map(|node| (tree.name(node.name_id()).to_owned(), node.size()))
                                    .unwrap_or_default()
                            },
                        );
                        if data
                            .segments
                            .iter()
                            .any(|s| matches!(s.kind, SegmentKind::Regular))
                        {
                            context_menu_hint(ui, resp.response.rect, &palette);
                        }
                        if resp.focus_clicked {
                            self.dial.open(now);
                            ctx.request_repaint();
                        }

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
                                show_tooltip_for(ui, &tree, hover, &self.current, &self.assistant);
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
                                let absolute = combine_paths(&self.current, &click.path);
                                self.dive(absolute);
                            }
                        }

                        // Right-click: capture target for context menu (regular segments only).
                        // The response also spans the gaps and hub. Never reopen
                        // a previous item's menu on empty space after rotating.
                        if resp.response.secondary_clicked() {
                            self.context_target = None;
                        }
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
                            let mut explain = false;
                            resp.response.context_menu(|ui| {
                                let Some(t_) = &target else { return };
                                ui.set_min_width(220.0);
                                if self.assistant.connected() {
                                    if ui
                                        .button(format!(
                                            "{}  {}",
                                            egui_phosphor::regular::SPARKLE,
                                            t("ai.explain")
                                        ))
                                        .clicked()
                                    {
                                        explain = true;
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                }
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
                            if explain {
                                if let Some(target) = target {
                                    self.ask_question(&tree, &target.absolute_path);
                                }
                            } else if pending_rescan {
                                // Drop the local Arc clone so Arc::make_mut in
                                // apply_incremental_delete sees a unique owner
                                // and can mutate in place (no big clone).
                                drop(tree);
                                self.apply_incremental_delete();
                            }
                        }
                    }
                }
                let wheel = if matches!(self.state, State::Viewing) && !self.dial.visible() {
                    self.sunburst_baked.as_ref()
                } else {
                    None
                };
                self.assistant
                    .questions
                    .show(canvas, layout, wheel, &palette);
            });
        self.assistant_dialog(ctx, &palette);
    }
}

fn context_menu_hint(ui: &egui::Ui, chart: egui::Rect, palette: &Palette) {
    // Keep the hint out of the chart layout and its pointer handling.
    let painter = ui.painter_at(chart);
    let label = painter.text(
        chart.right_top() + egui::vec2(-16., 22.),
        egui::Align2::RIGHT_CENTER,
        t("label.context_menu"),
        egui::FontId::proportional(14.),
        palette.text_muted,
    );
    painter.text(
        label.left_center() - egui::vec2(6., 0.),
        egui::Align2::RIGHT_CENTER,
        egui_phosphor::regular::MOUSE_RIGHT_CLICK,
        egui::FontId::proportional(21.),
        palette.text_muted,
    );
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

fn show_tooltip_for(
    ui: &egui::Ui,
    tree: &FsTree,
    hover: &HoverInfo,
    base_path: &NodePath,
    assistant: &assistant::Assistant,
) {
    dial::segment_hint(ui, |ui, palette| match &hover.kind {
        SegmentKind::FreeSpace { size } => {
            ui.label(egui::RichText::new(t("label.free_space")).color(palette.text));
            ui.add_space(3.);
            ui.label(
                egui::RichText::new(format!("{}: {}", t("label.size"), format_size(*size),))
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
            ui.add_space(3.);
            ui.label(
                egui::RichText::new(format!("{}: {}", t("label.size"), format_size(*size),))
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
            let abs = absolute.full_path(tree);
            ui.label(
                egui::RichText::new(abs.display().to_string())
                    .color(palette.text)
                    .monospace(),
            );
            assistant.hint(ui, &abs, palette);
            ui.add_space(3.);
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
    });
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
    fn selecting_second_drive_shows_loader_then_results_and_preserves_them_on_escape() {
        use eframe::App;
        let ctx = egui::Context::default();
        let mut app = SpicyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        let src = std::env::current_dir().unwrap().join("src");
        app.disks = [('C', src.join("ui")), ('E', src.clone())]
            .into_iter()
            .map(|(letter, root)| Disk {
                root: root.display().to_string(),
                letter,
                total_bytes: 1024,
                free_bytes: 256,
            })
            .collect();
        let mut draw = |app: &mut SpicyApp, time: f64, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                time: Some(time),
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 760.),
                )),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| app.update(ctx, &mut frame));
            assert!(!ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
        };
        let pos = egui::pos2(400., 384.);
        draw(&mut app, 0., vec![]);
        draw(&mut app, 0.5, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            draw(
                &mut app,
                if pressed { 0.8 } else { 0.85 },
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
        assert!(matches!(app.state, State::Scanning));
        assert_eq!(app.scan_root_prefix, src.display().to_string());
        let events = app.rx.take();
        draw(&mut app, 0.9, vec![]);
        app.rx = events;
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(app.state, State::Scanning) {
            assert!(Instant::now() < deadline);
            app.pump_scan_events();
            std::thread::yield_now();
        }
        draw(&mut app, 1.3, vec![]);
        let tree = app.tree.clone().unwrap();
        assert!(app.sunburst_baked.is_some());
        // The home icon precedes the path. Esc restores the last scan.
        let home = egui::pos2(22. + toolbar::LOGO_SPACE, 18.);
        draw(&mut app, 1.35, vec![egui::Event::PointerMoved(home)]);
        for pressed in [true, false] {
            draw(
                &mut app,
                if pressed { 1.4 } else { 1.45 },
                vec![egui::Event::PointerButton {
                    pos: home,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
        draw(&mut app, 1.5, vec![]);
        assert!(matches!(app.state, State::Idle));
        draw(
            &mut app,
            1.6,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(matches!(app.state, State::Viewing));
        assert!(Arc::ptr_eq(&tree, app.tree.as_ref().unwrap()));
    }

    #[test]
    fn right_click_on_empty_space_clears_the_previous_context_target() {
        use eframe::App;
        let ctx = egui::Context::default();
        let mut app = SpicyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        let src = std::env::current_dir().unwrap().join("src");
        app.start_scan(src.clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(app.state, State::Scanning) {
            assert!(Instant::now() < deadline);
            app.pump_scan_events();
            std::thread::yield_now();
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 760.));
        let pos = egui::pos2(74., 118.);
        let mut input = egui::RawInput {
            screen_rect: Some(rect),
            events: vec![egui::Event::PointerMoved(pos)],
            ..Default::default()
        };
        let _ = ctx.run(input.clone(), |ctx| app.update(ctx, &mut frame));
        app.nav_anim_start = None;
        app.context_target = Some(ContextTarget {
            absolute_path: NodePath::root(),
            display_path: src,
            is_dir: true,
        });
        for pressed in [true, false] {
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run(input, |ctx| app.update(ctx, &mut frame));
        assert!(app.context_target.is_none());
    }

    #[test]
    fn space_opens_dial_and_escape_restores_the_live_chart() {
        use eframe::App;
        let ctx = egui::Context::default();
        let mut app = SpicyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |app: &mut SpicyApp, time: f64, key: Option<egui::Key>| {
            let mut input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 760.),
                )),
                ..Default::default()
            };
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    });
                }
            }
            let out = ctx.run(input, |ctx| app.update(ctx, &mut frame));
            assert!(!ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
        };
        app.start_scan(std::env::current_dir().unwrap().join("src"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(app.state, State::Scanning) {
            assert!(Instant::now() < deadline);
            app.pump_scan_events();
            std::thread::yield_now();
        }
        render(&mut app, 0., None);
        // Entrance and dragging share the live mesh. Check the cache once
        // the last entrance frame has been rendered.
        app.nav_anim_start = None;
        render(&mut app, 0.05, None);
        let mesh = app.sunburst_baked.as_ref().unwrap().wheel.base_mesh.clone();
        assert!(!mesh.indices.is_empty());
        render(&mut app, 0.1, Some(egui::Key::Space));
        assert!(app.dial.visible());
        render(&mut app, 0.6, None);
        render(&mut app, 0.62, Some(egui::Key::Escape));
        render(&mut app, 0.85, None);
        render(&mut app, 0.86, None);
        assert!(!app.dial.visible());
        assert!(Arc::ptr_eq(
            &mesh,
            &app.sunburst_baked.as_ref().unwrap().wheel.base_mesh
        ));
        let center = app.sunburst_baked.as_ref().unwrap().center;
        let mut input = egui::RawInput {
            time: Some(1.),
            events: vec![egui::Event::PointerMoved(center)],
            ..Default::default()
        };
        for pressed in [true, false] {
            input.events.push(egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run(input, |ctx| app.update(ctx, &mut frame));
        assert!(app.dial.visible());
    }

    #[test]
    fn scan_search_and_reuse_mesh_in_headless_frames() {
        use eframe::App;
        let ctx = egui::Context::default();
        let mut app = SpicyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        let render = |app: &mut SpicyApp, frame: &mut eframe::Frame| {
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
        app.nav_anim_start = None;
        render(&mut app, &mut frame);
        let mesh = app.sunburst_baked.as_ref().unwrap().wheel.base_mesh.clone();
        assert!(!mesh.indices.is_empty());
        render(&mut app, &mut frame);
        assert!(Arc::ptr_eq(
            &mesh,
            &app.sunburst_baked.as_ref().unwrap().wheel.base_mesh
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
        let file = app.search_results[0].path.clone();
        let expected_parent = file.pop().unwrap();
        app.dive(file);
        assert_eq!(app.current.steps, expected_parent.steps);
        render(&mut app, &mut frame);
        assert!(app.sunburst_baked.is_some());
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
