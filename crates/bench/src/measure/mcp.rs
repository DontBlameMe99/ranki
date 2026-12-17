use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use super::BenchResult;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;
use super::support::ChildGuard;

const STARTUP: Benchmark = Benchmark {
    name: "mcp/startup",
    criterion: "start the MCP server and finish initialize within 1,000 ms",
    budget_ms: 1_000.0,
    sampling: Sampling {
        samples: 5,
        repeat: 1,
        warmup: 1,
    },
};

const TOOLS_LIST: Benchmark = Benchmark {
    name: "mcp/roundtrip/tools-list",
    criterion: "answer an MCP tools/list request within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 3,
    },
};

const LIST_DECKS: Benchmark = Benchmark {
    name: "mcp/roundtrip/list-decks",
    criterion: "answer an MCP list_decks call within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 3,
    },
};

pub(super) fn measure(
    fixture: &Fixture,
    binary: &Path,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    let collection = &fixture.collection;
    let data_dir = fixture.directory.path();
    recorder.measure(&STARTUP, || {
        let session = McpSession::start(binary, collection, data_dir)?;
        drop(session);
        Ok(())
    })?;
    let mut mcp = McpSession::start(binary, collection, data_dir)?;
    recorder.measure(&TOOLS_LIST, || mcp.list_tools())?;
    recorder.measure(&LIST_DECKS, || mcp.list_decks())?;
    drop(mcp);
    Ok(())
}

struct McpSession {
    _child: ChildGuard,
    stdin: ChildStdin,
    lines: Receiver<BenchResult<String>>,
    next_id: u64,
}

impl McpSession {
    fn start(
        binary: &Path,
        collection: &Path,
        data_dir: &Path,
    ) -> BenchResult<Self> {
        let spawned = Command::new(binary)
            .env("RANKI_DATA_DIR", data_dir)
            .args(["--collection"])
            .arg(collection)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut child = ChildGuard(spawned);
        let stdin = child
            .0
            .stdin
            .take()
            .ok_or_else(|| message("MCP stdin is not piped"))?;
        let stdout = child
            .0
            .stdout
            .take()
            .ok_or_else(|| message("MCP stdout is not piped"))?;
        let lines = reader(stdout);
        let mut session = Self {
            _child: child,
            stdin,
            lines,
            next_id: 0,
        };
        let initialize = json!({
            "jsonrpc": "2.0",
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "ranki-bench", "version": "1.0.0"}
            }
        });
        let response = session.request(initialize)?;
        if response.get("result").is_none() {
            return Err(message(format!("MCP initialize failed: {response}")));
        }
        session.notify(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )?;
        Ok(session)
    }

    fn notify(&mut self, value: &Value) -> BenchResult<()> {
        writeln!(self.stdin, "{}", serde_json::to_string(value)?)?;
        self.stdin.flush()?;
        Ok(())
    }

    fn request(&mut self, value: Value) -> BenchResult<Value> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let mut request_value = value;
        if let Some(object) = request_value.as_object_mut() {
            object.insert("id".to_owned(), json!(id));
        }
        writeln!(self.stdin, "{}", serde_json::to_string(&request_value)?)?;
        self.stdin.flush()?;
        await_response(&self.lines, id)
    }

    fn list_tools(&mut self) -> BenchResult<()> {
        let response =
            self.request(json!({"jsonrpc": "2.0", "method": "tools/list"}))?;
        let tools = response
            .get("result")
            .and_then(|result| result.get("tools"))
            .and_then(Value::as_array)
            .ok_or_else(|| message("MCP tools/list returned no tools"))?;
        if tools.len() < 10 {
            return Err(message("MCP tool list is incomplete"));
        }
        Ok(())
    }

    fn list_decks(&mut self) -> BenchResult<()> {
        let response = self.request(json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": {"name": "list_decks", "arguments": {}}
        }))?;
        let text = response
            .get("result")
            .map(Value::to_string)
            .unwrap_or_default();
        if !text.contains("Default") {
            return Err(message("MCP list_decks returned no decks"));
        }
        Ok(())
    }
}

fn await_response(
    lines: &Receiver<BenchResult<String>>,
    id: u64,
) -> BenchResult<Value> {
    for _ in 0..100 {
        let line =
            lines.recv_timeout(Duration::from_secs(5)).map_err(|_| {
                message("MCP server did not answer within 5 seconds")
            })??;
        let Ok(response) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if response.get("id").and_then(Value::as_u64) == Some(id) {
            return Ok(response);
        }
    }
    Err(message("MCP server did not answer the request"))
}

fn reader(stdout: ChildStdout) -> Receiver<BenchResult<String>> {
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || forward_lines(stdout, &sender));
    lines
}

fn forward_lines(stdout: ChildStdout, sender: &Sender<BenchResult<String>>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = String::new();
        let Ok(count) = reader.read_line(&mut line) else {
            return;
        };
        if count == 0 {
            return;
        }
        if sender.send(Ok(line)).is_err() {
            return;
        }
    }
}
