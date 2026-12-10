//! Built-in MCP stdio server over the same store the CLI uses.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "rmcp's tool_handler macro generates async ServerHandler methods"
)]

mod error;
mod inputs;
#[cfg(test)]
mod tests;
mod tools;
mod views;

use std::fs;
use std::future::Future as _;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(test)]
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use ranki_core::FsrsScheduler;
use ranki_model::DataPaths;
use ranki_storage::Collection;
use rmcp::ErrorData;
use rmcp::RoleServer;
use rmcp::ServiceExt;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::CacheScope;
use rmcp::model::CallToolRequestParams;
use rmcp::model::CallToolResponse;
use rmcp::model::ListToolsResult;
use rmcp::model::PaginatedRequestParams;
use rmcp::model::ProtocolVersion;
use rmcp::model::ResultType;
use rmcp::model::Tool;
use rmcp::service::RequestContext;
use rmcp::tool_handler;
use rmcp::transport::stdio;
use tokio::runtime::Builder;
use tokio::runtime::Handle;
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;

use crate::CliError;
use crate::CliResult;
use crate::store;

use self::error::ToolError;
use self::inputs::validate_path;

const MAX_BLOCKING_TOOLS: usize = 4;

#[derive(Clone)]
struct RankiMcp {
    collection: Arc<Mutex<Collection>>,
    paths: Arc<DataPaths>,
    root: Arc<Path>,
    scheduler: Arc<FsrsScheduler>,
    math_syntax: ranki_model::MathSyntax,
    blocking: Arc<Semaphore>,
    #[cfg(test)]
    package_gate: Option<Arc<PackageGate>>,
}

#[cfg(test)]
struct PackageGate {
    state: Mutex<(usize, bool)>,
    changed: Condvar,
}

#[cfg(test)]
impl PackageGate {
    fn wait(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = state.0.saturating_add(1);
        self.changed.notify_all();
        while !state.1 {
            state = self.changed.wait(state).unwrap();
        }
    }

    fn open(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}

#[cfg(test)]
impl Drop for PackageGate {
    fn drop(&mut self) {
        self.open();
    }
}

impl RankiMcp {
    #[expect(
        clippy::too_many_arguments,
        reason = "the server owns the store, paths, scheduler, and math syntax"
    )]
    fn new(
        collection: Collection,
        paths: DataPaths,
        scheduler: FsrsScheduler,
        math_syntax: ranki_model::MathSyntax,
    ) -> Self {
        let parent =
            paths.collection.parent().unwrap_or_else(|| Path::new("."));
        let root =
            fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        Self {
            collection: Arc::new(Mutex::new(collection)),
            paths: Arc::new(paths),
            root: Arc::from(root),
            scheduler: Arc::new(scheduler),
            math_syntax,
            blocking: Arc::new(Semaphore::new(MAX_BLOCKING_TOOLS)),
            #[cfg(test)]
            package_gate: None,
        }
    }

    fn store(&self) -> MutexGuard<'_, Collection> {
        self.collection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, raw: &str) -> Result<PathBuf, ToolError> {
        let relative = validate_path(raw)?;
        let candidate = self.root.join(relative);
        let parent = candidate
            .parent()
            .ok_or_else(|| ToolError::call("path has no parent directory"))?;
        let canonical_parent = parent.canonicalize().map_err(|error| {
            ToolError::call(format!("cannot resolve path: {error}"))
        })?;
        let name = candidate
            .file_name()
            .ok_or_else(|| ToolError::call("path must name a file"))?;
        let resolved = canonical_parent.join(name);
        if !resolved.starts_with(&*self.root) {
            return Err(ToolError::call(
                "path is outside the collection directory",
            ));
        }
        if fs::symlink_metadata(&resolved)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(ToolError::call(format!(
                "package path must not be a symlink: {raw}"
            )));
        }
        Ok(resolved)
    }
}

/// Runs one blocking tool job. A panicking tool answers with an error
/// instead of taking the blocking worker (and the server) down with it.
fn guarded_job<F, T>(server: &RankiMcp, job: F) -> Result<T, ToolError>
where
    F: FnOnce(&RankiMcp) -> Result<T, ToolError>,
{
    catch_unwind(AssertUnwindSafe(|| job(server)))
        .unwrap_or_else(|_| Err(ToolError::call("tool failed")))
}
fn needs_blocking(name: &str) -> bool {
    matches!(name, "import_apkg" | "export_apkg")
}
impl RankiMcp {
    async fn run_blocking<F, T>(&self, job: F) -> Result<T, ToolError>
    where
        F: FnOnce(&Self) -> Result<T, ToolError> + Send + 'static,
        T: Send + 'static,
    {
        let permit: OwnedSemaphorePermit = Arc::clone(&self.blocking)
            .acquire_owned()
            .await
            .map_err(|_| ToolError::call("tool worker shut down"))?;
        let server = self.clone();
        spawn_blocking(move || {
            let _permit = permit;
            guarded_job(&server, job)
        })
        .await
        .map_err(|error| {
            ToolError::call(format!("tool worker failed: {error}"))
        })?
    }
}
/// The one tool router. The macro-generated `list_tools` rebuilds a
/// router per request, schemas included; every handler goes through
/// this cache instead.
fn shared_router() -> &'static ToolRouter<RankiMcp> {
    static ROUTER: OnceLock<ToolRouter<RankiMcp>> = OnceLock::new();
    ROUTER.get_or_init(RankiMcp::tool_router)
}

#[tool_handler(
    name = "Ranki",
    instructions = "Ranki manages an Anki-compatible collection. Use list_models to find note types, due_cards to study, and confirm: true for writes. Package paths are relative to the collection directory."
)]
impl rmcp::ServerHandler for RankiMcp {
    #[expect(
        clippy::excessive_nesting,
        reason = "the blocking branch and the guarded first poll stay together"
    )]
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let router = shared_router();
        if needs_blocking(request.name.as_ref()) {
            let job = move |server: &Self| {
                let call = ToolCallContext::new(server, request, context);
                Handle::current()
                    .block_on(router.call(call))
                    .map_err(ToolError::Protocol)
            };
            match self.run_blocking(job).await {
                Ok(result) => Ok(result),
                Err(error) => error.into_call_tool_result(),
            }
        } else {
            // Lightweight tools run inline. Their bodies are synchronous,
            // so the first poll normally completes the call: poll once
            // inside catch_unwind so a panicking tool answers with an
            // error instead of ending the server. A future that pends
            // resumes on the normal await path.
            let call = ToolCallContext::new(self, request, context);
            let mut future = Box::pin(router.call(call));
            // The poll context drops at the end of this block, before
            // any await below.
            let first = {
                let waker = Waker::noop();
                let mut poll_context = Context::from_waker(waker);
                catch_unwind(AssertUnwindSafe(|| {
                    future.as_mut().poll(&mut poll_context)
                }))
            };
            let result = match first {
                Err(_) => {
                    return ToolError::call("tool failed")
                        .into_call_tool_result();
                }
                Ok(Poll::Ready(ready)) => ready,
                Ok(Poll::Pending) => future.await,
            };
            match result {
                Ok(answered) => Ok(answered),
                Err(error) => {
                    ToolError::Protocol(error).into_call_tool_result()
                }
            }
        }
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools: shared_router().list_all(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Public),
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        shared_router().get(name).cloned()
    }
}

pub fn serve(
    paths: &DataPaths,
    scheduler: FsrsScheduler,
    math_syntax: ranki_model::MathSyntax,
) -> CliResult<()> {
    let collection = store::open_or_create(&paths.collection)?;
    let path = fs::canonicalize(&paths.collection).map_err(|error| {
        CliError::Message(format!(
            "collection not found: {}: {error}",
            paths.collection.display()
        ))
    })?;
    let resolved_paths = DataPaths {
        collection: path,
        ..paths.clone()
    };
    let runtime = Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .max_blocking_threads(MAX_BLOCKING_TOOLS)
        .build()
        .map_err(|error| CliError::Message(error.to_string()))?;
    let result = runtime.block_on(async move {
        let server =
            RankiMcp::new(collection, resolved_paths, scheduler, math_syntax);
        let service = server.serve(stdio()).await.map_err(|error| {
            CliError::Message(format!("mcp server: {error}"))
        })?;
        service.waiting().await.map_err(|error| {
            CliError::Message(format!("mcp server: {error}"))
        })?;
        Ok(())
    });
    runtime.shutdown_background();
    result
}
