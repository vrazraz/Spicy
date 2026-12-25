//! $MFT's unnamed $BITMAP is a hint, not proof of free records. Only the
//! live driver can independently confirm a gap. Offline images stay linear.
use super::*;
use std::ops::Range;

const WINDOW: usize = 2 * 1024 * 1024;

pub(super) fn gaps(
    source: &mut (impl Read + Seek),
    g: &Geometry,
    attr: &[u8],
) -> Result<Vec<Range<u64>>, String> {
    let Some(length) = g.valid else {
        return Ok(Vec::new());
    };
    let records = (length / g.record as u64) as usize;
    let needed = records.div_ceil(8);
    if length < 2 * WINDOW as u64 || needed > 16 * 1024 * 1024 {
        return Ok(Vec::new());
    }
    // Only a complete, uncompressed bitmap in record zero. Multiple mapping
    // pairs are fine, but continuation attributes use the ordinary scan.
    if dword(attr, 0)? != 0xb0 || attr[9] != 0 || word(attr, 12)? != 0 {
        return Err(BAD.into());
    }
    let mut storage;
    let bits = match attr[8] {
        0 => value(attr)?.get(..needed).ok_or(BAD)?,
        1 => {
            let logical = quad(attr, 48)?;
            let initialized = quad(attr, 56)?;
            let allocated = quad(attr, 40)?;
            let padded = needed.next_multiple_of(g.sector);
            if quad(attr, 16)? != 0
                || initialized < needed as u64
                || logical < initialized
                || allocated < logical
                || allocated < padded as u64
                || quad(attr, 24)?
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(g.cluster))
                    != Some(allocated)
            {
                return Err(BAD.into());
            }
            let runs = mappings(g, attr)?;
            storage = Buffer::new(padded);
            read_runs(source, &runs, 0, storage.data(padded))?;
            &storage.data(padded)[..needed]
        }
        _ => return Err(BAD.into()),
    };
    if bits[0] & 0x21 != 0x21 {
        return Err(BAD.into());
    } // MFT and root
    let mut gaps: Vec<Range<u64>> = Vec::new();
    for (i, group) in bits.chunks_exact(WINDOW / g.record / 8).enumerate() {
        let start = i as u64 * WINDOW as u64;
        let end = start + WINDOW as u64;
        if end > length || group.iter().any(|&x| x != 0) {
            continue;
        }
        if let Some(last) = gaps.last_mut().filter(|r| r.end == start) {
            last.end = end;
        } else {
            if gaps.len() >= 4096 {
                return Ok(Vec::new());
            }
            gaps.push(start..end);
        }
    }
    Ok(gaps)
}

impl Layout {
    pub(in super::super) fn read_len(&self) -> u64 {
        self.length - self.gaps.iter().map(|r| r.end - r.start).sum::<u64>()
    }

    pub(in super::super) fn read_ranges(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        let mut offset = 0;
        self.gaps
            .iter()
            .cloned()
            .chain(std::iter::once(self.length..self.length))
            .map(move |gap| {
                let span = offset..gap.start;
                offset = gap.end;
                span
            })
            .filter(|r| !r.is_empty())
    }

    // Validate *after* reading to catch allocations made since the bitmap
    // was read. A stale hint or a failed query retries the full MFT once.
    pub(in super::super) fn checked<R, T>(
        mut self,
        source: &mut R,
        cancel: &AtomicBool,
        mut scan: impl FnMut(&mut R, Self) -> Result<T, String>,
        mut last_in_use: impl FnMut(&R, u64, usize) -> Option<u64>,
    ) -> Result<T, String> {
        if self.gaps.is_empty() {
            return scan(source, self);
        }
        let result = scan(source, self.clone())?;
        for gap in &self.gaps {
            check(cancel)?;
            let start = gap.start / self.record as u64;
            let end = gap.end / self.record as u64;
            if !matches!(last_in_use(source,end-1,self.record),Some(id) if (5..start).contains(&id))
            {
                drop(result);
                self.gaps.clear();
                return scan(source, self);
            }
        }
        Ok(result)
    }
}

/// FSCTL_GET_NTFS_FILE_RECORD returns the greatest occupied ordinal <= the
/// requested one. A single query covers a whole contiguous gap.
#[cfg(windows)]
pub(in super::super) fn last_in_use(
    file: &std::fs::File,
    ordinal: u64,
    record: usize,
) -> Option<u64> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        System::{Ioctl::*, IO::DeviceIoControl},
    };
    let input = NTFS_FILE_RECORD_INPUT_BUFFER {
        FileReferenceNumber: ordinal as i64,
    };
    let mut output = vec![0u8; size_of::<NTFS_FILE_RECORD_OUTPUT_BUFFER>() + record - 1];
    let mut returned = 0;
    // SAFETY: both buffers are live throughout the synchronous read-only call;
    // bytes are decoded separately to avoid unaligned struct references.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_GET_NTFS_FILE_RECORD,
            Some((&input as *const NTFS_FILE_RECORD_INPUT_BUFFER).cast()),
            size_of::<NTFS_FILE_RECORD_INPUT_BUFFER>() as u32,
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
    }
    let data = output.get(..returned as usize)?;
    if data.len() < 12 + record
        || dword(data, 8).ok()? as usize != record
        || &data[12..16] != b"FILE"
    {
        return None;
    }
    Some(quad(data, 0).ok()? & MASK)
}
