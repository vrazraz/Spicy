use hashbrown::HashTable;
use std::sync::Arc;

pub type NameId = u32;

/// Packed UTF-8 data. Adjacent names share a boundary, costing four bytes
/// per name plus one initial zero. Shared instances contain no hash table.
#[derive(Clone)]
pub(crate) struct FrozenNames {
    bytes: Vec<u8>,
    bounds: Vec<u32>,
}

impl FrozenNames {
    fn with_capacity(count: usize) -> Self {
        let mut bounds = Vec::with_capacity(count + 2);
        bounds.push(0);
        Self {
            bytes: Vec::with_capacity(count * 16),
            bounds,
        }
    }

    #[inline]
    fn get(&self, id: NameId) -> &str {
        let i = id as usize;
        let start = self.bounds[i] as usize;
        let end = self.bounds[i + 1] as usize;
        // SAFETY: intern only appends whole &str values and records their ends.
        unsafe { std::str::from_utf8_unchecked(&self.bytes[start..end]) }
    }
}

/// Deduplicates names within this scan. A refresh can reuse the original
/// IDs without rebuilding the original hash table or copying its strings.
#[derive(Clone)]
pub struct NameArena {
    base: Option<Arc<FrozenNames>>,
    first: NameId, // First ID in local. All smaller IDs belong to base.
    local: FrozenNames,
    by_hash: HashTable<NameId>,
    state: ahash::RandomState,
}

impl NameArena {
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    pub fn with_capacity(count: usize) -> Self {
        let mut local = FrozenNames::with_capacity(count);
        local.bounds.push(0); // ID 0 is always the empty string.
        Self {
            base: None,
            first: 0,
            local,
            by_hash: HashTable::with_capacity(count),
            state: ahash::RandomState::new(),
        }
    }

    pub(crate) fn with_base(base: Arc<FrozenNames>) -> Self {
        Self {
            first: (base.bounds.len() - 1) as NameId,
            base: Some(base),
            local: FrozenNames::with_capacity(0),
            by_hash: HashTable::new(),
            state: ahash::RandomState::new(),
        }
    }

    /// Call once on the original arena after freeze(). The original tree
    /// and all refreshes then refer to the same allocations.
    pub(crate) fn share(&mut self) -> Arc<FrozenNames> {
        assert!(self.base.is_none());
        debug_assert!(self.by_hash.is_empty());
        let base = Arc::new(std::mem::replace(
            &mut self.local,
            FrozenNames::with_capacity(0),
        ));
        self.first = (base.bounds.len() - 1) as NameId;
        self.base = Some(Arc::clone(&base));
        base
    }

    pub fn can_add(&self, len: usize) -> bool {
        len <= u32::MAX as usize - self.local.bytes.len()
            && self.local.bounds.len() <= (NameId::MAX - self.first) as usize
    }

    pub fn intern(&mut self, s: &str) -> NameId {
        if s.is_empty() {
            return 0;
        }
        let hash = self.state.hash_one(s.as_bytes());
        let first = self.first;
        if let Some(id) = self
            .by_hash
            .find(hash, |&id| self.local.get(id - first) == s)
        {
            return *id;
        }
        assert!(self.can_add(s.len()), "Name arena full");
        let local = &mut self.local;
        let id = first + (local.bounds.len() - 1) as NameId;
        local.bytes.extend_from_slice(s.as_bytes());
        local.bounds.push(local.bytes.len() as u32);
        self.by_hash.insert_unique(hash, id, |&n| {
            self.state.hash_one(local.get(n - first).as_bytes())
        });
        id
    }

    #[inline]
    pub fn get(&self, id: NameId) -> &str {
        match &self.base {
            Some(base) if id < self.first => base.get(id),
            _ => self.local.get(id - self.first),
        }
    }

    /// Drop dedup map; shrink allocations. Call after scan completes.
    pub fn freeze(&mut self) {
        self.by_hash = HashTable::new();
        self.local.bytes.shrink_to_fit();
        self.local.bounds.shrink_to_fit();
    }
}

impl Default for NameArena {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_arena_has_empty_at_zero() {
        let a = NameArena::new();
        assert_eq!(a.get(0), "");
    }

    #[test]
    fn intern_returns_new_id_for_new_string() {
        let mut a = NameArena::new();
        let id1 = a.intern("foo");
        let id2 = a.intern("bar");
        assert_ne!(id1, id2);
        assert_eq!(a.get(id1), "foo");
        assert_eq!(a.get(id2), "bar");
    }

    #[test]
    fn intern_dedups_identical_strings() {
        let mut a = NameArena::new();
        let id1 = a.intern("index.js");
        let id2 = a.intern("index.js");
        assert_eq!(id1, id2);
    }

    #[test]
    fn intern_preserves_unicode() {
        let mut a = NameArena::new();
        let id = a.intern("файл.txt");
        assert_eq!(a.get(id), "файл.txt");
    }

    #[test]
    fn freeze_keeps_existing_names_accessible() {
        let mut a = NameArena::new();
        let id = a.intern("keep");
        a.freeze();
        assert_eq!(a.get(id), "keep");
    }

    #[test]
    fn intern_many_distinct_keeps_ids_unique() {
        let mut a = NameArena::new();
        let ids: Vec<_> = (0..1000)
            .map(|i| a.intern(&format!("file_{}.txt", i)))
            .collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn sharing_preserves_ids_and_string_storage() {
        let mut a = NameArena::with_capacity(2);
        let first = a.intern("данные");
        let last = a.intern("🔭.txt");
        a.freeze();
        let ptr = a.get(last).as_ptr();
        let base = a.share();
        let mut overlay = NameArena::with_base(base);
        assert_eq!(a.get(first), "данные");
        assert_eq!(a.get(last).as_ptr(), ptr);
        assert_eq!(overlay.get(last).as_ptr(), ptr);
        drop(a);
        assert_eq!(overlay.get(0), "");
        assert_eq!(overlay.get(first), "данные");
        assert_eq!(overlay.get(last), "🔭.txt");
        let new = overlay.intern("добавлено");
        assert_eq!(new, last + 1);
        overlay.freeze();
        assert_eq!(overlay.get(new), "добавлено");
        assert_eq!(overlay.get(last), "🔭.txt");
    }

    #[test]
    fn empty_base_reserves_id_zero() {
        let mut a = NameArena::new();
        a.freeze();
        let mut overlay = NameArena::with_base(a.share());
        assert_eq!(a.get(0), "");
        assert_eq!(overlay.intern(""), 0);
        assert_eq!(overlay.intern("one"), 1);
        assert_eq!(overlay.get(0), "");
        assert_eq!(overlay.get(1), "one");
    }

    #[test]
    fn overlay_rehash_preserves_local_deduplication() {
        let mut a = NameArena::new();
        let original = a.intern("архив");
        a.freeze();
        let mut overlay = NameArena::with_base(a.share());
        for i in 1..=2048 {
            assert_eq!(overlay.intern(&format!("папка_{i}")), original + i);
        }
        for i in 1..=2048 {
            let text = format!("папка_{i}");
            assert_eq!(overlay.intern(&text), original + i);
            assert_eq!(overlay.get(original + i), text);
        }
        assert_eq!(overlay.get(original), "архив");
    }

    #[test]
    fn capacity_accounts_for_local_bytes_and_base_ids() {
        let mut a = NameArena::new();
        a.intern("base");
        assert!(a.can_add(u32::MAX as usize - 4));
        assert!(!a.can_add(u32::MAX as usize - 3));
        assert!(!a.can_add(usize::MAX));
        a.freeze();
        let mut overlay = NameArena::with_base(a.share());
        assert!(overlay.can_add(u32::MAX as usize));
        // Simulate a large base without allocating billions of entries.
        overlay.first = u32::MAX - 1;
        assert!(overlay.can_add(1));
        assert_eq!(overlay.intern("x"), u32::MAX - 1);
        assert!(!overlay.can_add(1));
    }
}
