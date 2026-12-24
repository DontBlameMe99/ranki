use crate::error::{Result, SyncError};
use crate::media_db::MediaFile;
use crate::transport::{SyncMethod, SyncTransport, normalize_endpoint};
use crate::wire::SyncResponse;
use std::thread::sleep;

use rayon::iter::{
    IndexedParallelIterator, IntoParallelRefIterator,
    IntoParallelRefMutIterator, ParallelIterator,
};
use rayon::{ThreadPool, ThreadPoolBuilder};

use super::MAX_REDIRECTS;
use super::ensure_success;
use super::is_retryable_result;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredChange {
    Nothing,
    Download,
    Delete,
    Clean,
}

/// A file both copies changed keeps the server version, unless this copy has a deletion pending.
pub fn required_change(
    known: Option<&MediaFile>,
    remote_sha1: &str,
) -> RequiredChange {
    let Some(file) = known else {
        return if remote_sha1.is_empty() {
            RequiredChange::Nothing
        } else {
            RequiredChange::Download
        };
    };
    let server_deleted = remote_sha1.is_empty();
    if file.sha1.is_none() {
        return if server_deleted {
            RequiredChange::Delete
        } else {
            RequiredChange::Download
        };
    }
    if server_deleted {
        return if file.pending {
            RequiredChange::Nothing
        } else {
            RequiredChange::Delete
        };
    }
    let same = file
        .sha1
        .as_deref()
        .is_some_and(|sha1| sha1.eq_ignore_ascii_case(remote_sha1));
    match (same, file.pending) {
        (true, true) => RequiredChange::Clean,
        (true, false) => RequiredChange::Nothing,
        (false, _) => RequiredChange::Download,
    }
}
struct MediaWorker {
    transport: Box<dyn SyncTransport>,
    endpoint: String,
}

impl MediaWorker {
    fn download(&mut self, body: &[u8]) -> Result<SyncResponse> {
        let request = Request {
            method: SyncMethod::MediaDownload,
            body,
        };
        let (response, _) =
            send_transport(&mut *self.transport, &mut self.endpoint, request)?;
        Ok(response)
    }
}

pub struct MediaWorkerPool {
    pool: ThreadPool,
    workers: Vec<MediaWorker>,
}

impl MediaWorkerPool {
    pub fn new(
        workers: Vec<Box<dyn SyncTransport>>,
        endpoint: &str,
    ) -> Result<Self> {
        let media_workers = workers
            .into_iter()
            .map(|transport| MediaWorker {
                transport,
                endpoint: endpoint.to_owned(),
            })
            .collect::<Vec<_>>();
        let width = media_workers.len();
        let pool = ThreadPoolBuilder::new()
            .num_threads(width)
            .build()
            .map_err(|error| SyncError::Io(error.to_string()))?;
        Ok(Self {
            pool,
            workers: media_workers,
        })
    }

    pub const fn width(&self) -> usize {
        self.workers.len()
    }

    pub fn download_chunk(
        &mut self,
        bodies: &[Vec<u8>],
    ) -> Vec<Result<SyncResponse>> {
        let workers = &mut self.workers;
        self.pool.install(|| {
            bodies
                .par_iter()
                .zip(workers.par_iter_mut())
                .map(|(body, worker)| worker.download(body))
                .collect::<Vec<_>>()
        })
    }

    pub fn redirected_endpoint(&self, current: &str) -> Option<String> {
        self.workers
            .iter()
            .map(|worker| worker.endpoint.as_str())
            .find(|endpoint| *endpoint != current)
            .map(str::to_owned)
    }
}
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub method: SyncMethod,
    pub body: &'a [u8],
}

pub fn send_transport<T: SyncTransport + ?Sized>(
    transport: &mut T,
    endpoint: &mut String,
    request: Request<'_>,
) -> Result<(SyncResponse, bool)> {
    let starting_endpoint = endpoint.clone();
    let mut redirects = 0_u8;
    loop {
        let response = attempt_transport(transport, request)?;
        if response.status != 308 {
            ensure_success(&response, request.method)?;
            return Ok((response, *endpoint != starting_endpoint));
        }
        follow_redirect(transport, endpoint, &response)?;
        redirects = redirects.saturating_add(1);
        if redirects > MAX_REDIRECTS {
            return Err(SyncError::TooManyRedirects);
        }
    }
}

fn follow_redirect<T: SyncTransport + ?Sized>(
    transport: &mut T,
    endpoint: &mut String,
    response: &SyncResponse,
) -> Result<()> {
    let location = response.header("location").ok_or_else(|| {
        SyncError::Network("redirect response has no location".to_owned())
    })?;
    let redirected_endpoint = normalize_endpoint(location)?;
    transport.set_endpoint(&redirected_endpoint)?;
    *endpoint = redirected_endpoint;
    Ok(())
}

fn attempt_transport<T: SyncTransport + ?Sized>(
    transport: &mut T,
    request: Request<'_>,
) -> Result<SyncResponse> {
    let policy = transport.retry_policy();
    let mut attempt = 0_u8;
    let Request { method, body } = request;
    loop {
        let result = transport.call(method, body);
        let retry =
            is_retryable_result(&result, method) && attempt < policy.retries;
        if !retry {
            return result;
        }
        let delay = policy
            .backoff
            .saturating_mul(u32::from(attempt).saturating_add(1));
        sleep(delay);
        attempt = attempt.saturating_add(1);
    }
}
