//! AnkiConnect-compatible JSON-RPC server.

mod actions;
mod dispatch;
mod params;
mod queue;
mod rpc;

#[cfg(test)]
mod test_support;

use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::thread;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use tiny_http::Header;
use tiny_http::Request;
use tiny_http::Response;
use tiny_http::Server;

use crate::CliError;
use crate::CliResult;
use crate::connect::dispatch::dispatch_request;
use crate::connect::dispatch::dispatch_without_store;
use crate::connect::queue::TaskQueue;
use crate::connect::queue::Worker;
use crate::connect::rpc::MAX_BODY_BYTES;
use crate::connect::rpc::RpcResponse;
use crate::connect::rpc::parse_request;

const WORKER_COUNT: usize = 4;

pub fn bind(port: u16) -> CliResult<Server> {
    let address = ("127.0.0.1", port);
    Server::http(address).map_err(|error| {
        CliError::Message(format!("cannot listen on 127.0.0.1:{port}: {error}"))
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "the HTTP server shares the bound socket, collection, media, and scheduler"
)]
pub fn serve(
    server: &Server,
    collection: Collection,
    media_dir: &Path,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> CliResult<()> {
    let store = Arc::new(Mutex::new(collection));
    eprintln!("listening on {}", server.server_addr());
    serve_incoming(server, &store, media_dir, scheduler, math_syntax)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the HTTP server shares the collection, media, and scheduler inputs"
)]
fn serve_incoming(
    server: &Server,
    store: &Arc<Mutex<Collection>>,
    media_dir: &Path,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> CliResult<()> {
    let header =
        Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
            .map_err(|()| {
                CliError::Message(String::from("invalid HTTP header"))
            })?;
    let queue = Arc::new(TaskQueue::default());
    thread::scope(|scope| {
        for _ in 0..WORKER_COUNT {
            let worker_store = Arc::clone(store);
            let worker_media_dir = media_dir.to_path_buf();
            let worker_scheduler = scheduler.clone();
            let worker_header = header.clone();
            let worker_queue = Arc::clone(&queue);
            let worker = Worker {
                queue: worker_queue,
                store: worker_store,
                media_dir: worker_media_dir,
                scheduler: worker_scheduler,
                header: worker_header,
                math_syntax,
            };
            scope.spawn(move || worker.run());
        }
        for request in server.incoming_requests() {
            queue.push(request);
        }
        queue.close();
    });
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "response dispatch shares the server's explicit inputs"
)]
pub fn respond(
    store: &Arc<Mutex<Collection>>,
    media_dir: &Path,
    mut request: Request,
    scheduler: &FsrsScheduler,
    header: &Header,
    math_syntax: MathSyntax,
) {
    let response = read_and_dispatch(
        store,
        media_dir,
        &mut request,
        scheduler,
        math_syntax,
    );
    let body = serde_json::to_string(&response).unwrap_or_else(|error| {
        let fallback =
            RpcResponse::error(format!("cannot encode response: {error}"));
        serde_json::to_string(&fallback).unwrap_or_else(|_| {
            String::from(r#"{"result":null,"error":"cannot encode response"}"#)
        })
    });
    let _ = request
        .respond(Response::from_string(body).with_header(header.clone()));
}

#[expect(
    clippy::too_many_arguments,
    reason = "request dispatch shares the server's explicit inputs"
)]
fn read_and_dispatch(
    store: &Arc<Mutex<Collection>>,
    media_dir: &Path,
    request: &mut Request,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> RpcResponse {
    let mut body = Vec::new();
    let limit = u64::try_from(MAX_BODY_BYTES).unwrap_or(u64::MAX);
    if let Err(error) = request
        .as_reader()
        .take(limit.saturating_add(1))
        .read_to_end(&mut body)
    {
        return RpcResponse::error(format!("cannot read request: {error}"));
    }
    if body.len() > MAX_BODY_BYTES {
        return RpcResponse::error(format!(
            "request body too large (limit {MAX_BODY_BYTES} bytes)"
        ));
    }
    let request = match parse_request(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if let Some(result) = dispatch_without_store(&request.action) {
        return result.map_or_else(RpcResponse::error, RpcResponse::ok);
    }
    // Recover a poisoned lock instead of failing every later request, and
    // turn a dispatch panic into an error response so the worker lives on.
    let mut guard = store.lock().unwrap_or_else(PoisonError::into_inner);
    catch_unwind(AssertUnwindSafe(|| {
        dispatch_request(
            &mut guard,
            media_dir,
            &request,
            scheduler,
            math_syntax,
        )
    }))
    .unwrap_or_else(|_| RpcResponse::error("request failed"))
}
