#![expect(clippy::unwrap_used, reason = "test fixtures use unwrap for setup")]

//! A build-script binary can be reused from a `target/` tree another checkout
//! produced. It has to read the schema from the checkout whose build runs it,
//! so these tests run the binary against manifest directories it was not
//! compiled against.

use std::env;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::process::Command;

use tempfile::TempDir;

const PROTO_ROOT: &str = "../../proto";
const ENTRY: &str = "anki/import_export.proto";

/// The binary `build.rs` runs as, announced through `cargo:rustc-env`.
fn build_script() -> PathBuf {
    let path = PathBuf::from(env!("RANKI_FORMAT_BUILD_SCRIPT"));
    assert!(
        path.exists(),
        "build script binary missing: {}",
        path.display()
    );
    path
}

fn run_build_script(manifest_dir: &Path, out_dir: &Path) -> process::Output {
    Command::new(build_script())
        .env("CARGO_MANIFEST_DIR", manifest_dir)
        .env("OUT_DIR", out_dir)
        .output()
        .unwrap()
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(path, target).unwrap();
        }
    }
}

#[test]
fn the_build_script_resolves_the_schema_at_run_time() {
    let scratch = TempDir::new().unwrap();
    let out_dir = scratch.path().join("out");
    fs::create_dir_all(&out_dir).unwrap();
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join(PROTO_ROOT);

    // A checkout this binary never saw compiling gets its own schema.
    let checkout = scratch.path().join("checkout");
    let manifest_dir = checkout.join("crates/format");
    fs::create_dir_all(&manifest_dir).unwrap();
    copy_tree(&schema, &checkout.join("proto"));
    let output = run_build_script(&manifest_dir, &out_dir);
    assert!(
        output.status.success(),
        "the build script ignored the checkout it ran for: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out_dir.join("anki.pb").exists());
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains(&manifest_dir.join(PROTO_ROOT).display().to_string()),
        "the build script resolved the schema from somewhere else: {}",
        String::from_utf8_lossy(&output.stdout)
    );

    // A checkout without the schema fails instead of reaching back to wherever
    // the binary was compiled.
    let gone = scratch.path().join("gone/crates/format");
    fs::create_dir_all(&gone).unwrap();
    let output = run_build_script(&gone, &out_dir);
    assert!(
        !output.status.success(),
        "the build script compiled a schema it should not have found"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(ENTRY),
        "unexpected failure: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
