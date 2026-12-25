//! Entries in an initial scan refer directly to names in the finished tree.
//! Only dirty batches need their own strings on a refresh.
use super::{
    names::{FrozenNames, NameId},
    record::{Batch, Link, Piece},
    *,
};
use std::{collections::BTreeMap, mem::size_of};

pub(super) type Batches = BTreeMap<u64, Stored>;
pub(super) struct Cache {
    pub names: Arc<FrozenNames>,
    pub batches: Batches,
}

pub(super) enum Stored {
    Initial {
        root: Option<u64>,
        links: Box<[CachedLink]>,
        pieces: Vec<(u64, Piece)>,
    },
    Changed(Batch),
}

impl Stored {
    pub fn pieces(&self) -> &[(u64, Piece)] {
        match self {
            Self::Initial { pieces, .. } => pieces,
            Self::Changed(b) => &b.pieces,
        }
    }

    pub fn memory(&self) -> usize {
        let (ordinary, pieces) = match self {
            Self::Initial { links, pieces, .. } => (std::mem::size_of_val(&**links), pieces),
            Self::Changed(b) => (
                b.links.capacity() * size_of::<Link>() + b.names.capacity(),
                &b.pieces,
            ),
        };
        size_of::<Self>()
            + ordinary
            + pieces.capacity() * size_of::<(u64, Piece)>()
            + pieces
                .iter()
                .map(|(_, p)| {
                    p.names.capacity() * size_of::<(u64, String)>()
                        + p.names.iter().map(|(_, s)| s.capacity()).sum::<usize>()
                })
                .sum::<usize>()
    }
}

/// The decoder checks file lengths fit i64. A directory uses the spare top
/// bit and stores its 32-bit record ordinal plus the full 16-bit sequence.
/// The layout loader bounds the number of records to u32::MAX. Parents keep
/// all 64 bits. Byte arrays avoid padding without requiring unaligned casts.
pub(super) struct CachedLink {
    parent: [u8; 8],
    value: [u8; 8],
    name: NameId,
}
const DIRECTORY: u64 = 1 << 63;
impl CachedLink {
    pub fn new(link: &Link, name: NameId) -> Self {
        let value = if link.id == 0 {
            debug_assert!(link.size < DIRECTORY);
            link.size
        } else {
            debug_assert!(link.id & MASK <= u32::MAX as u64);
            DIRECTORY | (link.id >> 48) << 32 | (link.id & MASK)
        };
        Self {
            parent: link.parent.to_le_bytes(),
            value: value.to_le_bytes(),
            name,
        }
    }

    fn apply(&self, index: &mut Index) -> Result<(), String> {
        let parent = index.dir(u64::from_le_bytes(self.parent))?;
        let value = u64::from_le_bytes(self.value);
        if value & DIRECTORY == 0 {
            index.builder.file_id(parent, self.name, value)
        } else {
            let reference = ((value >> 32) << 48) | value as u32 as u64;
            let dir = index.dir(reference)?;
            index.builder.directory_id(dir, parent, self.name, true)
        }
    }
}

impl Index {
    pub(super) fn replay(&mut self, stored: &Stored) -> Result<(), String> {
        match stored {
            Stored::Initial {
                root,
                links,
                pieces,
            } => {
                self.start_batch(*root);
                if !self.root_seen && !links.is_empty() {
                    return Err(BAD.into());
                }
                for link in links {
                    link.apply(self)?;
                }
                self.merge_pieces(pieces);
            }
            Stored::Changed(batch) => {
                self.merge(batch)?;
            }
        }
        Ok(())
    }
}
