use ranki_format::CollectionFiles;
use ranki_format::backup::BackupRun;
use ranki_format::backup::BackupStore;
use ranki_format::backup::data_dir;

use crate::config;

pub fn at_launch(
    config: &config::Config,
    paths: &config::DataPaths,
) -> Result<BackupRun, String> {
    if !config.backup.enabled {
        return Ok(BackupRun::Skipped);
    }
    let source = CollectionFiles::new(&paths.collection, &paths.media_dir);
    BackupStore::new(
        data_dir(&paths.collection),
        config.backup.keep,
        config.backup.include_media,
    )
    .run(&source)
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use ranki_format::backup::BackupRun;
    use ranki_format::backup::latest_backup;

    use super::at_launch;
    use crate::config::Config;
    use crate::config::DataPaths;

    fn seed(root: &Path) -> DataPaths {
        let paths = DataPaths::new(root);
        drop(
            ranki_storage::Collection::create(&paths.collection)
                .expect("create collection"),
        );
        fs::create_dir_all(&paths.media_dir).expect("create media dir");
        fs::write(paths.media_dir.join("pic.png"), b"image")
            .expect("write media");
        paths
    }

    #[test]
    fn launch_backup_follows_the_include_media_setting() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path();
        let paths = seed(root);
        let mut config = Config::default();

        let run = at_launch(&config, &paths).expect("launch backup");
        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        let plain = root.join("plain");
        ranki_format::import_colpkg(&latest_backup(root), &plain)
            .expect("extract plain backup");
        assert!(!plain.join("media").join("pic.png").exists());

        config.backup.include_media = true;
        let run = at_launch(&config, &paths).expect("media backup");
        assert_eq!(run, BackupRun::Written(latest_backup(root)));
        let with_media = root.join("with-media");
        ranki_format::import_colpkg(&latest_backup(root), &with_media)
            .expect("extract media backup");
        assert_eq!(
            fs::read(with_media.join("media").join("pic.png")).expect("media"),
            b"image"
        );
    }
}
