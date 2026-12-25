//! Both sources stream directly into the final name, file and directory arenas.
//! Only the parent indices are temporary. MFT children can precede their parents.
use super::{
    names::{NameArena, NameId},
    tree::{FlatDir, FlatFile},
    *,
};
use std::sync::atomic::AtomicBool;

const NONE: u32 = u32::MAX;
pub(super) struct Builder {
    tree: FsTree,
    file_parents: Vec<DirId>,
    dir_parents: Vec<DirId>,
    pub files: u64,
    pub bytes: u64,
}

impl Builder {
    pub fn new(root: String) -> Self {
        Self::with_capacity(root, 0)
    }
    pub fn with_capacity(root: String, count: usize) -> Self {
        Self::with_names(root, count, NameArena::with_capacity(count))
    }
    pub fn with_names(root: String, count: usize, mut names: NameArena) -> Self {
        let label = Path::new(&root)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&root);
        let name = names.intern(label);
        let root_dir = FlatDir {
            name,
            accessible: true,
            ..Default::default()
        };
        Self {
            tree: FsTree {
                names,
                dirs: vec![root_dir],
                files: Vec::with_capacity(count),
                children: Vec::new(),
                display_root: root,
            },
            dir_parents: vec![NONE],
            file_parents: Vec::with_capacity(count),
            files: 0,
            bytes: 0,
        }
    }
    fn ensure(&mut self, id: DirId) -> Result<(), String> {
        if id == NONE {
            return Err("Too many directories".into());
        }
        let n = id as usize + 1;
        if n > self.tree.dirs.len() {
            self.tree.dirs.resize_with(n, FlatDir::default);
            self.dir_parents.resize(n, NONE);
        }
        Ok(())
    }
    pub fn directory(
        &mut self,
        id: DirId,
        parent: DirId,
        name: &str,
        accessible: bool,
    ) -> Result<NameId, String> {
        if !self.tree.names.can_add(name.len()) {
            return Err("Name arena full".into());
        }
        let name = self.tree.names.intern(name);
        self.directory_id(id, parent, name, accessible)?;
        Ok(name)
    }
    pub fn directory_id(
        &mut self,
        id: DirId,
        parent: DirId,
        name: NameId,
        accessible: bool,
    ) -> Result<(), String> {
        if id == ROOT_DIR || id == parent || name == 0 {
            return Err("Invalid directory link".into());
        }
        self.ensure(id.max(parent))?;
        if self.dir_parents[id as usize] != NONE {
            return Err("Duplicate directory link".into());
        }
        self.dir_parents[id as usize] = parent;
        let d = &mut self.tree.dirs[id as usize];
        d.name = name;
        d.accessible = accessible;
        Ok(())
    }

    pub fn inaccessible(&mut self, id: DirId) {
        self.tree.dirs[id as usize].accessible = false;
    }

    /// Only for exceptional MFT records, after all directories are linked.
    /// Missing parents can be excluded metadata, junctions or stale references.
    pub fn reaches_root(&self, mut id: DirId) -> bool {
        for _ in 0..self.dir_parents.len() {
            if id == ROOT_DIR {
                return true;
            }
            let Some(&parent) = self.dir_parents.get(id as usize) else {
                return false;
            };
            id = parent;
        }
        false // Detached cycle
    }
    pub fn tiny(&mut self, id: DirId, n: u32, bytes: u64) -> Result<(), String> {
        self.ensure(id)?;
        let d = &mut self.tree.dirs[id as usize];
        d.tiny_files_count = d.tiny_files_count.saturating_add(n);
        d.tiny_files_size = d.tiny_files_size.saturating_add(bytes);
        self.bytes = self.bytes.saturating_add(bytes);
        self.files += n as u64;
        Ok(())
    }
    pub fn file(&mut self, parent: DirId, name: &str, size: u64) -> Result<NameId, String> {
        let id = if size < TINY {
            0
        } else {
            if !self.tree.names.can_add(name.len()) {
                return Err("Name arena full".into());
            }
            self.tree.names.intern(name)
        };
        self.file_id(parent, id, size)?;
        Ok(id)
    }
    pub fn file_id(&mut self, parent: DirId, id: NameId, size: u64) -> Result<(), String> {
        if size < TINY {
            return self.tiny(parent, 1, size);
        }
        self.ensure(parent)?;
        if self.tree.files.len() >= NONE as usize {
            return Err("File arena full".into());
        }
        self.bytes = self.bytes.saturating_add(size);
        self.files += 1;
        self.tree.files.push(FlatFile::new(id, size));
        self.file_parents.push(parent);
        Ok(())
    }
    pub fn finish(self, cancel: &AtomicBool) -> Result<FsTree, String> {
        check(cancel)?;
        let Self {
            mut tree,
            file_parents,
            dir_parents,
            ..
        } = self;
        tree.names.freeze();
        // Missing parent records represent deleted or excluded (e.g. reparse)
        // subtrees. Only nodes reachable from the root contribute to totals.
        let dirs = &mut tree.dirs;
        tree.files.shrink_to_fit();
        let files = &tree.files;
        for (i, &p) in dir_parents.iter().chain(&file_parents).enumerate() {
            if i % 16384 == 0 {
                check(cancel)?
            }
            if p != NONE {
                let d = &mut dirs[p as usize];
                d.children_end = d.children_end.checked_add(1).ok_or("Too many children")?;
            }
        }
        let mut offset = 0u32;
        for d in dirs.iter_mut() {
            let n = d.children_end;
            d.children_start = offset;
            d.children_end = offset;
            offset = offset.checked_add(n).ok_or("Too many nodes")?;
            d.file_count = d.tiny_files_count;
            d.size = d.tiny_files_size;
        }
        let children = &mut tree.children;
        children.resize(offset as usize, ChildRef::File(NONE));
        for (i, p) in dir_parents.into_iter().enumerate() {
            if p == NONE {
                continue;
            }
            let d = &mut dirs[p as usize];
            children[d.children_end as usize] = ChildRef::Subdir(i as u32);
            d.children_end += 1;
        }
        for (i, p) in file_parents.into_iter().enumerate() {
            if i % 16384 == 0 {
                check(cancel)?
            }
            let d = &mut dirs[p as usize];
            children[d.children_end as usize] = ChildRef::File(i as u32);
            d.children_end += 1;
            d.size = d.size.saturating_add(files[i].size());
            d.file_count = d.file_count.saturating_add(1);
        }
        // Subdirs were scattered before files. Visit only that prefix to
        // compute bottom-up counts, with no recursion on untrusted metadata.
        let mut order = Vec::with_capacity(dirs.len());
        order.push(ROOT_DIR);
        let mut i = 0;
        while i < order.len() {
            if i % 4096 == 0 {
                check(cancel)?
            }
            let d = &dirs[order[i] as usize];
            for c in &children[d.children_start as usize..d.children_end as usize] {
                let ChildRef::Subdir(s) = *c else { break };
                order.push(s);
            }
            i += 1;
        }
        for id in order.into_iter().rev() {
            check(cancel)?;
            let d = &dirs[id as usize];
            let kids = &mut children[d.children_start as usize..d.children_end as usize];
            let (mut size, mut nf, mut nd) = (d.size, d.file_count, 0u32);
            for c in kids.iter() {
                let ChildRef::Subdir(s) = *c else { break };
                let sub = &dirs[s as usize];
                size = size.saturating_add(sub.size);
                nf = nf.saturating_add(sub.file_count);
                nd = nd.saturating_add(sub.dir_count).saturating_add(1);
            }
            let d = &mut dirs[id as usize];
            d.size = size;
            d.file_count = nf;
            d.dir_count = nd;
            let key = |c: &ChildRef| {
                std::cmp::Reverse(match *c {
                    ChildRef::Subdir(s) => dirs[s as usize].size,
                    ChildRef::File(f) => files[f as usize].size(),
                })
            };
            if kids.len() > 32768 {
                use rayon::prelude::*;
                kids.par_sort_unstable_by_key(key);
            } else {
                kids.sort_unstable_by_key(key);
            }
        }
        check(cancel)?;
        Ok(tree)
    }
}
