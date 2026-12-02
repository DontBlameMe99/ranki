//! Compiles the vendored Anki schema into a descriptor set for `prost-reflect`.
//!
//! `proto/` is copied unchanged from `ankitects/anki`, path `proto/`, at commit
//! `7ae6c3d6871b598f25e00054f02267aa7138c05a`. Diff against that tree when
//! picking up a newer schema.

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process;

use prost::Message;

const PROTO_ROOT: &str = "../../proto";
const ENTRY: &str = "anki/import_export.proto";

fn main() {
    if let Err(error) = build() {
        eprintln!("cannot compile the Anki protobuf schema: {error}");
        process::exit(1);
    }
}

fn build() -> Result<(), Box<dyn Error>> {
    // Read at run time so a build script binary reused from another checkout's
    // target tree still resolves this checkout's `proto/`.
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join(PROTO_ROOT);
    // `tests/build_script.rs` reruns this binary against other checkouts.
    println!(
        "cargo:rustc-env=RANKI_FORMAT_BUILD_SCRIPT={}",
        env::current_exe()?.display()
    );
    println!("cargo:rerun-if-changed={}", root.display());
    let descriptors = protox::compile([ENTRY], [&root])?;
    let output = PathBuf::from(env::var("OUT_DIR")?).join("anki.pb");
    fs::write(output, descriptors.encode_to_vec())?;
    Ok(())
}
