//! Independent "What is this?" requests. Only the immutable snapshot in
//! Item goes to the worker. No question keeps an entire scanned tree alive.
mod cards;
use super::*;
use egui::Pos2;
use sunburst::{BakedSunburst, SunburstData};

const PARALLEL: usize = 3;

#[derive(Default)]
pub struct Questions {
    entries: Vec<Question>,
    next_id: u64,
    heights: [f32; 2],
}

struct Question {
    id: u64,
    path: PathBuf,
    bytes: u64,
    anchor: Anchor,
    left: bool,
    collapsed: bool,
    focus: bool,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Anchor {
    Segment(usize),
    Hub,
    Away,
}
impl Anchor {
    fn point(self, baked: &BakedSunburst, left: bool) -> Option<Pos2> {
        match self {
            Self::Segment(i) => Some(baked.wheel.anchor(i)),
            Self::Hub => Some(baked.wheel.hub_anchor(left)),
            Self::Away => None,
        }
    }
}
enum State {
    Queued(Item, Lang),
    Thinking(Task),
    Answer(Explanation),
    Failed(Error),
}
impl State {
    fn pending(&self) -> bool {
        matches!(self, Self::Queued(..) | Self::Thinking(_))
    }
}

impl SpicyApp {
    pub(in crate::ui::app) fn ask_question(&mut self, tree: &FsTree, path: &NodePath) {
        if !self.assistant.connected() {
            return;
        }
        let (Some(data), Some(baked), Some(item)) = (
            self.sunburst_cache.as_ref(),
            self.sunburst_baked.as_ref(),
            Item::new(tree, path, 0, true),
        ) else {
            return;
        };
        let Some(relative) = path.steps.strip_prefix(self.current.steps.as_slice()) else {
            return;
        };
        let Some(index) = data
            .segments
            .iter()
            .position(|s| matches!(s.kind, SegmentKind::Regular) && s.path.steps == relative)
        else {
            return;
        };
        let left = baked.wheel.anchor(index).x < baked.center.x;
        self.assistant.questions.add(item, index, left);
        self.ctx.request_repaint();
    }
}

impl Questions {
    fn add(&mut self, item: Item, index: usize, left: bool) {
        for q in &mut self.entries {
            q.focus = false;
        }
        if let Some(q) = self
            .entries
            .iter_mut()
            .find(|q| q.path == item.path && q.bytes == item.bytes)
        {
            // Asking again brings back the existing answer without billing
            // twice. A failed request can be retried explicitly.
            q.focus = true;
            q.collapsed = false;
            q.anchor = Anchor::Segment(index);
            if matches!(q.state, State::Failed(_)) {
                q.state = State::Queued(item, i18n::current());
            }
            return;
        }
        self.next_id += 1;
        self.entries.push(Question {
            id: self.next_id,
            path: item.path.clone(),
            bytes: item.bytes,
            anchor: Anchor::Segment(index),
            left,
            collapsed: false,
            focus: true,
            state: State::Queued(item, i18n::current()),
        });
    }

    pub fn detach(&mut self) {
        for q in &mut self.entries {
            q.anchor = Anchor::Away;
        }
    }
    // Indices are local to a chart and can be reused after navigation,
    // sorting or a rescan. Rebind only on rebuild, by full path and size.
    pub fn bind(&mut self, tree: &FsTree, current: &NodePath, data: &SunburstData) {
        if self.entries.is_empty() {
            return;
        }
        self.detach();
        let root = current.full_path(tree);
        for q in &mut self.entries {
            if q.path == root && data.root_size == q.bytes {
                q.anchor = Anchor::Hub;
            }
        }
        for (i, segment) in data.segments.iter().enumerate() {
            if !matches!(segment.kind, SegmentKind::Regular) {
                continue;
            }
            let path = combine_paths(current, &segment.path);
            let Some(node) = path.resolve(tree) else {
                continue;
            };
            let size = node.size();
            if !self.entries.iter().any(|q| q.bytes == size) {
                continue;
            }
            let full = path.full_path(tree);
            for q in &mut self.entries {
                if q.path == full && q.bytes == size {
                    q.anchor = Anchor::Segment(i);
                }
            }
        }
    }

    pub(super) fn cancel_pending(&mut self) {
        self.entries.retain(|q| !q.state.pending());
    }

    pub(super) fn poll(&mut self, ctx: &Context, agent: Option<&Connection>) {
        let mut running = 0;
        for q in &mut self.entries {
            if let State::Thinking(task) = &q.state {
                q.state = match task.rx.try_recv() {
                    Ok(Event::Done(Ok(Reply::Explained(answer)))) => State::Answer(answer),
                    Ok(Event::Done(Err(e))) => State::Failed(e),
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        State::Failed(Error::Unavailable)
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => {
                        running += 1;
                        continue;
                    }
                    _ => State::Failed(Error::InvalidAnswer),
                };
            }
        }
        let Some(agent) = agent else { return };
        // A local CLI can be a large process. Bound concurrent launches
        // without limiting how many answers the user can keep on screen.
        for q in &mut self.entries {
            if running == PARALLEL {
                break;
            }
            if matches!(q.state, State::Queued(..)) {
                let queued = std::mem::replace(&mut q.state, State::Failed(Error::Cancelled));
                if let State::Queued(item, lang) = queued {
                    q.state = State::Thinking(Task::start(
                        ctx.clone(),
                        agent.clone(),
                        Request::Explain(item),
                        lang,
                    ));
                    running += 1;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests;
