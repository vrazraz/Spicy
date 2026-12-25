//! Bounds-checked NTFS 3.x FILE records. No casts to packed structures.
use super::*;

pub(super) fn word(b: &[u8], at: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(
        b.get(at..at + 2).ok_or(BAD)?.try_into().unwrap(),
    ))
}
pub(super) fn dword(b: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4).ok_or(BAD)?.try_into().unwrap(),
    ))
}
pub(super) fn quad(b: &[u8], at: usize) -> Result<u64, String> {
    Ok(u64::from_le_bytes(
        b.get(at..at + 8).ok_or(BAD)?.try_into().unwrap(),
    ))
}

pub(super) fn fixup(b: &mut [u8]) -> Result<(), String> {
    if b.len() < 512 || &b[..4] != b"FILE" {
        return Err(BAD.into());
    }
    let off = word(b, 4)? as usize;
    let count = word(b, 6)? as usize;
    // NTFS uses a 512-byte protection stride, including on 4K media.
    if off < 42
        || count != 1 + b.len() / 512
        || off + count * 2 > 510
        || off + count * 2 > word(b, 20)? as usize
    {
        return Err(BAD.into());
    }
    let seq = word(b, off)?;
    for i in 1..count {
        let end = i * 512;
        if word(b, end - 2)? != seq {
            return Err("Torn MFT record".into());
        }
        b.copy_within(off + i * 2..off + i * 2 + 2, end - 2);
    }
    Ok(())
}

pub(super) fn attributes(
    b: &[u8],
    mut f: impl FnMut(u32, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let used = dword(b, 24)? as usize;
    let mut rest = b.get(word(b, 20)? as usize..used).ok_or(BAD)?;
    loop {
        let kind = dword(rest, 0)?;
        if kind == u32::MAX {
            return Ok(());
        }
        let len = dword(rest, 4)? as usize;
        if len < 24 || !len.is_multiple_of(8) || !matches!(rest.get(8), Some(0 | 1)) {
            return Err(BAD.into());
        }
        let attr = rest.get(..len).ok_or(BAD)?;
        f(kind, attr)?;
        rest = &rest[len..];
    }
}

pub(super) fn value(a: &[u8]) -> Result<&[u8], String> {
    let off = word(a, 20)? as usize;
    let n = dword(a, 16)? as usize;
    if a[8] != 0 || off < 24 {
        return Err(BAD.into());
    }
    a.get(off..off + n).ok_or_else(|| BAD.into())
}

#[derive(Default)]
pub(super) struct Piece {
    pub base_seen: bool,
    pub directory: bool,
    pub skip: bool,
    pub size: Option<u64>,
    pub names: Vec<(u64, String)>,
}

pub(super) struct Link {
    pub parent: u64,
    pub id: u64, // 0 for files
    pub size: u64,
    pub end: usize,
}

#[derive(Default)]
pub(super) struct Batch {
    pub names: String,
    pub links: Vec<Link>,
    pub pieces: Vec<(u64, Piece)>,
    pub root: Option<u64>,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && !s.ends_with(['.', ' ']) && !s.contains(['\\', '/', ':', '\0'])
}

impl Batch {
    pub fn parse(&mut self, id: u64, b: &mut [u8]) -> Result<(), String> {
        if id < 16 && id != 5 {
            return Ok(());
        }
        if b[..4] == [0; 4] && b.iter().all(|&c| c == 0) {
            return Ok(());
        }
        if !b.starts_with(b"FILE") {
            return Err(BAD.into());
        }
        let flags = word(b, 22)?;
        if flags & 1 == 0 {
            return Ok(());
        }
        fixup(b)?;
        let reference = id | ((word(b, 16)? as u64) << 48);
        if id == 5 {
            if flags & 2 == 0 {
                return Err(BAD.into());
            }
            self.root = Some(reference);
            return Ok(());
        }
        let base = quad(b, 32)?;
        if base != 0 && base & MASK < 16 {
            return Ok(());
        }
        let directory = flags & 2 != 0;
        let mut skip = false;
        let mut split = base != 0;
        let mut size = None;
        let old_len = self.links.len();
        let old_text = self.names.len();
        attributes(b, |kind, a| {
            match kind {
                0x10 => skip |= dword(value(a)?, 32)? & 0x400 != 0,
                0x20 => split = true,
                0x30 if !skip => {
                    let v = value(a)?;
                    let n = *v.get(64).ok_or(BAD)? as usize;
                    let ns = *v.get(65).ok_or(BAD)?;
                    if ns == 2 {
                        return Ok(());
                    } // 8.3 alias
                    if ns > 3 || n == 0 {
                        return Err(BAD.into());
                    }
                    let parent = quad(v, 0)?;
                    let chars = v.get(66..66 + n * 2).ok_or(BAD)?;
                    let start = self.names.len();
                    for c in char::decode_utf16(
                        chars
                            .chunks_exact(2)
                            .map(|x| u16::from_le_bytes([x[0], x[1]])),
                    ) {
                        self.names.push(c.map_err(|_| BAD)?);
                    }
                    if !valid_name(&self.names[start..]) {
                        return Err(BAD.into());
                    }
                    self.links.push(Link {
                        parent,
                        id: if directory { reference } else { 0 },
                        size: 0,
                        end: self.names.len(),
                    });
                }
                // $FILE_NAME sizes may be stale. Count only the unnamed DATA
                // stream, and only its first extent (logical, not allocated).
                0x80 if a[9] == 0 => {
                    if a[8] == 0 {
                        size = Some(value(a)?.len() as u64)
                    } else if quad(a, 16)? == 0 {
                        let n = quad(a, 48)?;
                        if n > i64::MAX as u64 {
                            return Err(BAD.into());
                        }
                        size = Some(n);
                    }
                }
                0xc0 => skip = true,
                _ => {}
            }
            Ok(())
        })?;
        if split {
            let mut start = old_text;
            let names = self
                .links
                .drain(old_len..)
                .map(|l| {
                    let s = self.names[start..l.end].to_owned();
                    start = l.end;
                    (l.parent, s)
                })
                .collect();
            self.names.truncate(old_text);
            self.pieces.push((
                if base == 0 { reference } else { base },
                Piece {
                    base_seen: base == 0,
                    directory,
                    skip,
                    size,
                    names,
                },
            ));
        } else if skip {
            self.links.truncate(old_len);
            self.names.truncate(old_text);
        } else {
            for l in &mut self.links[old_len..] {
                l.size = size.unwrap_or(0)
            }
        }
        Ok(())
    }
}
