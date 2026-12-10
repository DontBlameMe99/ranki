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
    path: &Path,
    media_dir: &Path,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> CliResult<()> {
    let store = Arc::new(Mutex::new(Collection::open(path)?));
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

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::io::Write;
    use std::net::TcpStream;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use ranki_model::MathSyntax;
    use serde_json::Value;
    use serde_json::json;
    use tiny_http::Server;
    use tiny_http::TestRequest;

    use crate::connect::rpc::MAX_BODY_BYTES;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::scheduler;

    #[test]
    fn oversized_request_bodies_are_rejected() {
        let (_dir, raw_store) = fixture();
        let body: &'static str = Box::leak(
            "x".repeat(MAX_BODY_BYTES.saturating_add(1))
                .into_boxed_str(),
        );
        let mut request: tiny_http::Request =
            TestRequest::new().with_body(body).into();
        let store = Arc::new(Mutex::new(raw_store));
        let response = super::read_and_dispatch(
            &store,
            media(),
            &mut request,
            &scheduler(),
            MathSyntax::Latex,
        );
        assert!(response.error.unwrap_or_default().contains("too large"));
        assert_eq!(response.result, Value::Null);
    }

    struct StopServer<'a> {
        server: &'a Server,
        stalled: Option<TcpStream>,
    }

    impl Drop for StopServer<'_> {
        fn drop(&mut self) {
            drop(self.stalled.take());
            self.server.unblock();
        }
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the concurrency test drives two clients inside a scoped server thread"
    )]
    #[test]
    fn stalled_request_body_does_not_block_other_clients() {
        let (_dir, raw_store) = fixture();
        let store = Arc::new(Mutex::new(raw_store));
        let server = Server::http(("127.0.0.1", 0)).unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let scheduler = scheduler();

        thread::scope(|scope| {
            let runner = scope.spawn(|| {
                super::serve_incoming(
                    &server,
                    &store,
                    media(),
                    &scheduler,
                    MathSyntax::Latex,
                )
            });

            let mut stop = StopServer {
                server: &server,
                stalled: None,
            };
            let mut stalled = TcpStream::connect(addr).unwrap();
            stalled
                .write_all(
                    b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4096\r\n\r\n",
                )
                .unwrap();
            stop.stalled = Some(stalled);
            thread::sleep(Duration::from_millis(100));

            let body = r#"{"action":"version","version":6}"#;
            let request = format!(
                "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            for _ in 0..6 {
                let mut client = TcpStream::connect(addr).unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                client.write_all(request.as_bytes()).unwrap();

                let mut received = Vec::new();
                let mut buffer = [0u8; 256];
                while !String::from_utf8_lossy(&received)
                    .contains("\"result\":6")
                {
                    let count = client.read(&mut buffer).unwrap();
                    assert!(count > 0, "connection closed before a response");
                    received.extend_from_slice(&buffer[..count]);
                }
            }

            drop(stop);
            assert!(runner.join().unwrap().is_ok());
        });
    }

    #[test]
    fn version_answers_while_a_store_action_waits_for_the_collection() {
        let (_dir, raw_store) = fixture();
        let store = Arc::new(Mutex::new(raw_store));
        let scheduler = scheduler();
        let (locked_tx, locked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let holder_store = Arc::clone(&store);
        let holder = thread::spawn(move || {
            let _guard = holder_store.lock().unwrap();
            locked_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        locked_rx.recv().unwrap();

        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let finder_store = Arc::clone(&store);
        let finder_scheduler = scheduler.clone();
        let finder = thread::spawn(move || {
            let mut request: tiny_http::Request = TestRequest::new()
                .with_body(
                    r#"{"action":"findCards","version":6,"params":{"query":""}}"#,
                )
                .into();
            started_tx.send(()).unwrap();
            let response = super::read_and_dispatch(
                &finder_store,
                media(),
                &mut request,
                &finder_scheduler,
                MathSyntax::Latex,
            );
            done_tx.send(response).unwrap();
        });
        started_rx.recv().unwrap();

        let mut version_request: tiny_http::Request = TestRequest::new()
            .with_body(r#"{"action":"version","version":6}"#)
            .into();
        let version = super::read_and_dispatch(
            &store,
            media(),
            &mut version_request,
            &scheduler,
            MathSyntax::Latex,
        );
        assert_eq!(version.error, None);
        assert_eq!(version.result, json!(6));
        assert!(
            done_rx.try_recv().is_err(),
            "findCards finished while the collection lock was held"
        );

        release_tx.send(()).unwrap();
        holder.join().unwrap();
        let found = done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        finder.join().unwrap();
        assert_eq!(found.error, None);
    }
}
