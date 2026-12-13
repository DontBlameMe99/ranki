use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use ranki_model::{
    Card, Id, NoteModel, Rating, RemovedCards, Store, StoreError,
};
use ranki_storage::ReopeningCollection;

use crate::add_card::SavedDraft;
use crate::app::ToastKind;

pub type RetryCards = (Vec<Card>, Vec<Card>);

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag marks one kind of report a write can carry"
)]
pub struct Outcome {
    pub cards: Vec<Id>,
    pub restored: Vec<Card>,
    pub notes: Vec<Id>,
    pub before: Vec<Card>,
    pub tags: Vec<(Id, Vec<String>)>,
    pub removed: Option<RemovedCards>,
    pub pruned: Vec<ranki_format::PrunedMedia>,
    pub reshaped: bool,
    pub log: Option<(Id, Id)>,
    pub select_deck: Option<Id>,
    pub select_model: Option<Id>,
    pub model_from: Option<NoteModel>,
    pub study: Option<(Id, u64)>,
    pub saved: Option<Id>,
    pub saved_draft: Option<SavedDraft>,
    pub reschedule: Option<Id>,
    pub undo_back: Option<UndoBack>,
    pub grade_failed: Option<FailedGrade>,
    pub undo_landed: bool,
    pub error: Option<StoreError>,
    pub failed: Option<&'static str>,
    pub after: AfterWrite,
    pub retry: Option<RetryCards>,
    pub toast: Option<(ToastKind, String)>,
}

impl Outcome {
    pub fn failed(error: StoreError, failed: &'static str) -> Self {
        Self {
            error: Some(error),
            failed: Some(failed),
            ..Self::default()
        }
    }

    pub fn toast(kind: ToastKind, message: String) -> Self {
        Self {
            toast: Some((kind, message)),
            ..Self::default()
        }
    }
}

pub enum UndoBack {
    Grade {
        card: Card,
        revlog_id: Id,
        rating: Rating,
        spent: f64,
        generation: u64,
    },
    SetAside {
        card: Card,
        spent: f64,
        generation: u64,
    },
}

pub struct FailedGrade {
    pub generation: u64,
    pub card: Card,
    pub rating: Rating,
    pub spent: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfterWrite {
    #[default]
    Collection,
    Decks,
    Tags,
    NoteTypes,
    Session,
}
pub type Job = Box<dyn FnOnce(&mut dyn Store) -> Outcome + Send>;

pub struct Queue {
    mode: Mode,
}

enum Mode {
    Inline,
    Threaded(Threaded),
}

struct Threaded {
    path: PathBuf,
    shared: Arc<Shared>,
    jobs: Option<Sender<Job>>,
}

#[derive(Default)]
struct Shared {
    done: Mutex<VecDeque<Outcome>>,
    pending: AtomicUsize,
}

impl Default for Queue {
    fn default() -> Self {
        Self::inline()
    }
}

impl Queue {
    #[must_use]
    pub const fn inline() -> Self {
        Self { mode: Mode::Inline }
    }

    #[must_use]
    pub fn background(path: &Path) -> Self {
        Self {
            mode: Mode::Threaded(Threaded {
                path: path.to_path_buf(),
                shared: Arc::default(),
                jobs: None,
            }),
        }
    }

    pub fn submit(
        &mut self,
        store: &mut dyn Store,
        job: Job,
    ) -> Option<Outcome> {
        let Mode::Threaded(threaded) = &mut self.mode else {
            return Some(job(store));
        };
        match threaded.send(job) {
            Ok(()) => None,
            Err(error) => Some(Outcome {
                error: Some(error),
                ..Outcome::default()
            }),
        }
    }

    pub fn poll(&self) -> Option<Outcome> {
        let Mode::Threaded(threaded) = &self.mode else {
            return None;
        };
        let mut done = threaded
            .shared
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = done.pop_front()?;
        threaded.shared.pending.fetch_sub(1, Ordering::SeqCst);
        Some(outcome)
    }

    #[must_use]
    pub fn pending(&self) -> usize {
        match &self.mode {
            Mode::Inline => 0,
            Mode::Threaded(threaded) => {
                threaded.shared.pending.load(Ordering::SeqCst)
            }
        }
    }
}

impl Threaded {
    fn send(&mut self, job: Job) -> Result<(), StoreError> {
        if self.jobs.is_none() {
            let jobs = self
                .start()
                .ok_or_else(|| stopped("cannot start the write worker"))?;
            self.jobs = Some(jobs);
        }
        let jobs = self
            .jobs
            .as_ref()
            .ok_or_else(|| stopped("the write worker stopped"))?;
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        jobs.send(job).map_err(|_| {
            self.shared.pending.fetch_sub(1, Ordering::SeqCst);
            stopped("the write worker stopped")
        })
    }

    fn start(&self) -> Option<Sender<Job>> {
        let (jobs, work) = mpsc::channel::<Job>();
        let store = ReopeningCollection::new(&self.path);
        let shared = Arc::clone(&self.shared);
        thread::Builder::new()
            .name(String::from("ranki-write"))
            .spawn(move || run(store, &work, &shared))
            .ok()
            .map(|_| jobs)
    }
}
fn stopped(reason: &str) -> StoreError {
    StoreError::Backend(String::from(reason))
}

fn run(mut store: ReopeningCollection, jobs: &Receiver<Job>, shared: &Shared) {
    for job in jobs {
        let _ = store.begin_session();
        let outcome = catch_unwind(AssertUnwindSafe(|| job(&mut store)))
            .unwrap_or_else(|_| Outcome {
                error: Some(StoreError::Backend(String::from(
                    "the write stopped unexpectedly",
                ))),
                ..Outcome::default()
            });
        store.end_session();
        shared
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(outcome);
    }
}
