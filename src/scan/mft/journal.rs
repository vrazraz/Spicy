//! Read an existing NTFS change journal only. Any discontinuity forces a full scan.
use super::{
    check,
    record::{dword, quad, word},
    BAD, BATCH, MASK,
};
use std::{
    collections::BTreeSet, fs::File, mem::size_of, os::windows::io::AsRawHandle,
    sync::atomic::AtomicBool,
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{Ioctl::*, IO::DeviceIoControl},
};

const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    id: u64,
    floor: i64,
    next: i64,
}

impl Cursor {
    fn covers(self, end: Self) -> bool {
        self.id == end.id
            && end.floor <= self.next
            && self.next <= end.next
            && end.next - self.next <= MAX_BYTES as i64
    }
}

pub(super) fn query(file: &File) -> Option<Cursor> {
    let mut data = USN_JOURNAL_DATA_V0::default();
    let size = size_of::<USN_JOURNAL_DATA_V0>() as u32;
    let mut returned = 0;
    // SAFETY: the borrowed handle and output struct stay live for this synchronous query.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_QUERY_USN_JOURNAL,
            None,
            0,
            Some((&mut data as *mut USN_JOURNAL_DATA_V0).cast()),
            size,
            Some(&mut returned),
            None,
        )
        .ok()?;
    }
    let floor = data.FirstUsn.max(data.LowestValidUsn);
    (returned == size
        && data.FirstUsn >= 0
        && data.LowestValidUsn >= 0
        && floor <= data.NextUsn
        && data.NextUsn <= data.MaxUsn)
        .then_some(Cursor {
            id: data.UsnJournalID,
            floor,
            next: data.NextUsn,
        })
}

pub(super) fn changes(
    file: &File,
    start: Cursor,
    end: Cursor,
    cancel: &AtomicBool,
) -> Result<BTreeSet<u64>, String> {
    check(cancel)?;
    if !start.covers(end) {
        return Err(BAD.into());
    }
    let mut dirty = BTreeSet::new();
    if end.next == start.next {
        return Ok(dirty);
    }
    // No waiting, no close-only filter, and no journal creation.
    let mut input = READ_USN_JOURNAL_DATA_V0 {
        StartUsn: start.next,
        ReasonMask: u32::MAX,
        UsnJournalID: start.id,
        ..Default::default()
    };
    let mut output = vec![0u8; 128 * 1024];
    let mut budget = MAX_BYTES;
    while input.StartUsn < end.next {
        check(cancel)?;
        let mut returned = 0;
        // SAFETY: synchronous read into the supplied live buffer. Decode byte slices
        // separately because the records need not have Rust struct alignment.
        unsafe {
            DeviceIoControl(
                HANDLE(file.as_raw_handle()),
                FSCTL_READ_USN_JOURNAL,
                Some((&input as *const READ_USN_JOURNAL_DATA_V0).cast()),
                size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                Some(output.as_mut_ptr().cast()),
                output.len() as u32,
                Some(&mut returned),
                None,
            )
            .map_err(|e| e.to_string())?;
        }
        budget = budget.checked_sub(returned as usize).ok_or(BAD)?;
        let page = output.get(..returned as usize).ok_or(BAD)?;
        input.StartUsn = collect(page, input.StartUsn, end.next, &mut dirty)?;
    }
    check(cancel)?;
    let current = query(file).ok_or(BAD)?;
    if !start.covers(current) || current.next < end.next {
        return Err(BAD.into());
    }
    Ok(dirty)
}

// The first eight bytes are the continuation USN. The last read may include
// changes after the caller's snapshot, which belong to the next refresh.
fn collect(page: &[u8], mut from: i64, end: i64, dirty: &mut BTreeSet<u64>) -> Result<i64, String> {
    let next = quad(page, 0)? as i64;
    if next <= from || page.len() == 8 {
        return Err(BAD.into());
    }
    let mut rest = &page[8..];
    while !rest.is_empty() {
        let len = dword(rest, 0)? as usize;
        let rec = rest.get(..len).ok_or(BAD)?;
        if len < 60 || len & 7 != 0 || word(rec, 4)? != 2 || word(rec, 6)? != 0 {
            return Err(BAD.into());
        }
        let usn = quad(rec, 24)? as i64;
        let name_len = word(rec, 56)? as usize;
        let offset = word(rec, 58)? as usize;
        if usn < from
            || usn > next - len as i64
            || name_len == 0
            || name_len & 1 != 0
            || offset < 60
            || offset & 1 != 0
            || offset + name_len > len
        {
            return Err(BAD.into());
        }
        if usn < end {
            dirty.insert(quad(rec, 8)? & MASK & !(BATCH as u64 - 1));
            if dirty.len() > 1024 {
                return Err(BAD.into());
            }
        }
        from = usn + len as i64;
        rest = &rest[len..];
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(next: i64, entries: &[(i64, u64)]) -> Vec<u8> {
        let mut bytes = next.to_le_bytes().to_vec();
        for &(usn, id) in entries {
            let mut rec = [0; 64];
            rec[0] = 64;
            rec[4] = 2;
            rec[8..16].copy_from_slice(&id.to_le_bytes());
            rec[24..32].copy_from_slice(&usn.to_le_bytes());
            rec[40] = 1;
            rec[56] = 2;
            rec[58] = 60;
            rec[60] = b'x';
            bytes.extend(rec);
        }
        bytes
    }

    #[test]
    fn merges_batches_across_pages_without_consuming_future_changes() {
        let mut dirty = BTreeSet::new();
        let first = page(192, &[(64, (9 << 48) | 511), (128, 256)]);
        let next = collect(&first, 64, 256, &mut dirty).unwrap();
        assert_eq!(next, 192);
        let second = page(320, &[(192, 512), (256, 2048)]);
        collect(&second, next, 256, &mut dirty).unwrap();
        assert_eq!(dirty, BTreeSet::from([256, 512]));
    }

    #[test]
    fn rejects_missing_history_and_large_intervals() {
        let start = Cursor {
            id: 3,
            floor: 0,
            next: 64,
        };
        let end = Cursor { next: 128, ..start };
        assert!(start.covers(end));
        assert!(!start.covers(Cursor { id: 4, ..end }));
        assert!(!start.covers(Cursor { floor: 72, ..end }));
        assert!(!start.covers(Cursor { next: 0, ..end }));
        assert!(!start.covers(Cursor {
            next: MAX_BYTES as i64 + 128,
            ..end
        }));
    }

    #[test]
    fn refuses_invalid_pages_and_excessive_dirty_batches() {
        let good = page(128, &[(64, 1)]);
        let bad = |bytes: &[u8]| collect(bytes, 64, 128, &mut BTreeSet::new()).is_err();
        assert!(bad(&good[..71]));
        assert!(bad(&good[..8]));
        assert!(bad(&page(64, &[(64, 1)])));
        assert!(bad(&page(192, &[(64, 1), (64, 2)])));
        for (offset, value) in [(0, 0), (4, 3), (6, 1), (56, 9), (58, 64)] {
            let mut bytes = good.clone();
            bytes[8 + offset] = value;
            assert!(bad(&bytes));
        }
        let mut dirty = (1u64..=1024).map(|n| n * 256).collect();
        assert!(collect(&good, 64, 128, &mut dirty).is_err());
    }
}
