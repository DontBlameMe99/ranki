//! Workloads that cover the CLI, both servers, the store, scheduling, packages,
//! and the GUI's headless frame path.

mod cli;
mod connect;
mod environment;
mod fixture;
mod fsrs;
#[cfg(feature = "gui")]
mod gui;
mod mcp;
mod packages;
mod recorder;
mod storage;
mod support;

use std::io::Error as IoError;

use ranki_core::ReviewAnswer;
use ranki_core::ReviewTime;
use ranki_model::Rating;
use ranki_model::Timing;
use serde::Serialize;
use thiserror::Error;

use fixture::Fixture;
use recorder::Recorder;

pub const METHOD: u32 = 1;
const NOTE_COUNT: usize = 2_000;
const REVIEW_COUNT: usize = 50;

#[derive(Debug, Error)]
pub enum BenchError {
    #[error("io: {0}")]
    Io(#[from] IoError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("store: {0}")]
    Store(#[from] ranki_model::StoreError),
    #[error("format: {0}")]
    Format(#[from] ranki_format::FormatError),
    #[error("{0}")]
    Message(String),
}

type BenchResult<T> = Result<T, BenchError>;

fn message(value: impl Into<String>) -> BenchError {
    BenchError::Message(value.into())
}

#[derive(Debug, Serialize)]
pub struct Workload {
    pub name: String,
    pub criterion: String,
    pub budget_ms: f64,
    pub samples: usize,
    pub repeat: usize,
    pub warmup: usize,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_gap_ms: f64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub method: u32,
    pub runtime: String,
    pub os: String,
    pub cpu: String,
    pub results: Vec<Workload>,
    pub workload_hash: String,
}

pub fn run() -> BenchResult<Report> {
    let fixture = Fixture::new()?;
    let mut recorder = Recorder::default();
    let timing = Timing::v1(fixture.now(), fixture.created());
    let answer = ReviewAnswer::new(Rating::Good, ReviewTime::at(timing));
    fsrs::measure(&fixture, answer, &mut recorder)?;
    storage::measure(&fixture, answer, &mut recorder)?;
    packages::measure(&fixture, &mut recorder)?;
    #[cfg(feature = "gui")]
    gui::measure(&fixture, &mut recorder)?;
    let binary = environment::binary_path()?;
    cli::measure(&fixture, &binary, &mut recorder)?;
    connect::measure(&fixture, &binary, &mut recorder)?;
    mcp::measure(&fixture, &binary, &mut recorder)?;
    Ok(Report {
        method: METHOD,
        runtime: environment::runtime(),
        os: environment::os_name(),
        cpu: environment::cpu_model(),
        results: recorder.finish(),
        workload_hash: workload_hash(),
    })
}

fn workload_hash() -> String {
    const OFFSET: u64 = 14_695_981_039_346_656_037;
    const PRIME: u64 = 1_099_511_628_211;
    let mut hash = OFFSET;
    for source in [
        include_str!("main.rs"),
        include_str!("measure.rs"),
        include_str!("measure/cli.rs"),
        include_str!("measure/connect.rs"),
        include_str!("measure/environment.rs"),
        include_str!("measure/fixture.rs"),
        include_str!("measure/fsrs.rs"),
        include_str!("measure/gui.rs"),
        include_str!("measure/mcp.rs"),
        include_str!("measure/packages.rs"),
        include_str!("measure/recorder.rs"),
        include_str!("measure/storage.rs"),
        include_str!("measure/support.rs"),
        include_str!("../Cargo.toml"),
    ] {
        for byte in source.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
    }
    format!("{hash:016x}")
}
