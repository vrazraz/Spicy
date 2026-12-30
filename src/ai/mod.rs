//! On-demand, metadata-only analysis. No operation here can remove an item.
mod provider;
mod review;
#[cfg(windows)]
mod windows;
pub(crate) use provider::{detect, Agent, Connection};
pub(crate) use review::{Explanation, Item, Report, BATCH};

use crate::i18n::Lang;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Cancelled,
    Timeout,
    InvalidAddress,
    InvalidModel,
    Start,
    NoLogin,
    Limit,
    Unavailable,
    InvalidAnswer,
    NoModel,
    TooLarge,
    Elevation,
}

pub type Result<T> = std::result::Result<T, Error>;

pub enum Request {
    Connect,
    Explain(Item),
    Review(Vec<Item>),
}

pub enum Reply {
    Connected(Connection),
    Explained(Explanation),
    Reviewed(Report),
}

pub enum Event {
    Progress(usize, usize),
    Done(Result<Reply>),
}

pub struct Task {
    pub rx: Receiver<Event>,
    cancel: Arc<Cancellation>,
}
// Each question owns its HTTP pool. Closing one connection must never
// interrupt another question, a connection test or a chart review.
#[derive(Default)]
struct Cancellation {
    stopped: AtomicBool,
    client: OnceLock<ureq::Agent>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.stopped.store(true, Ordering::Release);
        if let Some(client) = self.cancel.client.get() {
            client.clone().shutdown();
        }
    }
}
impl Task {
    pub fn start(ctx: egui::Context, mut agent: Connection, request: Request, lang: Lang) -> Self {
        let (tx, rx) = unbounded();
        let cancel = Arc::new(Cancellation::default());
        let task = Self {
            rx,
            cancel: cancel.clone(),
        };
        std::thread::spawn(move || {
            let work = Worker { tx, ctx, cancel };
            let output = match request {
                Request::Connect => agent.connect(&work).map(|_| Reply::Connected(agent)),
                Request::Explain(item) => {
                    review::explain(&item, lang, |prompt| agent.ask(prompt, &work))
                        .map(Reply::Explained)
                }
                Request::Review(items) => review::review(
                    &items,
                    lang,
                    |prompt| agent.ask(prompt, &work),
                    |i, n| work.post(Event::Progress(i, n)),
                )
                .map(Reply::Reviewed),
            };
            work.post(Event::Done(output));
        });
        task
    }
}
struct Worker {
    tx: Sender<Event>,
    ctx: egui::Context,
    cancel: Arc<Cancellation>,
}
impl Worker {
    fn check(&self) -> Result<()> {
        if self.cancel.stopped.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
    fn post(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}
