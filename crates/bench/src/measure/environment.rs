use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use super::BenchResult;
use super::message;

pub(super) fn binary_path() -> BenchResult<PathBuf> {
    let binary =
        env::var_os("RANKI_BIN").map(PathBuf::from).ok_or_else(|| {
            message("RANKI_BIN must point at the release ranki binary")
        })?;
    if !binary.is_file() {
        return Err(message(format!(
            "RANKI_BIN does not exist: {}",
            binary.display()
        )));
    }
    Ok(binary)
}

fn first_line_containing(path: &str, needle: &str) -> String {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .find(|line| line.contains(needle))
        .map_or_else(|| "unknown".to_owned(), |line| line.trim().to_owned())
}

pub(super) fn runtime() -> String {
    Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "rustc unknown".to_owned())
}

pub(super) fn os_name() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease").map_or_else(
        |_| env::consts::OS.to_owned(),
        |text| format!("Linux {}", text.trim()),
    )
}

pub(super) fn cpu_model() -> String {
    first_line_containing("/proc/cpuinfo", "model name")
}
