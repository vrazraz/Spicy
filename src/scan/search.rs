use super::*;
pub const LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Files,
    Folders,
}

pub struct Hit {
    pub path: NodePath,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

pub fn find(tree: &FsTree, query: &str, cancel: &AtomicBool) -> Vec<Hit> {
    find_in(tree, query, cancel, Scope::All)
}

pub fn find_in(tree: &FsTree, query: &str, cancel: &AtomicBool, scope: Scope) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    let mut hits = Vec::new();
    if q.is_empty() {
        return hits;
    }
    // One reusable traversal stack, no per-node path allocations.
    let mut stack = vec![(ROOT_DIR, 0u32)];
    let mut steps = Vec::new();
    while let Some((id, idx)) = stack.last_mut() {
        if hits.len() == LIMIT || cancel.load(Ordering::Relaxed) {
            break;
        }
        let dir = &tree.dirs[*id as usize];
        let step = *idx;
        let Some(child) = tree.children_of(dir).get(step as usize) else {
            stack.pop();
            steps.pop();
            continue;
        };
        *idx += 1;
        let (name, size, sub) = match *child {
            ChildRef::Subdir(id) => {
                let d = &tree.dirs[id as usize];
                (tree.name(d.name), d.size, Some(id))
            }
            ChildRef::File(f) => {
                let Some(f) = tree.files.get(f as usize) else {
                    continue;
                };
                (tree.name(f.name), f.size(), None)
            }
        };
        let include = match scope {
            Scope::All => true,
            Scope::Files => sub.is_none(),
            Scope::Folders => sub.is_some(),
        };
        if include && name_matches(name, &q) {
            let mut path = Vec::with_capacity(steps.len() + 1);
            path.extend_from_slice(&steps);
            path.push(step);
            hits.push(Hit {
                path: NodePath { steps: path },
                size,
                name: name.into(),
                is_dir: sub.is_some(),
            });
        }
        if let Some(id) = sub {
            stack.push((id, 0));
            steps.push(step);
        }
    }
    hits
}

pub(crate) fn name_matches(name: &str, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    if name.is_ascii() {
        if !q.is_ascii() {
            return false;
        }
        let q = q.as_bytes();
        name.as_bytes()
            .windows(q.len())
            .any(|w| w[0].eq_ignore_ascii_case(&q[0]) && w[1..].eq_ignore_ascii_case(&q[1..]))
    } else {
        name.to_lowercase().contains(q)
    }
}
