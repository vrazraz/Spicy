//! Keep one bounded index in memory. An invalid checkpoint or any uncertainty
//! about the changed batches discards the index and retries the full scan.
use super::cache::Cache;
use super::*;
use std::{collections::BTreeSet, fs::File};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    Storage::FileSystem::*,
    System::Threading::WaitForSingleObject,
};

struct Watch(HANDLE);

// SAFETY: a change notification handle has no thread affinity. Its sole
// owner moves with the session, and only polls it or closes it on drop.
unsafe impl Send for Watch {}
impl Watch {
    fn new(root: &str) -> Option<Self> {
        let wide: Vec<_> = root.encode_utf16().chain([0]).collect();
        let mask = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        // SAFETY: the path is null terminated and lives for the entire call.
        unsafe {
            FindFirstChangeNotificationW(windows::core::PCWSTR(wide.as_ptr()), true, mask)
                .ok()
                .map(Self)
        }
    }
    fn quiet(&self) -> bool {
        // SAFETY: this handle remains open until the owner is dropped.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: this is the unique handle returned by FindFirstChangeNotificationW.
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

enum Checkpoint {
    Journal(journal::Cursor, Option<Watch>),
    Notifications(Watch),
}
impl Checkpoint {
    fn new(file: &File, root: &str) -> Option<Self> {
        let watch = Watch::new(root);
        match journal::query(file) {
            Some(cursor) => Some(Self::Journal(cursor, watch)),
            None => watch.map(Self::Notifications),
        }
    }

    fn dirty(&self, file: &File, cancel: &AtomicBool) -> Result<(Backend, BTreeSet<u64>), String> {
        match self {
            Self::Journal(start, watch) => {
                let end = journal::query(file).ok_or(BAD)?;
                let dirty = journal::changes(file, *start, end, cancel)?;
                // A write to an already open file can be coalesced. If Windows
                // signalled a change and USN has no record, do a full read.
                if dirty.is_empty() && watch.as_ref().is_some_and(|w| !w.quiet()) {
                    return Err(BAD.into());
                }
                Ok((Backend::Usn, dirty))
            }
            Self::Notifications(w) if w.quiet() => Ok((Backend::Unchanged, BTreeSet::new())),
            _ => Err(BAD.into()),
        }
    }
}

#[derive(PartialEq)]
struct Volume {
    drive: char,
    serial: i64,
    length: u64,
    record: usize,
}

pub(in crate::scan) struct Snapshot {
    volume: Volume,
    checkpoint: Checkpoint,
    cache: Cache,
}

impl Snapshot {
    fn update(
        &mut self,
        file: &mut File,
        layout: &Layout,
        root: &str,
        cancel: &AtomicBool,
    ) -> Result<(FsTree, Backend), String> {
        // Keep the original checkpoint. Windows may coalesce repeated changes
        // to an open file until close, so replay every touched batch again.
        let (backend, dirty) = self.checkpoint.dirty(file, cancel)?;
        let index = rebuild(file, layout, root.into(), &mut self.cache, dirty, cancel)?;
        let tree = index.finish(cancel, |id| file_size_by_id(file, id))?;
        Ok((tree, backend))
    }
}

pub(super) fn rebuild<R: Read + Seek>(
    source: &mut R,
    layout: &Layout,
    root: String,
    cache: &mut Cache,
    dirty: BTreeSet<u64>,
    cancel: &AtomicBool,
) -> Result<Index, String> {
    if !dirty.is_empty() {
        let mut bytes: usize = cache.batches.values().map(Stored::memory).sum();
        let size = BATCH * layout.record;
        let mut buf = Buffer::new(size);
        for base in dirty {
            check(cancel)?;
            let at = base.checked_mul(layout.record as u64).ok_or(BAD)?;
            if at >= layout.length || !base.is_multiple_of(BATCH as u64) {
                return Err(BAD.into());
            }
            // A changed attribute list might have moved data to another
            // record for which the journal has no independent change entry.
            if let Some(old) = cache.batches.get(&base) {
                if !old.pieces().is_empty() {
                    return Err(BAD.into());
                }
                bytes -= old.memory();
            }
            let data = buf.data((layout.length - at).min(size as u64) as usize);
            layout.read(source, at, data)?;
            let batch = Stored::Changed(decode(base, layout.record, data)?);
            bytes += batch.memory();
            if !batch.pieces().is_empty() || bytes > CACHE_LIMIT {
                return Err(BAD.into());
            }
            cache.batches.insert(base, batch);
        }
    }
    let mut index = Index::new(root, layout, false, Some(cache.names.clone()));
    for batch in cache.batches.values() {
        check(cancel)?;
        index.replay(batch)?;
    }
    Ok(index)
}

pub(in crate::scan) fn scan(
    drive: char,
    cancel: &AtomicBool,
    report: &mut Report<'_>,
    mut session: Option<&mut Session>,
) -> Result<(FsTree, Backend), String> {
    let previous = session.as_mut().and_then(|s| s.snapshot.take());
    let root = format!("{drive}:\\");
    let (mut file, g, serial) = volume::open(drive)?;
    // Start watching before loading the run list and allocation bitmap.
    // Up to 8 KiB per record keeps 256-record batches aligned with bitmap windows.
    let checkpoint = if session.is_some() && g.record <= 8192 {
        Checkpoint::new(&file, &root)
    } else {
        None
    };
    let layout = Layout::load(&mut file, &g)?;
    let volume = Volume {
        drive,
        serial,
        length: layout.length,
        record: layout.record,
    };
    if let Some(mut old) = previous.filter(|s| s.volume == volume) {
        if let Ok(result) = old.update(&mut file, &layout, &root, cancel) {
            if let Some(s) = session {
                s.snapshot = Some(old);
            }
            return Ok(result);
        }
        check(cancel)?;
    }
    let mut index = layout.checked(
        &mut file,
        cancel,
        |file, plan| {
            stream(
                file,
                plan,
                root.clone(),
                cancel,
                report,
                checkpoint.is_some(),
            )
        },
        volume::bitmap::last_in_use,
    )?;
    let cached = index.retained.take();
    let mut tree = index.finish(cancel, |id| file_size_by_id(&file, id))?;
    if let (Some(s), Some(checkpoint), Some(batches)) = (session, checkpoint, cached) {
        s.snapshot = Some(Box::new(Snapshot {
            volume,
            checkpoint,
            cache: Cache {
                names: tree.names.share(),
                batches,
            },
        }));
    }
    Ok((tree, Backend::Mft))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subtree_notification_is_sticky_across_refreshes() {
        let dir = std::env::temp_dir().join(format!("spaci-watch-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let child = dir.join("child");
        std::fs::create_dir(&child).unwrap();
        let watch = Watch::new(dir.to_str().unwrap()).unwrap();
        assert!(watch.quiet());
        let path = child.join("changed");
        std::fs::write(&path, b"changed").unwrap();
        for _ in 0..100 {
            if !watch.quiet() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!watch.quiet());
        assert!(!watch.quiet());
        drop(watch);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(child).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
