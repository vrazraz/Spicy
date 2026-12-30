use super::dial::radial::{available_radius, Slice, Wheel, HOVER_GAIN};
use crate::i18n::{format_size, format_size_pair, t};
use crate::scan::{ChildRef, DirId, FsTree, NodePath};
use egui::{Color32, Pos2, Rect, Response, Sense, Ui, Vec2};
use std::f32::consts::TAU;

const MAX_RINGS: usize = 10;
const MIN_VISIBLE_FRACTION: f32 = 0.01; // 1% rule
const MIN_DRAW_SWEEP: f32 = 0.0015;
const RING_THICKNESS_RATIO: f32 = 0.86;
const FREE_SPACE_COLOR: Color32 = Color32::from_rgb(90, 96, 104);

#[derive(Clone, Debug)]
pub enum SegmentKind {
    Regular,
    Aggregate { count: usize, size: u64 },
    FreeSpace { size: u64 },
}

#[derive(Clone, Debug)]
pub struct SegmentMeta {
    pub path: NodePath,
    pub level: usize,
    pub start: f32,
    pub end: f32,
    pub color: Color32,
    pub kind: SegmentKind,
}

#[derive(Clone, Debug)]
pub struct SunburstData {
    pub segments: Vec<SegmentMeta>,
    pub root_name: String,
    pub root_size: u64,
}

#[derive(Clone, Debug)]
pub struct HoverInfo {
    pub path: NodePath,
    pub kind: SegmentKind,
}

pub struct SunburstResponse {
    pub response: Response,
    pub focus_clicked: bool,
    pub hovered: Option<HoverInfo>,
    pub clicked: Option<HoverInfo>,
    pub right_clicked: Option<HoverInfo>,
}

pub fn build_sunburst(tree: &FsTree, view_dir: DirId, free_bytes: Option<u64>) -> SunburstData {
    let mut segs = Vec::new();
    let dir = &tree.dirs[view_dir as usize];
    let root_name = tree.name(dir.name).to_string();
    let root_size = dir.size;

    if root_size > 0 || free_bytes.is_some_and(|n| n > 0) {
        let (children_end, free_used): (f32, Option<u64>) = match free_bytes {
            Some(free) if free > 0 => {
                let total = (root_size as f64) + (free as f64);
                if total > 0.0 {
                    let frac = (root_size as f64 / total) as f32;
                    (TAU * frac.clamp(0.0, 1.0), Some(free))
                } else {
                    (TAU, None)
                }
            }
            _ => (TAU, None),
        };
        build_segments(
            tree,
            view_dir,
            NodePath::root(),
            1,
            0.0..children_end,
            &mut segs,
        );
        if let Some(free) = free_used {
            if children_end < TAU - MIN_DRAW_SWEEP {
                segs.push(SegmentMeta {
                    path: NodePath::root(),
                    level: 1,
                    start: children_end,
                    end: TAU,
                    color: FREE_SPACE_COLOR,
                    kind: SegmentKind::FreeSpace { size: free },
                });
            }
        }
    }
    SunburstData {
        segments: segs,
        root_name,
        root_size,
    }
}

pub struct BakedSunburst {
    pub(super) wheel: Wheel,
    rect_size: Vec2,
    pub center: Pos2,
}

// Only recolor on a completed review or reset. Keep the camera, active
// animation and picking geometry intact, including after a window resize.
pub(super) fn highlight(
    data: &mut SunburstData,
    baked: Option<&mut BakedSunburst>,
    marked: &[bool],
) {
    for (i, segment) in data.segments.iter_mut().enumerate() {
        if matches!(segment.kind, SegmentKind::Regular) {
            segment.color = match marked.get(i) {
                None => color_for(&segment.path),
                Some(true) => Color32::from_rgb(0, 236, 128),
                Some(false) => Color32::from_rgb(110, 121, 142),
            };
        } else if matches!(segment.kind, SegmentKind::Aggregate { .. })
            && !segment.path.steps.is_empty()
        {
            segment.color = if marked.is_empty() {
                color_for(&segment.path).lerp_to_gamma(Color32::from_gray(196), 0.48)
            } else {
                Color32::from_gray(150)
            };
        }
    }
    if let Some(baked) = baked {
        baked.wheel.recolor(data.segments.iter().map(|s| s.color));
    }
}

struct LevelRadii {
    r0: f32,
    r1: f32,
}

fn compute_layout(rect: Rect, depth: usize) -> (Pos2, f32, Vec<LevelRadii>) {
    let depth = depth.clamp(1, MAX_RINGS);
    let sum = (1. - RING_THICKNESS_RATIO.powi(depth as i32)) / (1. - RING_THICKNESS_RATIO);
    // The first level is the widest and occupies at most 67% / sum.
    let radius = available_radius(rect).max(22.) / (1. + HOVER_GAIN * 0.67 / sum);
    let inner = (radius * 0.33).max(53.).min(radius * 0.47);
    let mut width = (radius - inner) / sum;
    let mut r = inner;
    let levels = (0..depth)
        .map(|_| {
            let gap = (radius * (3.2 / 285.)).min(width * 0.21);
            let band = LevelRadii {
                r0: r,
                r1: r + width - gap,
            };
            r += width;
            width *= RING_THICKNESS_RATIO;
            band
        })
        .collect();
    (rect.center(), inner, levels)
}

pub fn bake(data: &SunburstData, rect: Rect) -> BakedSunburst {
    let depth = data.segments.iter().map(|s| s.level).max().unwrap_or(1);
    let (center, inner_r, levels) = compute_layout(rect, depth);
    let wheel = Wheel::new(
        center,
        levels.last().unwrap().r1,
        inner_r * 0.976,
        data.segments.iter().map(|seg| {
            let band = &levels[seg.level - 1];
            (
                Slice {
                    start: seg.start - TAU * 0.25,
                    end: seg.end - TAU * 0.25,
                    inner: band.r0,
                    outer: band.r1,
                },
                seg.color,
                seg.level - 1,
            )
        }),
    );
    BakedSunburst {
        wheel,
        center,
        rect_size: rect.size(),
    }
}

// Use the full width now that the controls sit in the bottom corner. On
// narrow windows the nearest corner limits how far the outer rim may grow.
fn chart_bounds(rect: Rect, controls: Rect) -> Rect {
    let diameter = rect
        .width()
        .min(rect.height())
        .min(2. * controls.distance_to_pos(rect.center()));
    Rect::from_center_size(rect.center(), Vec2::splat(diameter))
}

pub fn show(
    ui: &mut Ui,
    controls: Rect,
    data: &SunburstData,
    baked: &mut Option<BakedSunburst>,
    scan_total: Option<u64>,
    transition_progress: Option<f32>,
    describe: impl Fn(&NodePath) -> (String, u64),
) -> SunburstResponse {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let bounds = chart_bounds(rect, controls);
    let dark = ui.visuals().dark_mode;
    let now = ui.input(|i| i.time);
    if baked.as_ref().is_none_or(|b| {
        (b.rect_size - bounds.size()).length_sq() > 0.25 || b.center != bounds.center()
    }) {
        let mut next = bake(data, bounds);
        if let Some(previous) = baked.as_ref() {
            next.wheel.keep_orientation(&previous.wheel);
        }
        *baked = Some(next);
    }
    let b = baked.as_mut().unwrap();
    let point = response.hover_pos();
    let hovered_idx = b.wheel.show(
        &p,
        &response,
        transition_progress.unwrap_or(1.),
        false,
        dark,
    );
    let hub = !response.dragged() && point.is_some_and(|v| b.wheel.over_hub(v));
    if hub {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    b.wheel.hub(&p, hub, now, dark, |idx| {
        let Some(idx) = idx else {
            let size = if let Some(total) = scan_total {
                let (a, b) = format_size_pair(data.root_size, total);
                format!("{a} / {b}")
            } else {
                format_size(data.root_size)
            };
            return [
                egui_phosphor::regular::HARD_DRIVES.into(),
                short_name(&data.root_name),
                size,
            ];
        };
        let seg = &data.segments[idx];
        let (name, size) = match seg.kind {
            SegmentKind::Regular => describe(&seg.path),
            SegmentKind::Aggregate { size, .. } => (t("label.other").into(), size),
            SegmentKind::FreeSpace { size } => (t("label.free_space").into(), size),
        };
        // Percentages always use the original angles, even while magnified.
        [
            short_name(&name),
            format_size(size),
            format!("{:.1} %", 100. * (seg.end - seg.start) / TAU),
        ]
    });
    b.wheel.cursor(&p, point);
    let hovered = hovered_idx.map(|i| {
        let s = &data.segments[i];
        HoverInfo {
            path: s.path.clone(),
            kind: s.kind.clone(),
        }
    });
    SunburstResponse {
        focus_clicked: hub && response.clicked(),
        clicked: if response.clicked() {
            hovered.clone()
        } else {
            None
        },
        right_clicked: if response.secondary_clicked() {
            hovered.clone()
        } else {
            None
        },
        response,
        hovered,
    }
}

fn short_name(name: &str) -> String {
    if name.chars().count() <= 16 {
        return name.into();
    }
    let head: String = name.chars().take(9).collect();
    let tail: String = name
        .chars()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

fn build_segments(
    tree: &FsTree,
    dir_id: DirId,
    path: NodePath,
    level: usize,
    interval: std::ops::Range<f32>,
    out: &mut Vec<SegmentMeta>,
) {
    let std::ops::Range { start, end } = interval;
    if level > MAX_RINGS {
        return;
    }
    let dir = &tree.dirs[dir_id as usize];
    if dir.size == 0 {
        return;
    }
    let children = tree.children_of(dir);
    let total = dir.size;
    let arc = end - start;
    if arc <= 0.0 {
        return;
    }

    let min_arc = TAU * MIN_VISIBLE_FRACTION;
    let mut big_prefix: u64 = 0;
    // Seed the aggregate with tiny files merged at scan time.
    let mut small_total = dir.tiny_files_size;
    let mut small_count: usize = dir.tiny_files_count as usize;

    for (i, child) in children.iter().enumerate() {
        let child_size = tree.child_size(child);
        let share = child_size as f64 / total as f64;
        let child_sweep = arc * share as f32;
        if child_sweep < min_arc {
            if dir.changed {
                // Removing a subtree may shrink an earlier segment below the
                // cutoff without changing the indices of its larger siblings.
                if !matches!(child, ChildRef::File(u32::MAX)) {
                    small_total = small_total.saturating_add(child_size);
                    small_count += 1;
                }
                continue;
            }
            // Children are sorted. The remainder cannot yield a visible segment.
            small_total = total.saturating_sub(big_prefix);
            small_count += children.len() - i;
            break;
        }

        let share_before = big_prefix as f64 / total as f64;
        big_prefix = big_prefix.saturating_add(child_size);
        let share_after = big_prefix as f64 / total as f64;

        let seg_start = start + arc * share_before as f32;
        let seg_end = start + arc * share_after as f32;

        let child_path = path.push(i as u32);
        out.push(SegmentMeta {
            path: child_path.clone(),
            level,
            start: seg_start,
            end: seg_end,
            color: color_for(&child_path),
            kind: SegmentKind::Regular,
        });

        if let ChildRef::Subdir(sub_id) = *child {
            build_segments(tree, sub_id, child_path, level + 1, seg_start..seg_end, out);
        }
    }

    if small_count > 0 && small_total > 0 {
        let share = small_total as f64 / total as f64;
        let sweep = arc * share as f32;
        if sweep >= MIN_DRAW_SWEEP {
            let big_share = big_prefix as f64 / total as f64;
            let seg_start = start + arc * big_share as f32;
            let seg_end = end;
            out.push(SegmentMeta {
                path: path.clone(),
                level,
                start: seg_start,
                end: seg_end,
                color: if path.steps.is_empty() {
                    Color32::from_gray(150)
                } else {
                    color_for(&path).lerp_to_gamma(Color32::from_gray(196), 0.48)
                },
                kind: SegmentKind::Aggregate {
                    count: small_count,
                    size: small_total,
                },
            });
        }
    }
}

fn color_for(path: &NodePath) -> Color32 {
    // Preserve a folder's hue through all its descendants. The nine anchors
    // follow the landing page; spread smaller siblings between those hues.
    const HUES: [f32; 9] = [12., 36., 92., 166., 218., 251., 274., 309., 337.];
    let Some((&root, steps)) = path.steps.split_first() else {
        return FREE_SPACE_COLOR;
    };
    let mut hue = HUES[root as usize % HUES.len()] + 13. * (root / 9) as f32;
    if steps.is_empty() {
        let luminance = match root {
            2 => 0.47,
            3 => 0.40,
            _ => 0.55,
        };
        return hsl_to_color32((hue / 360.).fract(), 0.94, luminance);
    }
    let mut hash = root.wrapping_mul(0x9e3779b9);
    for &step in steps {
        hash = (hash ^ step)
            .wrapping_mul(0x85ebca6b)
            .wrapping_add(0xc2b2ae35);
        hue += ((hash >> 24) as f32 / 255. - 0.5) * 18.;
    }
    let hue = hue.rem_euclid(360.);
    let light =
        0.54 + 0.035 * steps.len().min(6) as f32 + ((hash & 255) as f32 / 255. - 0.5) * 0.12
            - if (135.0..185.).contains(&hue) {
                0.10
            } else {
                0.
            };
    hsl_to_color32(
        hue / 360.,
        0.78 + 0.2 * ((hash >> 8) & 255) as f32 / 255.,
        light,
    )
}

fn hsl_to_color32(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h6 = h * 6.0;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let (r, g, b) = if h6 < 1.0 {
        (c, x, 0.0)
    } else if h6 < 2.0 {
        (x, c, 0.0)
    } else if h6 < 3.0 {
        (0.0, c, x)
    } else if h6 < 4.0 {
        (0.0, x, c)
    } else if h6 < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c * 0.5;
    let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(to(r), to(g), to(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_a_review_restores_nested_colors_and_preserves_free_space() {
        let mut tree = FsTree {
            display_root: "C:\\".into(),
            dirs: vec![],
            files: vec![],
            names: Default::default(),
            children: vec![],
        };
        let dir = tree.names.intern("Example");
        let file = tree.names.intern("data_0");
        tree.dirs.push(crate::scan::tree::FlatDir {
            name: dir,
            size: 100_000,
            children_end: 1,
            ..Default::default()
        });
        tree.dirs.push(crate::scan::tree::FlatDir {
            name: dir,
            size: 100_000,
            children_start: 1,
            children_end: 2,
            ..Default::default()
        });
        tree.files
            .push(crate::scan::tree::FlatFile::new(file, 100_000));
        tree.children
            .extend([ChildRef::Subdir(1), ChildRef::File(0)]);
        let mut data = build_sunburst(&tree, 0, Some(50_000));
        let colors =
            |data: &SunburstData| data.segments.iter().map(|s| s.color).collect::<Vec<_>>();
        let original = colors(&data);
        assert_eq!(original.len(), 3);
        let mut baked = bake(&data, Rect::from_min_size(Pos2::ZERO, Vec2::splat(500.)));
        highlight(&mut data, Some(&mut baked), &[false, true, false]);
        assert_eq!(data.segments[1].color, Color32::from_rgb(0, 236, 128));
        assert_eq!(data.segments[2].color, FREE_SPACE_COLOR);
        highlight(&mut data, Some(&mut baked), &[]);
        assert_eq!(colors(&data), original);
    }

    #[test]
    fn chart_hub_fits_above_an_expanded_search_panel() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(305., 125.));
        let (_, hub, levels) = compute_layout(rect, MAX_RINGS);
        assert!(hub > 0. && hub < levels.last().unwrap().r1);
        assert_eq!(hub, levels[0].r0);
    }

    #[test]
    fn expanding_the_outermost_band_keeps_the_floating_tools_clear() {
        for size in [
            Vec2::new(760., 1260.),
            Vec2::new(1360., 720.),
            Vec2::new(750., 440.),
        ] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let controls = Rect::from_min_max(rect.max - Vec2::new(315., 58.), rect.max);
            let bounds = chart_bounds(rect, controls);
            for depth in 1..=MAX_RINGS {
                let (center, _, levels) = compute_layout(bounds, depth);
                assert_eq!(center, rect.center());
                for level in levels {
                    let rim = level.r1 + HOVER_GAIN * (level.r1 - level.r0) + 16.;
                    assert!(rim <= controls.distance_to_pos(center));
                    assert!(center.x + rim <= rect.right());
                    assert!(center.y + rim <= rect.bottom());
                }
            }
        }
    }

    #[test]
    fn color_for_is_deterministic() {
        let p = NodePath {
            steps: vec![1, 2, 3],
        };
        assert_eq!(color_for(&p), color_for(&p));
    }

    #[test]
    fn color_for_differs_by_path() {
        let p1 = NodePath { steps: vec![1] };
        let p2 = NodePath { steps: vec![2] };
        assert_ne!(color_for(&p1), color_for(&p2));
    }
}
