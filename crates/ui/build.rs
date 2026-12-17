use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=RANKI_COMMIT");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rustc-env=RANKI_COMMIT={}", commit());
}

fn commit() -> String {
    if let Ok(commit) = env::var("RANKI_COMMIT") {
        return commit;
    }
    let found = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|git| git.status.success())
        .map_or_default(|git| {
            String::from_utf8_lossy(&git.stdout).trim().to_owned()
        });
    if found.is_empty() {
        "unknown".to_owned()
    } else {
        found
    }
}
