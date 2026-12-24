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
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::thread;
use std::thread::Scope;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_model::Settings;
use ranki_storage::Collection;
use tiny_http::Header;
use tiny_http::Request;
use tiny_http::Response;
use tiny_http::Server;

use crate::CliError;
use crate::CliResult;
use crate::connect::actions::ActionContext;
use crate::connect::dispatch::dispatch_request;
use crate::connect::dispatch::dispatch_without_store;
use crate::connect::queue::TaskQueue;
use crate::connect::rpc::MAX_BODY_BYTES;
use crate::connect::rpc::RpcResponse;
use crate::connect::rpc::parse_request;
use crate::store::open_or_create;

const WORKER_COUNT: usize = 4;

pub fn bind(port: u16) -> CliResult<Server> {
    let address = ("127.0.0.1", port);
    Server::http(address).map_err(|error| {
        CliError::Message(format!("cannot listen on 127.0.0.1:{port}: {error}"))
    })
}

fn encode_failure(error: &serde_json::Error) -> String {
    let fallback =
        RpcResponse::error(format!("cannot encode response: {error}"));
    serde_json::to_string(&fallback).unwrap_or_else(|_| {
        String::from(r#"{"result":null,"error":"cannot encode response"}"#)
    })
}

pub struct Api {
    store: Arc<Mutex<Option<Collection>>>,
    collection_path: PathBuf,
    media_dir: PathBuf,
    scheduler: FsrsScheduler,
    math_syntax: MathSyntax,
}

impl Api {
    pub fn new(
        collection_path: PathBuf,
        settings: &Settings,
        scheduler: FsrsScheduler,
    ) -> Self {
        Self {
            store: Arc::new(Mutex::new(None)),
            collection_path,
            media_dir: settings.paths.media_dir.clone(),
            scheduler,
            math_syntax: settings.math_syntax,
        }
    }

    pub fn serve(self, server: &Server) -> CliResult<()> {
        let api = Arc::new(self);
        eprintln!("listening on {}", server.server_addr());
        let header =
            Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                .map_err(|()| {
                    CliError::Message(String::from("invalid HTTP header"))
                })?;
        let queue = Arc::new(TaskQueue::default());
        thread::scope(|scope| {
            let workers = WorkerContext {
                queue: Arc::clone(&queue),
                api,
                header,
            };
            spawn_workers(scope, &workers);
            accept_requests(server, &queue);
        });
        Ok(())
    }

    fn respond(&self, mut request: Request, header: &Header) {
        let response = self.read_and_dispatch(&mut request);
        let body = serde_json::to_string(&response)
            .unwrap_or_else(|error| encode_failure(&error));
        let _ = request
            .respond(Response::from_string(body).with_header(header.clone()));
    }

    fn read_and_dispatch(&self, request: &mut Request) -> RpcResponse {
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
        let mut guard =
            self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            let opened = match open_or_create(&self.collection_path) {
                Ok(opened) => opened,
                Err(error) => return RpcResponse::error(format!("{error}")),
            };
            *guard = Some(opened);
        }
        let Some(store) = guard.as_mut() else {
            return RpcResponse::error("collection is not open");
        };
        catch_unwind(AssertUnwindSafe(|| {
            let mut context = ActionContext {
                store,
                media_dir: &self.media_dir,
                scheduler: &self.scheduler,
                math_syntax: self.math_syntax,
            };
            dispatch_request(&mut context, &request)
        }))
        .unwrap_or_else(|_| RpcResponse::error("request failed"))
    }
}

struct WorkerContext {
    queue: Arc<TaskQueue>,
    api: Arc<Api>,
    header: Header,
}

fn spawn_workers<'scope>(
    scope: &'scope Scope<'scope, '_>,
    workers: &WorkerContext,
) {
    for _ in 0..WORKER_COUNT {
        let q = Arc::clone(&workers.queue);
        let a = Arc::clone(&workers.api);
        let h = workers.header.clone();
        scope.spawn(move || run_worker(&q, &a, &h));
    }
}

fn run_worker(queue: &TaskQueue, api: &Api, header: &Header) {
    while let Some(request) = queue.pop() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            api.respond(request, header);
        }));
    }
}

fn accept_requests(server: &Server, queue: &TaskQueue) {
    for request in server.incoming_requests() {
        queue.push(request);
    }
    queue.close();
}
