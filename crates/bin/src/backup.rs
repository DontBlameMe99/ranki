//! The launch backup: one checkpoint copy before the collection is written.

use ranki_format::backup::BackupRun;
use ranki_format::backup::backup;
use ranki_format::backup::data_dir;

use crate::config;

/// Writes the newest backup of the collection unless it is unchanged.
///
/// # Errors
/// Returns the failure so the caller can warn and keep starting.
pub fn at_launch(
    config: &config::Config,
    paths: &config::DataPaths,
) -> Result<BackupRun, String> {
    if !config.backup.enabled {
        return Ok(BackupRun::Skipped);
    }
    backup(
        &paths.collection,
        &paths.media_dir,
        data_dir(&paths.collection),
        config.backup.keep,
    )
    .map_err(|error| error.to_string())
}
