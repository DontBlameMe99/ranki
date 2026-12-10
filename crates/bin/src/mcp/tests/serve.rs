//! Collection resolution and creation for the serve loop.

use crate::mcp::ensure_collection;

#[test]
fn ensure_collection_creates_a_missing_collection() {
    let directory = tempfile::tempdir().unwrap();
    let paths = ranki_model::DataPaths::new(directory.path());

    assert!(!paths.collection.exists());
    ensure_collection(&paths).unwrap();
    assert!(paths.collection.is_file());
}
