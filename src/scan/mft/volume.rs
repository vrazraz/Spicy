use super::{record::*, *};
use std::io::{Read, Seek, SeekFrom};
pub(super) mod bitmap;
#[cfg(test)]
mod bitmap_tests;

pub(super) struct Geometry {
    pub cluster: u64,
    pub record: usize,
    pub sector: usize,
    pub start: u64,
    pub clusters: u64,
    pub valid: Option<u64>,
}

#[cfg(windows)]
pub(super) fn open(letter: char) -> Result<(std::fs::File, Geometry, i64), String> {
    use std::{
        mem::size_of,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows::Win32::{
        Foundation::HANDLE,
        System::{Ioctl::*, IO::DeviceIoControl},
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2 | 4)
        .open(format!(r"\\.\{letter}:"))
        .map_err(|e| e.to_string())?;
    let mut info = NTFS_VOLUME_DATA_BUFFER::default();
    let mut returned = 0;
    let len = size_of::<NTFS_VOLUME_DATA_BUFFER>() as u32;
    // SAFETY: the handle is borrowed, the output buffer is sized exactly,
    // and DeviceIoControl is synchronous. No write access or volume locking.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_GET_NTFS_VOLUME_DATA,
            None,
            0,
            Some((&mut info as *mut NTFS_VOLUME_DATA_BUFFER).cast()),
            len,
            Some(&mut returned),
            None,
        )
        .map_err(|e| e.to_string())?;
    }
    if returned < len
        || info.MftStartLcn <= 0
        || info.MftValidDataLength <= 0
        || info.TotalClusters <= 0
    {
        return Err(BAD.into());
    }
    Ok((
        file,
        Geometry {
            cluster: info.BytesPerCluster as u64,
            record: info.BytesPerFileRecordSegment as usize,
            sector: info.BytesPerSector as usize,
            start: info.MftStartLcn as u64,
            clusters: info.TotalClusters as u64,
            valid: Some(info.MftValidDataLength as u64),
        },
        info.VolumeSerialNumber,
    ))
}

#[cfg(any(test, feature = "bench"))]
pub(super) fn boot(source: &mut impl Read) -> Result<Geometry, String> {
    let mut b = [0; 512];
    source.read_exact(&mut b).map_err(|e| e.to_string())?;
    if &b[3..11] != b"NTFS    " || b[13] == 0 {
        return Err(BAD.into());
    }
    let sector = word(&b, 11)? as usize;
    let cluster = sector as u64 * b[13] as u64;
    let unit = b[64] as i8;
    let record = if unit < 0 {
        1usize.checked_shl(unit.unsigned_abs() as u32).ok_or(BAD)?
    } else {
        unit as usize * cluster as usize
    };
    Ok(Geometry {
        cluster,
        record,
        sector,
        start: quad(&b, 48)?,
        clusters: quad(&b, 40)? / b[13] as u64,
        valid: None,
    })
}

/// Volumes can require uncached, sector-aligned reads. Retain the allocation
/// to recycle it across successive blocks without copying the bytes.
pub(super) struct Buffer {
    storage: Vec<u8>,
    offset: usize,
}
impl Buffer {
    pub fn new(len: usize) -> Self {
        let storage = vec![0; len + 65535];
        let offset = storage.as_ptr().align_offset(65536);
        Self { storage, offset }
    }
    pub fn data(&mut self, n: usize) -> &mut [u8] {
        &mut self.storage[self.offset..][..n]
    }
}

#[derive(Clone)]
struct Run {
    logical: u64,
    physical: u64,
    len: u64,
}

fn unsigned(bytes: &[u8]) -> u64 {
    let mut tmp = [0; 8];
    tmp[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(tmp)
}
fn mappings(g: &Geometry, a: &[u8]) -> Result<Vec<Run>, String> {
    let off = word(a, 32)? as usize;
    if a[8] != 1 || off < 64 {
        return Err(BAD.into());
    }
    let mut bytes = a.get(off..).ok_or(BAD)?;
    let mut lcn = 0i64;
    let mut vcn = quad(a, 16)?;
    let mut runs = Vec::new();
    loop {
        let tag = *bytes.first().ok_or(BAD)?;
        if tag == 0 {
            break;
        }
        let n = (tag & 15) as usize;
        let m = (tag >> 4) as usize;
        if !(1..=8).contains(&n) || !(1..=8).contains(&m) || bytes.len() <= n + m {
            return Err(BAD.into());
        }
        let count = unsigned(&bytes[1..1 + n]);
        let shift = 64 - m * 8;
        let delta = ((unsigned(&bytes[1 + n..1 + n + m]) << shift) as i64) >> shift;
        lcn = lcn.checked_add(delta).ok_or(BAD)?;
        if count == 0 || lcn < 0 || (lcn as u64).checked_add(count).ok_or(BAD)? > g.clusters {
            return Err(BAD.into());
        }
        runs.push(Run {
            logical: vcn.checked_mul(g.cluster).ok_or(BAD)?,
            physical: lcn as u64 * g.cluster,
            len: count * g.cluster,
        });
        vcn = vcn.checked_add(count).ok_or(BAD)?;
        bytes = &bytes[1 + n + m..];
    }
    if quad(a, 24)?.checked_add(1) != Some(vcn) {
        return Err(BAD.into());
    }
    Ok(runs)
}

fn read<R: Read + Seek>(src: &mut R, pos: u64, out: &mut [u8]) -> Result<(), String> {
    src.seek(SeekFrom::Start(pos))
        .and_then(|_| src.read_exact(out))
        .map_err(|e| e.to_string())
}
fn read_runs<R: Read + Seek>(
    src: &mut R,
    runs: &[Run],
    mut at: u64,
    mut out: &mut [u8],
) -> Result<(), String> {
    let i = runs
        .partition_point(|r| r.logical <= at)
        .checked_sub(1)
        .ok_or(BAD)?;
    for r in &runs[i..] {
        let within = at.checked_sub(r.logical).ok_or(BAD)?;
        let n = r.len.checked_sub(within).ok_or(BAD)?.min(out.len() as u64) as usize;
        if n == 0 {
            return Err(BAD.into());
        }
        read(src, r.physical + within, &mut out[..n])?;
        at += n as u64;
        out = &mut out[n..];
        if out.is_empty() {
            return Ok(());
        }
    }
    Err("Incomplete MFT run list".into())
}

#[derive(Clone)]
pub(super) struct Layout {
    runs: Vec<Run>,
    gaps: Vec<std::ops::Range<u64>>,
    pub length: u64,
    pub record: usize,
}
impl Layout {
    pub fn read<R: Read + Seek>(&self, src: &mut R, at: u64, out: &mut [u8]) -> Result<(), String> {
        read_runs(src, &self.runs, at, out)
    }

    pub fn load<R: Read + Seek>(src: &mut R, g: &Geometry) -> Result<Self, String> {
        if !(512..=65536).contains(&g.sector)
            || !g.sector.is_power_of_two()
            || !(g.sector as u64..=2097152).contains(&g.cluster)
            || !g.cluster.is_power_of_two()
            || !(g.sector..=65536).contains(&g.record)
            || !g.record.is_power_of_two()
            || g.clusters.checked_mul(g.cluster).is_none()
            || g.start >= g.clusters
        {
            return Err(BAD.into());
        }
        let mut buf = Buffer::new(g.record);
        let first = buf.data(g.record);
        read(src, g.cluster * g.start, first)?;
        fixup(first)?;
        let reference = (word(first, 16)? as u64) << 48;
        let mut length = 0;
        let mut runs = Vec::new();
        let mut list = Vec::new();
        let mut map = None;
        let mut split_map = false;
        attributes(first, |ty, a| {
            if ty == 0x80 && a[9] == 0 {
                if quad(a, 16)? == 0 {
                    length = quad(a, 48)?
                }
                runs.extend(mappings(g, a)?);
            } else if ty == 0xb0 && a[9] == 0 && g.valid.is_some() {
                split_map |= map.replace(a.to_vec()).is_some();
            } else if ty == 0x20 {
                if a[8] == 0 {
                    list = value(a)?.to_vec()
                } else {
                    let n = quad(a, 48)?;
                    if n > 16 * 1024 * 1024 {
                        return Err(BAD.into());
                    }
                    let padded = (n as usize).next_multiple_of(g.sector);
                    let mut tmp = Buffer::new(padded);
                    read_runs(src, &mappings(g, a)?, 0, tmp.data(padded))?;
                    list = tmp.data(n as usize).to_vec();
                }
            }
            Ok(())
        })?;
        let length = g.valid.unwrap_or(length);
        if length < 16 * g.record as u64
            || !length.is_multiple_of(g.record as u64)
            || length > g.clusters * g.cluster
            || length / g.record as u64 > u32::MAX as u64
        {
            return Err(BAD.into());
        }
        // Extra $MFT::$DATA mapping pairs may live in extension records.
        // The preceding extents must cover those records for bootstrapping.
        let mut entries = list.as_slice();
        let mut loaded = std::collections::HashSet::new();
        runs.sort_unstable_by_key(|r| r.logical);
        while !entries.is_empty() {
            let kind = dword(entries, 0)?;
            if kind == u32::MAX {
                break;
            }
            let n = word(entries, 4)? as usize;
            if n < 26 || n > entries.len() {
                return Err(BAD.into());
            }
            let id = quad(entries, 16)?;
            split_map |= kind == 0xb0 && entries[6] == 0 && id & MASK != 0;
            if kind == 0x80 && entries[6] == 0 && id & MASK != 0 && loaded.insert(id) {
                let b = buf.data(g.record);
                read_runs(
                    src,
                    &runs,
                    (id & MASK).checked_mul(g.record as u64).ok_or(BAD)?,
                    b,
                )?;
                fixup(b)?;
                if quad(b, 32)? != reference || word(b, 16)? as u64 != id >> 48 {
                    return Err(BAD.into());
                }
                attributes(b, |ty, a| {
                    if ty == 0x80 && a[9] == 0 {
                        runs.extend(mappings(g, a)?)
                    }
                    Ok(())
                })?;
                runs.sort_unstable_by_key(|r| r.logical);
            }
            entries = &entries[n..];
        }
        let mut end = 0u64;
        for r in &runs {
            if r.logical != end {
                return Err(BAD.into());
            }
            end = end.checked_add(r.len).ok_or(BAD)?;
        }
        if end < length || runs[0].physical != g.start * g.cluster {
            return Err(BAD.into());
        }
        // Ignore missing, split or malformed allocation hints. The ordinary
        // MFT stream remains usable without this optional optimization.
        let gaps = map
            .filter(|_| !split_map)
            .and_then(|attr| bitmap::gaps(src, g, &attr).ok())
            .unwrap_or_default();
        Ok(Self {
            runs,
            gaps,
            length,
            record: g.record,
        })
    }
}
