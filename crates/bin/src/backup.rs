use ranki_format::backup::BackupRun;
use ranki_format::backup::backup;
use ranki_format::backup::data_dir;

use crate::config;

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
