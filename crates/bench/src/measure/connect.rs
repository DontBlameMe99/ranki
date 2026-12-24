use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use super::BenchResult;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;
use super::support::ChildGuard;
use super::support::free_port;

const STARTUP: Benchmark = Benchmark {
    name: "connect/startup",
    criterion: "start AnkiConnect and answer the first request within 1,000 ms",
    budget_ms: 1_000.0,
    sampling: Sampling {
        samples: 5,
        repeat: 1,
        warmup: 1,
    },
};

const VERSION: Benchmark = Benchmark {
    name: "connect/roundtrip/version",
    criterion: "answer an AnkiConnect version request within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 3,
    },
};

const FIND_CARDS: Benchmark = Benchmark {
    name: "connect/roundtrip/find-cards",
    criterion: "answer an AnkiConnect search within 100 ms",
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
    let collection = fixture.collection();
    let data_dir = fixture.directory();
    recorder.measure(&STARTUP, || {
        let server = ConnectServer::start(binary, &collection, &data_dir)?;
        drop(server);
        Ok(())
    })?;
    let connect = ConnectServer::start(binary, &collection, &data_dir)?;
    recorder.measure(&VERSION, || {
        let response =
            rpc(connect.port, "{\"action\":\"version\",\"version\":6}")?;
        if !response.contains("\"result\":6") {
            return Err(message("version request failed"));
        }
        Ok(())
    })?;
    recorder.measure(&FIND_CARDS, || connect.find_cards())?;
    drop(connect);
    Ok(())
}

fn rpc(port: u16, body: &str) -> BenchResult<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )?;
    stream.flush()?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    if !response.contains("\"result\":") || response.contains("\"error\":\"") {
        return Err(message(format!(
            "unexpected AnkiConnect response: {response}"
        )));
    }
    Ok(response)
}

struct ConnectServer {
    _child: ChildGuard,
    port: u16,
}

impl ConnectServer {
    fn start(
        binary: &Path,
        collection: &Path,
        data_dir: &Path,
    ) -> BenchResult<Self> {
        let port = free_port()?;
        let spawned = Command::new(binary)
            .env("RANKI_DATA_DIR", data_dir)
            .args(["--collection"])
            .arg(collection)
            .args(["connect", "--port", &port.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let child = ChildGuard(spawned);
        wait_for_port(port)?;
        let response = rpc(port, "{\"action\":\"version\",\"version\":6}")?;
        if !response.contains("\"result\":6") {
            return Err(message("AnkiConnect version handshake failed"));
        }
        Ok(Self {
            _child: child,
            port,
        })
    }

    fn find_cards(&self) -> BenchResult<()> {
        let body = "{\"action\":\"findCards\",\"version\":6,\"params\":{\"query\":\"Common\"}}";
        let response = rpc(self.port, body)?;
        if !response.contains("\"result\":[") {
            return Err(message("AnkiConnect search returned no cards"));
        }
        Ok(())
    }
}

fn wait_for_port(port: u16) -> BenchResult<()> {
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(10))
        .unwrap_or_else(Instant::now);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(message("AnkiConnect server did not start"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}
