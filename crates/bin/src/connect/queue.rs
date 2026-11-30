//! Request queue and the worker threads that answer it.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::PoisonError;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use tiny_http::Header;
use tiny_http::Request;

use crate::connect::respond;

#[derive(Default)]
pub struct TaskQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
}

#[derive(Default)]
struct QueueState {
    tasks: VecDeque<Request>,
    closed: bool,
}

pub struct Worker {
    pub queue: Arc<TaskQueue>,
    pub store: Arc<Mutex<Collection>>,
    pub media_dir: PathBuf,
    pub scheduler: FsrsScheduler,
    pub header: Header,
    pub math_syntax: MathSyntax,
}

impl Worker {
    pub fn run(self) {
        while let Some(request) = self.queue.pop() {
            respond(
                &self.store,
                &self.media_dir,
                request,
                &self.scheduler,
                &self.header,
                self.math_syntax,
            );
        }
    }
}

impl TaskQueue {
    pub fn push(&self, request: Request) {
        let mut state =
            self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.tasks.push_back(request);
        drop(state);
        self.ready.notify_one();
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the queue wait loop keeps its lock guard in one place"
    )]
    pub fn pop(&self) -> Option<Request> {
        let mut state =
            self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match state.tasks.pop_front() {
                Some(request) => return Some(request),
                None if state.closed => return None,
                None => {}
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn close(&self) {
        let mut state =
            self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        drop(state);
        self.ready.notify_all();
    }
}
