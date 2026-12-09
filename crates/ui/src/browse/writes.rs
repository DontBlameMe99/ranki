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

use ranki_model::{Card, Id, RemovedCards, Store, StoreError};
use ranki_storage::ReopeningCollection;

use crate::app::ToastKind;

/// What a finished write tells the window.
#[derive(Default)]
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
    /// The message the write reports, worked out from what it changed.
    pub toast: Option<(ToastKind, String)>,
    /// Why the write stopped, if it did.
    pub error: Option<StoreError>,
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

    /// How many finished writes wait for the window to read their report.
    #[cfg(test)]
    pub fn queued(&self) -> usize {
        let Mode::Threaded(threaded) = &self.mode else {
            return 0;
        };
        threaded
            .shared
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use ranki_model::{Id, NewNote, StockModelKind, Store};
    use ranki_storage::Collection;

    use super::{Job, Outcome, Queue};

    /// A collection holding one note, and the card the note made.
    fn seeded() -> (tempfile::TempDir, PathBuf, Id) {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let card = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: deck.id,
                fields: vec![String::from("front"), String::from("back")],
                tags: Vec::new(),
            })
            .expect("add")
            .first()
            .copied()
            .expect("one card");
        let note = store.card(card).expect("card").expect("card").note_id;
        (directory, path, note)
    }

    #[test]
    fn a_background_write_lands_on_the_worker() {
        let (_directory, path, note) = seeded();
        let mut queue = Queue::background(&path);
        let mut window = Collection::open(&path).expect("open");
        let job: Job = Box::new(move |store| tag_note(store, note));
        assert!(
            queue.submit(&mut window, job).is_none(),
            "a background write hands the job over instead of running it"
        );
        let outcome = wait(&queue);
        assert!(outcome.error.is_none(), "{:?}", outcome.error);
        assert_eq!(queue.pending(), 0);
        let reopened = Collection::open(&path).expect("open");
        assert_eq!(
            reopened.note(note).expect("note").expect("note").tags,
            vec![String::from("bulk")]
        );
    }

    /// Tags one note, as a bulk write's job does.
    fn tag_note(store: &mut dyn Store, note: Id) -> Outcome {
        Outcome {
            error: store
                .edit_note_tags(&[note], &[String::from("bulk")], &[])
                .err(),
            ..Outcome::default()
        }
    }

    #[test]
    fn an_unread_outcome_still_counts_as_owed() {
        let (_directory, path, note) = seeded();
        let mut queue = Queue::background(&path);
        let mut window = Collection::open(&path).expect("open");
        let finished = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&finished);
        let job: Job = Box::new(move |store| {
            let outcome = tag_note(store, note);
            flag.store(true, Ordering::SeqCst);
            outcome
        });
        assert!(queue.submit(&mut window, job).is_none());
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(20))
            .expect("deadline");
        while queue.queued() == 0 {
            assert!(Instant::now() < deadline, "the report never arrived");
            thread::sleep(Duration::from_millis(2));
        }
        assert!(finished.load(Ordering::SeqCst), "the job ran");
        assert_eq!(
            queue.pending(),
            1,
            "a report the window has not read still counts as owed"
        );
        let outcome = wait(&queue);
        assert!(outcome.error.is_none(), "{:?}", outcome.error);
        assert_eq!(queue.pending(), 0);
    }

    /// Waits for the worker to finish the next write.
    fn wait(queue: &Queue) -> Outcome {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(20))
            .expect("deadline");
        let mut outcome = None;
        while outcome.is_none() {
            assert!(Instant::now() < deadline, "the write never finished");
            outcome = queue.poll();
            thread::sleep(Duration::from_millis(5));
        }
        outcome.unwrap_or_default()
    }
}
