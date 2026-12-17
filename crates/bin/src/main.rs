#![cfg_attr(not(test), forbid(unsafe_code, unused_mut))]
#![cfg(not(any(target_os = "android", target_os = "ios")))]

mod backup;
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

#[cfg(test)]
mod test_cli;

use std::io;
use std::io::IsTerminal;
use std::io::Write as _;
use std::process::ExitCode;

use clap::Parser;

use crate::cli::Cli;
use crate::cli::Command;

pub(crate) use crate::error::CliError;
pub(crate) use crate::error::CliResult;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .without_time()
        .init();
    if let Some(code) = cli::complete_request() {
        return code;
    }
    let cli = Cli::parse();
    if cli.command.is_none() && !io::stdout().is_terminal() {
        return cli::print_help_for_pipe();
    }
    if let Some(Command::Completions { shell }) = &cli.command {
        if let Err(error) = cli::write_completions(*shell, &mut io::stdout()) {
            let _ = writeln!(io::stderr(), "ranki: {error}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    match run::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "ranki: {error}");
            ExitCode::FAILURE
        }
    }
}
