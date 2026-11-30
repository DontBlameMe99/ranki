//! Shared test helper for the command line parser.

use clap::Parser;

use crate::cli::Cli;

/// Parses an argument list the way `main` does, panicking on a parse error.
pub fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
}
