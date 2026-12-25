mod builder;
#[cfg(any(windows, test, feature = "bench"))]
pub(crate) mod mft;
#[cfg(test)]
mod mft_tests;
pub mod names;
pub mod search;
#[cfg(test)]
mod tests;
pub mod tree;
mod walker;

use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
pub use tree::{ChildRef, DirId, FsTree, NodePath, ResolvedNode, ROOT_DIR};

const TINY: u64 = 4096;
type Report<'a> = dyn FnMut(u64, u64, &Path) + 'a;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Walk,
    Mft,
    Usn,
    Unchanged,
}

#[derive(Default)]
pub struct Session {
    #[cfg(windows)]
    snapshot: Option<Box<mft::Snapshot>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Walk,
    Mft,
    Verify,
}

pub struct Outcome {
    pub tree: FsTree,
    pub backend: Backend,
    pub fallback: Option<String>,
}

pub enum ScanEvent {
    Progress {
        files: u64,
        bytes: u64,
        current: String,
    },
    Done(Arc<FsTree>, Backend, Duration, Option<String>, Session),
    Cancelled,
    Error(String),
}

fn drive_letter(path: &Path) -> Option<char> {
    match path.to_str()?.as_bytes() {
        [letter, b':', b'\\' | b'/'] if letter.is_ascii_alphabetic() => {
            Some(letter.to_ascii_uppercase() as char)
        }
        _ => None,
    }
}
fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}

fn within_tolerance(mft: u64, walk: u64) -> bool {
    mft.abs_diff(walk) <= walk / 100
}

pub fn run(
    path: &Path,
    mode: Mode,
    cancel: &AtomicBool,
    session: Option<&mut Session>,
    mut report: impl FnMut(u64, u64, &Path),
) -> Result<Outcome, String> {
    check(cancel)?;
    #[cfg(windows)]
    let session = if matches!(mode, Mode::Walk | Mode::Verify) || drive_letter(path).is_none() {
        if let Some(s) = session {
            s.snapshot = None;
        }
        None
    } else {
        session
    };
    let mut fallback = None;
    if mode != Mode::Walk {
        #[cfg(windows)]
        if let Some(drive) = drive_letter(path) {
            match mft::scan(drive, cancel, &mut report, session) {
                Ok((tree, _)) if mode == Mode::Verify => {
                    check(cancel)?;
                    let reference = walker::scan(path, cancel, &mut report)?;
                    if !reference.root().accessible {
                        return Err("Cannot verify this volume".into());
                    }
                    if within_tolerance(tree.total_size(), reference.total_size()) {
                        return Ok(Outcome {
                            tree,
                            backend: Backend::Mft,
                            fallback: None,
                        });
                    }
                    let reason = format!(
                        "MFT {} B / Win32 {} B (>1%)",
                        tree.total_size(),
                        reference.total_size()
                    );
                    return Ok(Outcome {
                        tree: reference,
                        backend: Backend::Walk,
                        fallback: Some(reason),
                    });
                }
                Ok((tree, backend)) => {
                    return Ok(Outcome {
                        tree,
                        backend,
                        fallback: None,
                    })
                }
                Err(e) if mode == Mode::Mft => return Err(e),
                Err(e) => {
                    check(cancel)?;
                    fallback = Some(e);
                }
            }
        }
        if mode == Mode::Mft {
            return Err("MFT needs a local NTFS drive root such as E:\\".into());
        }
    }
    let tree = walker::scan(path, cancel, &mut report)?;
    check(cancel)?;
    Ok(Outcome {
        tree,
        backend: Backend::Walk,
        fallback,
    })
}

pub fn spawn_scan(
    path: PathBuf,
    tx: crossbeam_channel::Sender<ScanEvent>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
    mode: Mode,
    mut session: Session,
) {
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut last = start;
        let result = run(
            &path,
            mode,
            &cancel,
            Some(&mut session),
            |files, bytes, p| {
                if last.elapsed() >= Duration::from_millis(100) {
                    last = Instant::now();
                    let _ = tx.send(ScanEvent::Progress {
                        files,
                        bytes,
                        current: p.display().to_string(),
                    });
                    ctx.request_repaint();
                }
            },
        );
        let event = if cancel.load(Ordering::Relaxed) {
            ScanEvent::Cancelled
        } else {
            match result {
                Ok(out) => ScanEvent::Done(
                    Arc::new(out.tree),
                    out.backend,
                    start.elapsed(),
                    out.fallback,
                    session,
                ),
                Err(e) => ScanEvent::Error(e),
            }
        };
        let _ = tx.send(event);
        ctx.request_repaint();
    });
}
