use super::*;
use std::sync::atomic::AtomicBool;

#[test]
fn a_deleted_small_segment_is_not_counted_in_other() {
    use crate::ui::sunburst::{build_sunburst, SegmentKind};
    let mut b = builder::Builder::new("root".into());
    b.file(0, "huge", 1_000_000).unwrap();
    b.file(0, "included", 6000).unwrap();
    b.file(0, "removed", 5000).unwrap();
    let mut tree = b.finish(&AtomicBool::new(false)).unwrap();
    tree.remove(&NodePath::from_raw_steps(vec![2])).unwrap();
    let data = build_sunburst(&tree, 0, None);
    assert!(matches!(
        data.segments.last().unwrap().kind,
        SegmentKind::Aggregate {
            count: 1,
            size: 6000
        }
    ));
}

#[test]
fn comparison_rejects_an_error_over_one_percent() {
    assert!(within_tolerance(101, 100));
    assert!(!within_tolerance(98, 100));
    assert!(!within_tolerance(1, 0));
    assert!(within_tolerance(0, 0));
    assert!(within_tolerance(u64::MAX, u64::MAX - 1));
}

#[test]
fn no_terminal_progress_delay_or_late_events() {
    let (tx, rx) = crossbeam_channel::unbounded();
    spawn_scan(
        std::env::current_dir().unwrap().join("src"),
        tx,
        Arc::new(AtomicBool::new(false)),
        egui::Context::default(),
        Mode::Auto,
        Session::default(),
    );
    loop {
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            ScanEvent::Progress { .. } => continue,
            ScanEvent::Done(tree, Backend::Walk, _, None, _) => {
                assert!(tree.root().file_count >= 5);
                assert!(matches!(
                    rx.recv_timeout(Duration::from_secs(1)),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected)
                ));
                break;
            }
            _ => panic!("expected folder scan"),
        }
    }
}

#[test]
fn after_removal_search_skips_the_hole_and_keeps_valid_paths() {
    let mut b = builder::Builder::new("root".into());
    for i in 0..510 {
        b.file(0, &format!("hit-{i}"), 10000 - i).unwrap();
    }
    let mut tree = b.finish(&AtomicBool::new(false)).unwrap();
    tree.remove(&NodePath::from_raw_steps(vec![0])).unwrap();
    let hits = search::find(&tree, "HIT", &AtomicBool::new(false));
    assert_eq!(hits.len(), 500);
    assert_eq!(hits[0].path.steps, vec![1]);
    assert_eq!(hits.last().unwrap().name, "hit-500");
}

fn scan(path: &Path, mode: Mode) -> Result<Outcome, String> {
    run(path, mode, &AtomicBool::new(false), None, |_, _, _| {})
}

#[test]
fn drive_roots_only() {
    assert_eq!(drive_letter(Path::new("e:\\")), Some('E'));
    for p in [
        "C:",
        "C:\\work",
        "C:\\..",
        r"\\server\share",
        r"\\.\C:",
        r"C:\sub\..\",
    ] {
        assert_eq!(drive_letter(Path::new(p)), None);
    }
}

#[test]
fn auto_uses_walk_for_folders_and_respects_cancel() {
    let path = std::env::current_dir().unwrap().join("src");
    let result = scan(&path, Mode::Auto).unwrap();
    assert_eq!(result.backend, Backend::Walk);
    assert!(result.tree.root().file_count > 5);
    assert_eq!(result.tree.name(result.tree.root().name), "src");
    assert_eq!(result.tree.display_root, path.display().to_string());
    assert!(scan(&path, Mode::Mft).is_err());
    assert!(run(
        &path,
        Mode::Auto,
        &AtomicBool::new(true),
        None,
        |_, _, _| panic!("unexpected progress")
    )
    .is_err());
}

#[test]
fn walker_merges_dirs_files_and_tiny_in_descending_order() {
    let path = std::env::temp_dir().join(format!(
        "spicy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let sub = path.join("папка");
    std::fs::create_dir_all(&sub).unwrap();
    for (file, n) in [
        (path.join("empty"), 0),
        (path.join("a"), 4095),
        (path.join("b"), 4096),
        (sub.join("c"), 5000),
        (path.join("d"), 7000),
    ] {
        std::fs::write(file, vec![1; n]).unwrap();
    }
    let result = scan(&path, Mode::Walk);
    std::fs::remove_dir_all(&path).unwrap();
    let tree = result.unwrap().tree;
    let d = tree.root();
    assert_eq!(
        (d.file_count, d.dir_count, d.size, d.tiny_files_count),
        (5, 1, 20191, 2)
    );
    assert_eq!(
        tree.children_of(d)
            .iter()
            .map(|c| tree.child_size(c))
            .collect::<Vec<_>>(),
        [7000, 5000, 4096]
    );
    assert_eq!(
        NodePath::from_raw_steps(vec![1, 0]).full_path(&tree),
        sub.join("c")
    );
}

#[test]
fn missing_directory_is_inaccessible() {
    let tree = scan(
        &std::env::temp_dir().join("spicy-unavailable-path-432f777b"),
        Mode::Auto,
    )
    .unwrap()
    .tree;
    assert!(!tree.root().accessible);
    assert_eq!(tree.total_size(), 0);
}

#[test]
fn empty_folder_is_accessible() {
    let path = std::env::temp_dir().join(format!("spicy-{}-empty", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let result = scan(&path, Mode::Auto);
    std::fs::remove_dir(&path).unwrap();
    let tree = result.unwrap().tree;
    assert!(tree.root().accessible);
    assert_eq!(tree.root().file_count, 0);
    assert_eq!(tree.root().size, 0);
}

#[test]
fn builder_handles_unordered_parents_and_rejects_reachable_cycles() {
    let mut b = builder::Builder::new("C:\\".into());
    b.directory(1, 2, "inner", true).unwrap();
    b.file(1, "test.txt", 6000).unwrap();
    b.directory(2, 0, "outer", true).unwrap();
    let tree = b.finish(&AtomicBool::new(false)).unwrap();
    assert_eq!((tree.root().size, tree.root().dir_count), (6000, 2));
    assert_eq!(
        NodePath::from_raw_steps(vec![0, 0, 0]).full_path(&tree),
        Path::new(r"C:\outer\inner\test.txt")
    );
    let mut b = builder::Builder::new("C:\\".into());
    assert!(b.directory(0, 1, "cycle", true).is_err());
}

#[test]
fn search_scope_is_applied_before_the_limit_and_keeps_nested_hits() {
    let cancel = AtomicBool::new(false);
    let mut b = builder::Builder::new("C:\\".into());
    b.directory(1, 0, "Data", true).unwrap();
    b.directory(2, 1, "Data Folder", true).unwrap();
    for i in 0..search::LIMIT {
        b.file(1, &format!("data{i}.txt"), 16000).unwrap();
    }
    b.file(2, "data.txt", 5000).unwrap();
    let tree = b.finish(&cancel).unwrap();
    let dirs = search::find_in(&tree, "Data", &cancel, search::Scope::Folders);
    assert_eq!(dirs.len(), 2);
    assert_eq!(
        dirs[1].path.full_path(&tree),
        Path::new(r"C:\Data\Data Folder")
    );
    let files = search::find_in(&tree, "Data", &cancel, search::Scope::Files);
    assert_eq!(files.len(), search::LIMIT);
    assert!(files.iter().all(|hit| !hit.is_dir));
}

#[test]
fn name_that_does_not_match_is_not_in_results() {
    let mut b = builder::Builder::new("C:\\".into());
    b.directory(1, 0, "Папка", true).unwrap();
    b.file(1, "Данные.TXT", 6000).unwrap();
    b.file(1, "Other.log", 5000).unwrap();
    let tree = b.finish(&AtomicBool::new(false)).unwrap();
    let hits = search::find(&tree, "ДАННЫЕ", &AtomicBool::new(false));
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].path.full_path(&tree),
        Path::new(r"C:\Папка\Данные.TXT")
    );
    assert!(search::find(&tree, "other", &AtomicBool::new(true)).is_empty());
}
