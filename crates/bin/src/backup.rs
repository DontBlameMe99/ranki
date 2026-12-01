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

#[cfg(test)]
mod tests {
    use std::fs;

    use ranki_format::backup::BackupRun;
    use ranki_format::backup::LATEST_BACKUP;

    use super::at_launch;
    use crate::config::Config;
    use crate::config::DataPaths;

    fn seeded() -> tempfile::TempDir {
        let directory = tempfile::tempdir().expect("temp dir");
        ranki_storage::Collection::create(
            &directory.path().join("collection.anki2"),
        )
        .expect("create collection");
        directory
    }

    fn config(enabled: bool, keep: u32) -> Config {
        let mut config = Config::default();
        config.backup.enabled = enabled;
        config.backup.keep = keep;
        config
    }

    #[test]
    fn the_launch_copy_lands_at_the_stable_path_and_is_skipped_when_unchanged()
    {
        let directory = seeded();
        let root = directory.path();
        let paths = DataPaths::new(root);

        let run = at_launch(&config(true, 5), &paths).expect("backup");
        assert_eq!(run, BackupRun::Written(root.join(LATEST_BACKUP)));
        let first = fs::metadata(root.join(LATEST_BACKUP))
            .expect("backup")
            .modified()
            .expect("mtime");

        let run = at_launch(&config(true, 5), &paths).expect("second launch");
        assert_eq!(run, BackupRun::Skipped);
        assert_eq!(
            fs::metadata(root.join(LATEST_BACKUP))
                .expect("backup")
                .modified()
                .expect("mtime"),
            first
        );
    }

    #[test]
    fn a_disabled_section_writes_nothing() {
        let directory = seeded();
        let root = directory.path();

        let run =
            at_launch(&config(false, 5), &DataPaths::new(root)).expect("run");

        assert_eq!(run, BackupRun::Skipped);
        assert!(!root.join(LATEST_BACKUP).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_data_dir_fails_the_copy_instead_of_startup() {
        use std::os::unix::fs::PermissionsExt;

        let directory = seeded();
        let root = directory.path().to_path_buf();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555))
            .expect("read-only data dir");

        let result = at_launch(&config(true, 5), &DataPaths::new(&root));

        fs::set_permissions(&root, fs::Permissions::from_mode(0o755))
            .expect("writable data dir");
        assert!(result.is_err(), "{result:?}");
        assert!(!root.join(LATEST_BACKUP).exists());
    }
}
