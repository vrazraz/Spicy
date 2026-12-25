//! Read-only, bounded pipeline: volume reader -> parallel FILE decoders ->
//! flat tree builder. Only unresolved, reachable file lengths need a separate
//! metadata query. File contents are never read.
mod cache;
#[cfg(windows)]
mod journal;
mod record;
#[cfg(windows)]
mod refresh;
#[cfg(all(windows, test))]
mod refresh_tests;
mod volume;
use super::{
    builder::Builder,
    names::{FrozenNames, NameArena, NameId},
    *,
};
use cache::{Batches, CachedLink, Stored};
use rayon::prelude::*;
use record::{Batch, Piece};
use std::io::{Read, Seek};
use volume::{Buffer, Layout};

const MASK: u64 = (1 << 48) - 1;
const BAD: &str = "Invalid or unsupported NTFS metadata";
const BLOCK: usize = 8 * 1024 * 1024;
const BATCH: usize = 256;
const CACHE_LIMIT: usize = 192 * 1024 * 1024;

#[cfg(windows)]
pub(super) use refresh::{scan, Snapshot};

/// Resolve a split record using its NTFS reference (including the sequence
/// number), without following a path that could have been renamed or reused.
#[cfg(windows)]
pub(super) fn file_size_by_id(volume: &std::fs::File, id: u64) -> Result<u64, String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
    let reference = FILE_ID_DESCRIPTOR {
        dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
    };
    // SAFETY: volume and descriptor live across this synchronous call.
    // OpenFileById returns a fresh handle whose ownership passes to File.
    let file = unsafe {
        let h = OpenFileById(
            HANDLE(volume.as_raw_handle()),
            &reference,
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .map_err(|e| format!("MFT #{}: {e}", id & MASK))?;
        std::fs::File::from_raw_handle(h.0)
    };
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    use std::os::windows::fs::MetadataExt;
    if metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(BAD.into());
    }
    Ok(metadata.len())
}

#[cfg(any(test, feature = "bench"))]
pub(crate) fn image<R: Read + Seek + Send>(
    source: &mut R,
    cancel: &AtomicBool,
    report: &mut Report<'_>,
) -> Result<FsTree, String> {
    let g = volume::boot(source)?;
    let layout = Layout::load(source, &g)?;
    let index = stream(source, layout, "image".into(), cancel, report, false)?;
    // Never use a reference from an offline image to query the host volume.
    index.finish(cancel, |_| Err("Missing MFT data extent".into()))
}

struct Index {
    retained: Option<Batches>,
    builder: Builder,
    dirs: ahash::AHashMap<u64, DirId>,
    pieces: ahash::AHashMap<u64, Piece>,
    root_seen: bool,
}
impl Index {
    fn new(root: String, layout: &Layout, retain: bool, base: Option<Arc<FrozenNames>>) -> Self {
        // The table is a high-water mark, so cap the initial allocation.
        let count = (layout.length / layout.record as u64).min(1 << 20) as usize;
        Self {
            retained: retain.then(Batches::new),
            builder: match base {
                None => Builder::with_capacity(root, count),
                Some(base) => Builder::with_names(root, count, NameArena::with_base(base)),
            },
            dirs: ahash::AHashMap::with_capacity(count / 16),
            pieces: Default::default(),
            root_seen: false,
        }
    }
    fn dir(&mut self, id: u64) -> Result<DirId, String> {
        let next = u32::try_from(self.dirs.len()).map_err(|_| BAD)?;
        Ok(*self.dirs.entry(id).or_insert(next))
    }
    fn add(&mut self, parent: u64, id: u64, name: &str, size: u64) -> Result<NameId, String> {
        if !self.root_seen {
            return Err(BAD.into());
        }
        let parent = self.dir(parent)?;
        if id != 0 {
            let dir = self.dir(id)?;
            self.builder.directory(dir, parent, name, true)
        } else {
            self.builder.file(parent, name, size)
        }
    }
    fn start_batch(&mut self, root: Option<u64>) {
        if let Some(root) = root {
            self.dirs.insert(root, ROOT_DIR);
            self.root_seen = true;
        }
    }
    fn merge(&mut self, batch: &Batch) -> Result<Vec<CachedLink>, String> {
        self.start_batch(batch.root);
        let retain = self.retained.is_some();
        let mut links = if retain {
            Vec::with_capacity(batch.links.len())
        } else {
            Vec::new()
        };
        let mut start = 0;
        for link in &batch.links {
            let name = self.add(
                link.parent,
                link.id,
                &batch.names[start..link.end],
                link.size,
            )?;
            if retain {
                links.push(CachedLink::new(link, name));
            }
            start = link.end;
        }
        self.merge_pieces(&batch.pieces);
        Ok(links)
    }
    fn merge_pieces(&mut self, pieces: &[(u64, Piece)]) {
        for (id, part) in pieces {
            let entry = self.pieces.entry(*id).or_default();
            if part.base_seen {
                entry.base_seen = true;
                entry.directory = part.directory
            }
            entry.skip |= part.skip;
            entry.size = entry.size.or(part.size);
            entry.names.extend(part.names.iter().cloned());
        }
    }
    fn finish(
        mut self,
        cancel: &AtomicBool,
        mut lookup: impl FnMut(u64) -> Result<u64, String>,
    ) -> Result<FsTree, String> {
        if !self.root_seen {
            return Err(BAD.into());
        }
        let mut unresolved = Vec::new();
        for (id, piece) in std::mem::take(&mut self.pieces) {
            check(cancel)?;
            if piece.skip || !piece.base_seen {
                continue;
            }
            if !piece.directory && piece.size.is_none() {
                unresolved.push((id, piece.names));
                continue;
            }
            for (parent, name) in piece.names {
                self.add(
                    parent,
                    if piece.directory { id } else { 0 },
                    &name,
                    piece.size.unwrap_or(0),
                )?;
            }
        }
        // $Extend and excluded subtrees can contain only named streams. Do
        // not invalidate an entire volume for an entry outside the result.
        // Wait until all split directories have been attached, in any order.
        for (id, names) in unresolved {
            check(cancel)?;
            let mut size = None;
            for (parent, name) in names {
                let Some(&dir) = self.dirs.get(&parent) else {
                    continue;
                };
                if !self.builder.reaches_root(dir) {
                    continue;
                }
                let len = match size {
                    Some(n) => n,
                    None => {
                        let n = lookup(id)?;
                        size = Some(n);
                        n
                    }
                };
                self.builder.file(dir, &name, len)?;
            }
        }
        drop(self.dirs);
        self.builder.finish(cancel)
    }
}

fn decode(base: u64, record: usize, chunk: &mut [u8]) -> Result<Batch, String> {
    let mut batch = Batch::default();
    for (j, b) in chunk.chunks_exact_mut(record).enumerate() {
        batch
            .parse(base + j as u64, b)
            .map_err(|e| format!("{e} (MFT #{})", base + j as u64))?;
    }
    Ok(batch)
}

fn stream<R: Read + Seek + Send>(
    source: &mut R,
    layout: Layout,
    root: String,
    cancel: &AtomicBool,
    report: &mut Report<'_>,
    retain: bool,
) -> Result<Index, String> {
    check(cancel)?;
    let label = PathBuf::from(format!(r"{root}$MFT"));
    let mut index = Index::new(root, &layout, retain, None);
    let mut retained_bytes = 0;
    let record = layout.record;
    let total = layout.read_len();
    let (free, available) = crossbeam_channel::bounded(2);
    let (ready, blocks) = crossbeam_channel::bounded(2);
    for _ in 0..2 {
        free.send(Buffer::new(BLOCK.min(total as usize))).unwrap()
    }
    std::thread::scope(|scope| -> Result<(), String> {
        let io = scope.spawn(move || -> Result<(), String> {
            for span in layout.read_ranges() {
                for at in span.clone().step_by(BLOCK) {
                    check(cancel)?;
                    let Ok(mut buf) = available.recv() else {
                        return Ok(());
                    };
                    let len = BLOCK.min((span.end - at) as usize);
                    layout.read(source, at, buf.data(len))?;
                    if ready.send((at, buf, len)).is_err() {
                        return Ok(());
                    }
                }
            }
            Ok(())
        });
        // Own both channel ends in this scope so a parser failure always
        // unblocks the reader before the scoped join.
        let free = free;
        let mut processed = 0u64;
        for (at, mut buf, len) in blocks {
            check(cancel)?;
            let batches = buf
                .data(len)
                .par_chunks_mut(BATCH * record)
                .enumerate()
                .map(|(i, chunk)| {
                    check(cancel)?;
                    let base = at / record as u64 + (i * BATCH) as u64;
                    decode(base, record, chunk).map(|batch| (base, batch))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let _ = free.send(buf);
            for (base, batch) in batches {
                check(cancel)?;
                let links = index.merge(&batch)?;
                if let Some(cache) = &mut index.retained {
                    let stored = Stored::Initial {
                        root: batch.root,
                        links: links.into_boxed_slice(),
                        pieces: batch.pieces,
                    };
                    retained_bytes += stored.memory();
                    if retained_bytes <= CACHE_LIMIT {
                        cache.insert(base, stored);
                    } else {
                        index.retained = None;
                    }
                }
            }
            processed += len as u64;
            report(index.builder.files, index.builder.bytes, &label);
        }
        io.join().map_err(|_| "MFT reader stopped")??;
        if processed != total {
            return Err("Incomplete MFT read".into());
        }
        Ok(())
    })?;
    Ok(index)
}
