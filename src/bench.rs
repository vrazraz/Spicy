//! Optional headless driver. Measure scanning separately from search and layout.
use crate::{
    scan::{self, Mode},
    ui::sunburst,
};
use std::io::Write;
use std::{hint::black_box, path::PathBuf, sync::atomic::AtomicBool, time::Instant};

const USAGE: &str =
    "spaci --bench <auto|walk|mft|compare|refresh|refresh-check|verify|image> <directory, drive root or raw image> [iterations] [new-summary.csv]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Benchmark {
    Single(Option<Mode>),
    Compare,
    Refresh,
    RefreshCheck,
}

impl Benchmark {
    fn use_session(self, run: usize, count: usize) -> bool {
        self == Self::Refresh || (self == Self::RefreshCheck && run < count)
    }
}

fn schedule(kind: Benchmark, n: usize) -> impl Iterator<Item = (usize, Option<Mode>)> {
    (1..=n).flat_map(move |run| {
        let (first, control) = match kind {
            Benchmark::Single(mode) => (mode, None),
            Benchmark::Refresh | Benchmark::RefreshCheck => (Some(Mode::Mft), None),
            Benchmark::Compare if run % 2 == 1 => (Some(Mode::Mft), Some(Mode::Walk)),
            Benchmark::Compare => (Some(Mode::Walk), Some(Mode::Mft)),
        };
        std::iter::once((run, first)).chain(control.map(move |mode| (run, Some(mode))))
    })
}
fn report_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::File::create_new(path)
}
fn parse(kind: &str, repeats: &str) -> Result<(Benchmark, usize), String> {
    let mode = match kind {
        "auto" => Benchmark::Single(Some(Mode::Auto)),
        "walk" => Benchmark::Single(Some(Mode::Walk)),
        "mft" => Benchmark::Single(Some(Mode::Mft)),
        "verify" => Benchmark::Single(Some(Mode::Verify)),
        "image" => Benchmark::Single(None),
        "compare" => Benchmark::Compare,
        "refresh" => Benchmark::Refresh,
        "refresh-check" => Benchmark::RefreshCheck,
        _ => return Err(USAGE.into()),
    };
    let n = repeats.parse::<usize>().map_err(|_| USAGE)?;
    if n == 0 || (mode == Benchmark::RefreshCheck && n < 3) {
        return Err(USAGE.into());
    }
    Ok((mode, n))
}

pub fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(2);
    let kind = args.next().ok_or(USAGE)?;
    let path = PathBuf::from(args.next().ok_or(USAGE)?);
    let n = args.next().unwrap_or_else(|| "1".into());
    let output = args.next().map(PathBuf::from);
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let (mode, n) = parse(&kind.to_string_lossy(), &n.to_string_lossy())?;
    if mode == Benchmark::RefreshCheck && output.is_none() {
        return Err("refresh-check requires a new summary CSV on the scanned drive".into());
    }
    let mut writer: Box<dyn Write> = if let Some(path) = output {
        // Avoid changing the file's size between scans of the same drive.
        Box::new(std::io::BufWriter::new(
            report_file(&path).map_err(|e| e.to_string())?,
        ))
    } else {
        Box::new(std::io::stdout())
    };
    let result = measure(mode, n, path, &mut writer);
    if let Err(e) = &result {
        let _ = writeln!(writer, "# error: {e}");
    }
    writer.flush().map_err(|e| e.to_string())?;
    result
}

#[cfg(windows)]
fn memory() -> Result<String, String> {
    use windows::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the process pseudo-handle is valid and the EX buffer is
    // passed with its full size. Windows fills it synchronously.
    unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            std::ptr::addr_of_mut!(counters).cast(),
            counters.cb,
        )
        .ok()
        .map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "{},{},{},{}",
        counters.WorkingSetSize,
        counters.PeakWorkingSetSize,
        counters.PrivateUsage,
        counters.PeakPagefileUsage
    ))
}

fn measure(kind: Benchmark, n: usize, path: PathBuf, writer: &mut dyn Write) -> Result<(), String> {
    let cancel = AtomicBool::new(false);
    let mut session = scan::Session::default();
    let mut previous = None;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(920.0, 660.0));
    writeln!(
        writer,
        "run,backend,files,folders,logical_bytes,scan_ms,search_ms,layout_ms,working_set_bytes,peak_working_set_bytes,private_bytes,peak_private_bytes"
    )
    .map_err(|e| e.to_string())?;
    for (i, mode) in schedule(kind, n) {
        let start = Instant::now();
        let (tree, backend) = if let Some(mode) = mode {
            let result = scan::run(
                &path,
                mode,
                &cancel,
                kind.use_session(i, n).then_some(&mut session),
                |_, _, _| {},
            )?;
            if let Some(reason) = result.fallback {
                eprintln!("MFT fallback: {reason}")
            }
            (
                result.tree,
                match result.backend {
                    scan::Backend::Mft => "mft",
                    scan::Backend::Walk => "walk",
                    scan::Backend::Usn => "usn",
                    scan::Backend::Unchanged => "unchanged",
                },
            )
        } else {
            let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
            (
                scan::mft::image(&mut f, &cancel, &mut |_, _, _| {})?,
                "image",
            )
        };
        let scan_ms = start.elapsed().as_secs_f64() * 1000.0;
        #[cfg(windows)]
        let memory = memory()?;
        #[cfg(not(windows))]
        let memory = ",,,";
        let root = tree.root();
        if !root.accessible {
            return Err("Scan root is inaccessible".into());
        }
        let t = Instant::now();
        black_box(scan::search::find(&tree, "spaci-no-hit-542ab", &cancel));
        let search_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let data = sunburst::build_sunburst(&tree, scan::ROOT_DIR, None, &Default::default());
        black_box(sunburst::bake(&data, rect));
        let layout_ms = t.elapsed().as_secs_f64() * 1000.0;
        writeln!(
            writer,
            "{i},{backend},{},{},{},{scan_ms:.3},{search_ms:.3},{layout_ms:.3},{memory}",
            root.file_count, root.dir_count, root.size
        )
        .map_err(|e| e.to_string())?;
        if kind == Benchmark::RefreshCheck {
            // Grow only our newly created report after the baseline. Keep it
            // stable through the following updates and the full control scan.
            if i == 1 {
                writer.flush().map_err(|e| e.to_string())?;
            }
            let totals = (root.file_count, root.dir_count, root.size);
            if i == n && previous != Some(totals) {
                return Err(
                    "Refresh and full MFT totals differ. Check for concurrent writes.".into(),
                );
            }
            previous = Some(totals);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn reports_windows_memory_alongside_scan_timings() {
        let mut output = Vec::new();
        measure(
            Benchmark::Single(Some(Mode::Walk)),
            1,
            "src".into(),
            &mut output,
        )
        .unwrap();
        let text = std::str::from_utf8(&output).unwrap();
        let mut rows = text.lines();
        let columns: Vec<_> = rows.next().unwrap().split(',').collect();
        let row: Vec<_> = rows.next().unwrap().split(',').collect();
        assert_eq!(row.len(), columns.len());
        let bytes = |field: &str| {
            let index = columns
                .iter()
                .position(|&column| column == field)
                .expect("missing memory metric");
            row[index].parse::<u64>().unwrap()
        };
        assert!(bytes("working_set_bytes") > 0);
        assert!(bytes("peak_working_set_bytes") >= bytes("working_set_bytes"));
        assert!(bytes("private_bytes") > 0);
        assert!(bytes("peak_private_bytes") >= bytes("private_bytes"));
    }
    #[test]
    fn refresh_check_finishes_with_an_independent_full_scan() {
        let (kind, n) = parse("refresh-check", "5").unwrap();
        assert!(parse("refresh-check", "2").is_err());
        assert_eq!(
            schedule(kind, n)
                .map(|(i, m)| (m, kind.use_session(i, n)))
                .collect::<Vec<_>>(),
            [true, true, true, true, false].map(|reuse| (Some(Mode::Mft), reuse))
        );
    }
    #[test]
    fn refresh_starts_with_a_strict_mft_scan_and_keeps_the_session() {
        let (kind, n) = parse("refresh", "4").unwrap();
        assert_eq!(kind, Benchmark::Refresh);
        assert_eq!(
            schedule(kind, n).collect::<Vec<_>>(),
            (1..=4).map(|i| (i, Some(Mode::Mft))).collect::<Vec<_>>()
        );
    }
    #[test]
    fn comparison_alternates_order_and_never_substitutes_auto_for_mft() {
        let (kind, n) = parse("compare", "3").unwrap();
        let schedule: Vec<_> = schedule(kind, n).collect();
        assert_eq!(
            schedule,
            vec![
                (1, Some(Mode::Mft)),
                (1, Some(Mode::Walk)),
                (2, Some(Mode::Walk)),
                (2, Some(Mode::Mft)),
                (3, Some(Mode::Mft)),
                (3, Some(Mode::Walk)),
            ]
        );
    }
    #[test]
    fn summary_cannot_overwrite_an_existing_report() {
        let path = std::env::temp_dir().join(format!("spaci-{}-summary.csv", std::process::id()));
        std::fs::write(&path, b"old").unwrap();
        let failed = report_file(&path).is_err();
        let content = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(failed);
        assert_eq!(content, b"old");
    }
    #[test]
    fn strict_modes_and_positive_iterations() {
        assert!(parse("unknown", "1").is_err());
        assert!(parse("mft", "0").is_err());
        assert_eq!(
            parse("walk", "3").unwrap(),
            (Benchmark::Single(Some(Mode::Walk)), 3)
        );
        assert_eq!(parse("image", "1").unwrap(), (Benchmark::Single(None), 1));
        assert_eq!(
            schedule(Benchmark::Single(None), 1).collect::<Vec<_>>(),
            vec![(1, None)]
        );
    }
}
