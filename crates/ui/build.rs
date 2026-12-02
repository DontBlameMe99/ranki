//! Records the commit the window was built from for the settings About card.

use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=RANKI_COMMIT");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rustc-env=RANKI_COMMIT={}", commit());
}

/// The short commit of this checkout, or `unknown` when there is none to read.
///
/// Nix builds the crate from a source copy without `.git`, so the flake can
/// pass the revision in `RANKI_COMMIT` instead.
fn commit() -> String {
    if let Ok(commit) = env::var("RANKI_COMMIT") {
        return commit;
    }
    let found = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|git| git.status.success())
        .map(|git| String::from_utf8_lossy(&git.stdout).trim().to_owned())
        .unwrap_or_default();
    if found.is_empty() {
        "unknown".to_owned()
    } else {
        found
    }
}
