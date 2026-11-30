//! Collection resolution and creation for the serve loop.

use std::fs;

use crate::mcp::collection_path;
use crate::mcp::ensure_collection;

#[test]
fn collection_path_resolves_existing_files_and_reports_missing_ones() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    fs::write(&path, b"").unwrap();
    let paths = ranki_model::DataPaths {
        collection: path.clone(),
        media_dir: directory.path().join("collection.media"),
        sync_state: directory.path().join("ranki-sync.json"),
    };
    assert_eq!(
        collection_path(&paths).unwrap(),
        fs::canonicalize(&path).unwrap()
    );

    let missing = ranki_model::DataPaths {
        collection: directory.path().join("missing.anki2"),
        ..paths
    };
    assert!(collection_path(&missing).is_err());
}

#[test]
fn ensure_collection_creates_a_missing_collection() {
    let directory = tempfile::tempdir().unwrap();
    let paths = ranki_model::DataPaths::new(directory.path());

    assert!(!paths.collection.exists());
    ensure_collection(&paths).unwrap();
    assert!(paths.collection.is_file());
}
