use super::{builder::Builder, *};
use std::sync::atomic::AtomicU32;

/// A single packed string per directory instead of a heap allocation per file.
/// Tiny files never need a decoded name.
#[derive(Default)]
struct Batch {
    names: String,
    files: Vec<(u32, u64)>,
    folders: Vec<String>,
    tiny: u32,
    bytes: u64,
}
struct Listing {
    path: PathBuf,
    id: DirId,
    first: DirId,
    batch: Option<Batch>,
}

pub(super) fn scan(
    root: &Path,
    cancel: &AtomicBool,
    report: &mut Report<'_>,
) -> Result<FsTree, String> {
    let absolute = std::path::absolute(root).map_err(|e| e.to_string())?;
    let root = absolute.as_path();
    let mut builder = Builder::new(root.display().to_string());
    let next = AtomicU32::new(1);
    let (tx, rx) = crossbeam_channel::bounded(2 * rayon::current_num_threads());
    // Keep the receiver outside the Rayon pool, even when limited to one worker.
    std::thread::scope(|threads| -> Result<(), String> {
        threads.spawn(move || {
            rayon::scope(|scope| visit(scope, root.to_owned(), ROOT_DIR, &next, cancel, &tx));
        });
        for result in rx {
            check(cancel)?;
            let Listing {
                path,
                id,
                first,
                batch,
            } = result?;
            let Some(batch) = batch else {
                builder.inaccessible(id);
                continue;
            };
            for (i, name) in batch.folders.iter().enumerate() {
                builder.directory(first + i as u32, id, name, true)?;
            }
            builder.tiny(id, batch.tiny, batch.bytes)?;
            let mut start = 0;
            for (i, (end, size)) in batch.files.into_iter().enumerate() {
                if i % 4096 == 0 {
                    check(cancel)?
                }
                builder.file(id, &batch.names[start..end as usize], size)?;
                start = end as usize;
            }
            report(builder.files, builder.bytes, &path);
        }
        Ok(())
    })?;
    builder.finish(cancel)
}

fn visit<'a>(
    scope: &rayon::Scope<'a>,
    path: PathBuf,
    id: DirId,
    next: &'a AtomicU32,
    cancel: &'a AtomicBool,
    tx: &'a crossbeam_channel::Sender<Result<Listing, String>>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let batch = match list_dir(&path, cancel) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            let _ = tx.send(Err(e.to_string()));
            return;
        }
        Err(_) => None,
    };
    let mut first = 0;
    let mut jobs = Vec::new();
    if let Some(b) = &batch {
        if !b.folders.is_empty() {
            let count = b.folders.len() as u32;
            let Ok(start) = next.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(count)
            }) else {
                let _ = tx.send(Err("Too many folders".into()));
                return;
            };
            first = start;
            jobs = b.folders.iter().map(|s| path.join(s)).collect();
        }
    }
    if tx
        .send(Ok(Listing {
            path,
            id,
            first,
            batch,
        }))
        .is_err()
    {
        return;
    }
    for (i, sub) in jobs.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        scope.spawn(move |s| visit(s, sub, first + i as u32, next, cancel, tx));
    }
}

#[cfg(windows)]
fn list_dir(path: &Path, cancel: &AtomicBool) -> std::io::Result<Batch> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE},
            Storage::FileSystem::*,
        },
    };
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) {
            unsafe {
                let _ = FindClose(self.0);
            }
        }
    }
    let mut data = WIN32_FIND_DATAW::default();
    let mut pattern = Vec::with_capacity(path.as_os_str().len() + 8);
    let mut units = path.as_os_str().encode_wide();
    let mut prefix = units.clone().take(4);
    if !prefix.clone().eq(r"\\?\".encode_utf16()) {
        if prefix.by_ref().take(2).eq(r"\\".encode_utf16()) {
            pattern.extend(r"\\?\UNC\".encode_utf16());
            units.next();
            units.next();
        } else {
            pattern.extend(r"\\?\".encode_utf16());
        }
    }
    pattern.extend(units);
    if !pattern.ends_with(&[92]) {
        pattern.push(92)
    }
    pattern.extend([42, 0]);
    let mut batch = Batch::default();
    // SAFETY: the NUL-terminated pattern and output struct outlive this query.
    let query = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_FLAGS(0),
        )
    };
    let handle = match query {
        Ok(h) => Search(h),
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(batch),
        Err(e) => return Err(e.into()),
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
            let dir = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            let size = ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64;
            if !dir && size < TINY {
                batch.tiny += 1;
                batch.bytes += size;
            } else {
                let buf = &data.cFileName;
                let name = &buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())];
                if dir {
                    if name != [46] && name != [46, 46] {
                        batch.folders.push(String::from_utf16_lossy(name))
                    }
                } else {
                    batch.names.extend(
                        char::decode_utf16(name.iter().copied())
                            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                    );
                    let end = u32::try_from(batch.names.len())
                        .map_err(|_| std::io::ErrorKind::InvalidData)?;
                    batch.files.push((end, size));
                }
            }
        }
        if let Err(e) = unsafe { FindNextFileW(handle.0, &mut data) } {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            ));
        }
    }
    Ok(batch)
}

#[cfg(not(windows))]
fn list_dir(path: &Path, cancel: &AtomicBool) -> std::io::Result<Batch> {
    let mut b = Batch::default();
    for entry in std::fs::read_dir(path)? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            b.folders
                .push(entry.file_name().to_string_lossy().into_owned())
        } else if kind.is_file() {
            let size = entry.metadata()?.len();
            if size < TINY {
                b.tiny += 1;
                b.bytes += size
            } else {
                b.names.push_str(&entry.file_name().to_string_lossy());
                b.files.push((b.names.len() as u32, size))
            }
        }
    }
    Ok(b)
}
