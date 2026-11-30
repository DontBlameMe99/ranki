#![cfg(not(any(target_os = "android", target_os = "ios")))]

//! Command line entry point for Ranki.

mod cli;
mod commands;
mod config;
mod connect;
mod dispatch;
mod error;
mod mcp;
mod optimize;
mod output;
mod run;
mod store;
mod sync;

use std::io;
use std::process::ExitCode;

use clap::Parser;

use crate::cli::Cli;

pub(crate) use crate::error::CliError;
pub(crate) use crate::error::CliResult;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .without_time()
        .init();
    let cli = Cli::parse();
    match run::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ranki: {error}");
            ExitCode::FAILURE
        }
    }
}
