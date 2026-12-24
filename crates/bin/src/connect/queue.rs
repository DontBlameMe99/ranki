use std::collections::VecDeque;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::PoisonError;

use tiny_http::Request;

const MAX_QUEUED_REQUESTS: usize = 64;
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

impl TaskQueue {
    pub fn push(&self, request: Request) {
        let mut state =
            self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.tasks.len() >= MAX_QUEUED_REQUESTS {
            return;
        }
        state.tasks.push_back(request);
        drop(state);
        self.ready.notify_one();
    }

    pub fn pop(&self) -> Option<Request> {
        pop_request(self)
    }

    pub fn close(&self) {
        let mut state =
            self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        drop(state);
        self.ready.notify_all();
    }
}

fn pop_request(queue: &TaskQueue) -> Option<Request> {
    let mut state = queue.state.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if let Some(request) = state.tasks.pop_front() {
            return Some(request);
        }
        if state.closed {
            return None;
        }
        state = queue
            .ready
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
}
