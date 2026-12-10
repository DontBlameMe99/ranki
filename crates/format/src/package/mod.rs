//! Reading and writing Anki `.apkg` and `.colpkg` packages.
//!
//! The archive entries, the media mapping, the version an export targets, the
//! collection file behind a package, and the media references an incoming
//! collection makes are each handled in their own submodule.

mod collection;
mod colpkg;
mod compression;
mod media;
mod normalize;
mod read;
mod references;
mod rewrite;
pub mod sql;
mod version;
mod write;

pub use self::collection::backup_collection;
pub use self::collection::collection_schema_version;
pub use self::collection::schema_version_of;
pub use self::collection::snapshot_collection;
pub use self::collection::validate_collection_ids;
pub use self::colpkg::extract_colpkg;
pub use self::normalize::apply_normalization;
pub use self::read::PackageKind;
pub use self::read::detect_package_kind;
pub use self::read::read_apkg;
pub use self::references::collection_reference_index;
pub use self::references::is_remote_reference;
pub use self::rewrite::rewrite_note_media;
pub use self::version::choose_version;
pub use self::write::write_apkg_with_version;
