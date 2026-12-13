//! Collection writes on a worker thread, so an action on many cards never
//! holds a frame.
//!
//! A job runs against the collection file the window opened, one after the
//! other, so two actions never race and an undo runs behind the write it
//! reverses. The window shows the change it asked for at once and reads the
//! truth when the job reports back. A job still owed when the window closes is
//! cut short, so a bulk write can stop partway.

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

/// Cards an undo restore failed to put back, with their session snapshots.
pub type RetryCards = (Vec<Card>, Vec<Card>);

/// What a finished write tells the window.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag marks one kind of report a write can carry"
)]
pub struct Outcome {
    /// The cards the write changed, which leave the review session.
    pub cards: Vec<Id>,
    /// The cards the write put back, which return to the review session.
    pub restored: Vec<Card>,
    /// The notes the write changed, so a staged one renders again.
    pub notes: Vec<Id>,
    /// The cards' state before the write, for Ctrl Z.
    pub before: Vec<Card>,
    /// The tags each note had before the write, for Ctrl Z.
    pub tags: Vec<(Id, Vec<String>)>,
    /// What a removal deleted, for Ctrl Z.
    pub removed: Option<RemovedCards>,
    /// The media a removal moved to the trash, for Ctrl Z.
    pub pruned: Vec<ranki_format::PrunedMedia>,
    /// Whether the write reshaped the cards, so no entry describes them.
    pub reshaped: bool,
    /// A review log the write created, by card, so its undo entry can name it.
    pub log: Option<(Id, Id)>,
    /// A deck the write created, which the window selects when it reports.
    pub select_deck: Option<Id>,
    /// A note type the write created, which the window edits when it reports.
    pub select_model: Option<Id>,
    /// The draft the note-type editor held when a creation was submitted,
    /// so its selection applies only if nobody moved on since.
    pub model_from: Option<NoteModel>,
    /// A deck the write gathered for study, with the review generation that
    /// asked for it, which the window opens on report if still current.
    pub study: Option<(Id, u64)>,
    /// The note this write saved, so the form clears on success and an
    /// edit reopens on failure. Set by add-card saves only.
    pub saved: Option<Id>,
    /// What the add form held at submit, so it only clears when nobody
    /// touched it since. Set by add-card saves only.
    pub saved_draft: Option<SavedDraft>,
    /// A deck whose saved retention changed, so the window asks about
    /// rescheduling it when the write succeeds.
    pub reschedule: Option<Id>,
    /// A review undo this write failed to land, so the session takes its
    /// stage and counters back. Set by review undo writes only.
    pub undo_back: Option<UndoBack>,
    /// A grade this write failed to land, so the session stops counting
    /// it and offers the card again. Set by review grades only.
    pub grade_failed: Option<FailedGrade>,
    /// Whether a review undo write landed, releasing its in-flight guard.
    pub undo_landed: bool,
    /// Why the write stopped, if it did.
    pub error: Option<StoreError>,
    /// The verb phrase a failure reports, as in "Could not {failed}: …".
    /// Browse writes leave it unset and read as saving the change.
    pub failed: Option<&'static str>,
    /// What the window reloads once this write reports.
    pub after: AfterWrite,
    /// Cards an undo restore failed to put back, with their session
    /// snapshots, so Ctrl Z can retry only those. Set by restore writes.
    pub retry: Option<RetryCards>,
    /// The message the write reports, worked out from what it changed.
    pub toast: Option<(ToastKind, String)>,
}

impl Outcome {
    /// A write that stopped on `error`, reported as `failed`.
    pub fn failed(error: StoreError, failed: &'static str) -> Self {
        Self {
            error: Some(error),
            failed: Some(failed),
            ..Self::default()
        }
    }

    /// A write that landed and reports `message` under `kind`.
    pub fn toast(kind: ToastKind, message: String) -> Self {
        Self {
            toast: Some((kind, message)),
            ..Self::default()
        }
    }
}

/// A review undo a failed write must give back: the card it staged again,
/// what reversing it wound down, and the entry it spent.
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

/// A grade a failed write must give back: the card as it was, what
/// answering it counted, and the session that counted it.
pub struct FailedGrade {
    pub generation: u64,
    pub card: Card,
    pub rating: Rating,
    pub spent: f64,
}
/// What the window reads back once a write reports. A session write is a
/// review grade: the session already shows its result, so only the
/// collection stamp moves. The rest reload the cached decks and models,
/// then the screen the write belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfterWrite {
    /// A browse write: reload, and re-read the table when it is showing.
    #[default]
    Collection,
    Decks,
    Tags,
    NoteTypes,
    Session,
}
/// A store operation the queue runs away from the window thread.
pub type Job = Box<dyn FnOnce(&mut dyn Store) -> Outcome + Send>;

/// The window's writes, run on a worker or, in a test, where they are asked
/// for.
pub struct Queue {
    mode: Mode,
}

enum Mode {
    /// The write lands before the call returns, so a test that asserts on the
    /// collection right after an action sees it.
    Inline,
    /// The write runs on a worker thread that opens the collection itself.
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
    /// Writes that land on the caller's store, for the behavior tests.
    #[must_use]
    pub const fn inline() -> Self {
        Self { mode: Mode::Inline }
    }

    /// Writes that run beside the window, on the collection file at `path`.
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

    /// Runs `job` now and hands back what it did, or hands it to the worker
    /// and hands back `None`.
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

    /// Takes one finished write, in the order the writes ran.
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
        // A write stays owed until the window reads its report, so no action
        // sees the entry of the write before it while this one is unapplied.
        threaded.shared.pending.fetch_sub(1, Ordering::SeqCst);
        Some(outcome)
    }

    /// How many writes are still owed, counting one the window has not read
    /// the report of yet.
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
    /// Hands `job` to the worker, starting it on the first write.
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
/// The error a write reports when the worker is not there to run it.
fn stopped(reason: &str) -> StoreError {
    StoreError::Backend(String::from(reason))
}

/// Runs the jobs one after another until the window drops its queue.
fn run(mut store: ReopeningCollection, jobs: &Receiver<Job>, shared: &Shared) {
    for job in jobs {
        // One connection for the whole write: the calls inside are the cost,
        // not opening and closing the collection around each of them.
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
