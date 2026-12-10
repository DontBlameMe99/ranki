#![expect(clippy::unwrap_used, reason = "test fixtures use unwrap for setup")]

use std::fs;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use ranki_format::ExportOptions;
use ranki_format::ImportOptions;
use ranki_format::export_apkg_with_options;
use ranki_format::export_colpkg;
use ranki_format::import_apkg;
use ranki_format::import_apkg_with_options;
use ranki_format::restore_colpkg;
use ranki_model::NewNote;
use ranki_model::Store as _;
use ranki_storage::Collection;
use rusqlite::Connection;
use sha1::Digest as _;
use sha1::Sha1;
use tempfile::TempDir;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;
use zstd::stream::encode_all;

struct Fixture {
    dir: TempDir,
    collection: PathBuf,
    media: PathBuf,
}

impl Fixture {
    fn new(field: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let collection = dir.path().join("source.anki2");
        let media = dir.path().join("source.media");
        fs::create_dir_all(&media).unwrap();
        let mut store = Collection::create(&collection).unwrap();
        store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![field.to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        drop(store);
        Self {
            dir,
            collection,
            media,
        }
    }

    fn import(&self, package: &Path, name: &str) -> (PathBuf, PathBuf) {
        let collection = self.dir.path().join(format!("{name}.anki2"));
        let media = self.dir.path().join(format!("{name}.media"));
        import_apkg(package, &collection, &media).unwrap();
        (collection, media)
    }
}

fn write_zip(path: &Path, entries: &[(&str, Vec<u8>)]) {
    let mut writer = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn zip_bytes(package: &Path, name: &str) -> Vec<u8> {
    let mut archive =
        zip::ZipArchive::new(fs::File::open(package).unwrap()).unwrap();
    let mut file = archive.by_name(name).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    bytes
}

fn compression(package: &Path, name: &str) -> CompressionMethod {
    let mut archive =
        zip::ZipArchive::new(fs::File::open(package).unwrap()).unwrap();
    archive.by_name(name).unwrap().compression()
}

fn zstd(bytes: &[u8]) -> Vec<u8> {
    encode_all(bytes, 0).unwrap()
}

#[expect(clippy::format_collect, reason = "test helper builds a hex string")]
fn sha1_hex(bytes: &[u8]) -> String {
    Sha1::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hashed_name(name: &str, bytes: &[u8]) -> String {
    let hash = sha1_hex(bytes);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    if extension.is_empty() {
        format!("{stem}-{hash}")
    } else {
        format!("{stem}-{hash}.{extension}")
    }
}

fn note_row(collection: &Path) -> (String, String, i64) {
    let connection = Connection::open(collection).unwrap();
    connection
        .query_row("SELECT flds, sfld, csum FROM notes LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
}

fn media_db_rows(media: &Path) -> Vec<(String, String, i64, i64)> {
    let db = media.with_extension("media.db2");
    let connection = Connection::open(db).unwrap();
    let mut statement = connection
        .prepare("SELECT fname, csum, mtime, dirty FROM media ORDER BY fname")
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn append_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(u8::try_from(value & 0x7F).unwrap_or_default() | 0x80);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7F).unwrap_or_default());
}

fn media_map(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, (name, data)) in entries.iter().enumerate() {
        let mut entry = Vec::new();
        append_varint(&mut entry, 0x0A);
        append_varint(&mut entry, name.len() as u64);
        entry.extend_from_slice(name.as_bytes());
        append_varint(&mut entry, 0x10);
        append_varint(&mut entry, data.len() as u64);
        append_varint(&mut entry, 0x1A);
        append_varint(&mut entry, 20);
        entry.extend_from_slice(Sha1::digest(data).as_slice());
        append_varint(&mut bytes, 0x0A);
        append_varint(&mut bytes, entry.len() as u64);
        bytes.extend_from_slice(&entry);
        let _ = index;
    }
    bytes
}

#[test]
fn legacy_one_and_two_packages_read_media_and_ignore_unmapped_entries() {
    for (version, collection_name) in
        [(1_u8, "collection.anki2"), (2_u8, "collection.anki21")]
    {
        let fixture = Fixture::new("<img src=pic.png> front");
        fs::write(fixture.media.join("pic.png"), b"image").unwrap();
        let mapping = serde_json::json!({"3": "pic.png"}).to_string();
        let package = fixture.dir.path().join(format!("legacy{version}.apkg"));
        write_zip(
            &package,
            &[
                (collection_name, fs::read(&fixture.collection).unwrap()),
                ("3", b"image".to_vec()),
                ("4", b"unmapped".to_vec()),
                ("media", mapping.into_bytes()),
                ("meta", vec![0x08, version]),
            ],
        );

        let (collection, media) =
            fixture.import(&package, &format!("legacy{version}"));
        assert_eq!(fs::read(media.join("pic.png")).unwrap(), b"image");
        assert!(!media.join("4").exists());
        assert!(
            note_row(&collection)
                .0
                .starts_with("<img src=pic.png> front")
        );
        let rows = media_db_rows(&media);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "pic.png");
        assert_eq!(rows[0].1, sha1_hex(b"image"));
        assert!(rows[0].2 > 0);
        assert_eq!(rows[0].3, 1);
    }
}

#[test]
fn latest_package_uses_zstd_and_validates_media_metadata() {
    let fixture = Fixture::new("<img src=pic.png> front");
    let collection_bytes = zstd(&fs::read(&fixture.collection).unwrap());
    let media_bytes = zstd(b"image");
    let package = fixture.dir.path().join("latest.apkg");
    write_zip(
        &package,
        &[
            ("collection.anki21b", collection_bytes),
            ("0", media_bytes),
            ("media", zstd(&media_map(&[("pic.png", b"image")]))),
            ("meta", vec![0x08, 3]),
        ],
    );

    let (_, media) = fixture.import(&package, "latest");
    assert_eq!(fs::read(media.join("pic.png")).unwrap(), b"image");

    let bad = fixture.dir.path().join("bad-hash.apkg");
    let map = media_map(&[("pic.png", b"other")]);
    write_zip(
        &bad,
        &[
            (
                "collection.anki21b",
                zstd(&fs::read(&fixture.collection).unwrap()),
            ),
            ("0", zstd(b"image")),
            ("media", zstd(&map)),
            ("meta", vec![0x08, 3]),
        ],
    );
    let error = import_apkg(
        &bad,
        &fixture.dir.path().join("bad.anki2"),
        &fixture.dir.path().join("bad.media"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("wrong checksum"), "{error}");

    let collection = fixture.dir.path().join("skip-bad.anki2");
    let media = fixture.dir.path().join("skip-bad.media");
    let report = import_apkg_with_options(
        &bad,
        &collection,
        &media,
        ImportOptions {
            with_media: false,
            ..ImportOptions::default()
        },
    )
    .unwrap();
    assert_eq!(report.media, 0);
    assert!(!media.join("pic.png").exists());
}

#[test]
fn export_keeps_latex_images_and_underscored_template_media() {
    let fixture = Fixture::new("<img src=pic.png> [latex]x^2[/latex]");
    let latex = format!("latex-{}.png", sha1_hex(b"x^2"));
    fs::write(fixture.media.join("pic.png"), b"image").unwrap();
    fs::write(fixture.media.join(&latex), b"latex").unwrap();
    fs::write(fixture.media.join("_kanji.js"), b"script").unwrap();
    fs::write(fixture.media.join("orphan.png"), b"orphan").unwrap();
    {
        let connection = Connection::open(&fixture.collection).unwrap();
        let raw: String = connection
            .query_row("SELECT models FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let mut models: serde_json::Value = serde_json::from_str(&raw).unwrap();
        models["1"]["tmpls"][0]["qfmt"] =
            serde_json::json!(r#"<script src="_kanji.js"></script>"#);
        connection
            .execute(
                "UPDATE col SET models = ?1 WHERE id = 1",
                [serde_json::to_string(&models).unwrap()],
            )
            .unwrap();
    }

    let package = fixture.dir.path().join("references.apkg");
    export_apkg_with_options(
        &fixture.collection,
        &fixture.media,
        &package,
        ExportOptions::default(),
    )
    .unwrap();

    let mapping: serde_json::Value =
        serde_json::from_slice(&zip_bytes(&package, "media")).unwrap();
    let mut names: Vec<String> = mapping
        .as_object()
        .unwrap()
        .values()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["_kanji.js", latex.as_str(), "pic.png"]);
}

#[test]
fn schema11_export_has_legacy_envelope_and_referenced_media_only() {
    let fixture = Fixture::new("<img src=pic.png> front");
    fs::write(fixture.media.join("pic.png"), b"image").unwrap();
    fs::write(fixture.media.join("unused.png"), b"unused").unwrap();
    let package = fixture.dir.path().join("legacy.apkg");
    export_apkg_with_options(
        &fixture.collection,
        &fixture.media,
        &package,
        ExportOptions::default(),
    )
    .unwrap();

    assert_eq!(zip_bytes(&package, "meta"), vec![0x08, 0x02]);
    assert!(zip_bytes(&package, "collection.anki21").starts_with(b"SQLite"));
    assert!(zip_bytes(&package, "collection.anki2").starts_with(b"SQLite"));
    assert_eq!(compression(&package, "0"), CompressionMethod::Stored);
    assert_eq!(
        compression(&package, "collection.anki21"),
        CompressionMethod::Deflated
    );
    assert_eq!(zip_bytes(&package, "0"), b"image");
    let names: Vec<String> = {
        let archive =
            zip::ZipArchive::new(fs::File::open(&package).unwrap()).unwrap();
        archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect()
    };
    assert!(!names.iter().any(|name| name == "1"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&zip_bytes(
            &package, "media"
        ))
        .unwrap(),
        serde_json::json!({"0": "pic.png"})
    );
}

#[test]
fn restore_replaces_collection_from_extracted_snapshot() {
    let fixture = Fixture::new("<img src=photo.png> front");
    fs::write(fixture.media.join("photo.png"), b"image").unwrap();
    let package = fixture.dir.path().join("replace.colpkg");
    export_colpkg(&fixture.collection, &fixture.media, &package).unwrap();

    let target = fixture.dir.path().join("replace.anki2");
    {
        let mut store = Collection::create(&target).unwrap();
        store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec!["old front".to_owned(), "old back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }
    let destination_media = fixture.dir.path().join("replace.media");
    fs::create_dir_all(&destination_media).unwrap();
    fs::write(destination_media.join("photo.png"), b"old").unwrap();

    let report = restore_colpkg(&package, &target, &destination_media).unwrap();
    let hashed = hashed_name("photo.png", b"image");
    let (fields, _, _) = note_row(&target);
    assert!(fields.contains(&hashed), "{fields}");
    assert!(!fields.contains("old front"), "{fields}");
    assert_eq!(fs::read(destination_media.join(&hashed)).unwrap(), b"image");

    let backup = report.backup.expect("restore should back up the old file");
    let (backup_fields, _, _) = note_row(&backup);
    assert!(backup_fields.contains("old front"), "{backup_fields}");

    let leftovers: Vec<_> = fs::read_dir(fixture.dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|entry| {
            let name = entry.to_string_lossy();
            (name.starts_with(".ranki-restore-")
                || name.starts_with(".ranki-import-"))
                && name.ends_with(".anki2")
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn restore_removes_stale_wal_and_shm_sidecars() {
    let fixture = Fixture::new("front");
    let package = fixture.dir.path().join("sidecars.colpkg");
    export_colpkg(&fixture.collection, &fixture.media, &package).unwrap();
    let target = fixture.dir.path().join("sidecar-target.anki2");
    {
        let mut store = Collection::create(&target).unwrap();
        store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec!["old".to_owned(), "old".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }
    for suffix in ["-wal", "-shm"] {
        fs::write(
            fixture
                .dir
                .path()
                .join(format!("sidecar-target.anki2{suffix}")),
            b"stale",
        )
        .unwrap();
    }
    let media = fixture.dir.path().join("sidecar.media");
    restore_colpkg(&package, &target, &media).unwrap();
    for suffix in ["-wal", "-shm"] {
        assert!(
            !fixture
                .dir
                .path()
                .join(format!("sidecar-target.anki2{suffix}"))
                .exists(),
            "stale {suffix} sidecar must not survive the restore"
        );
    }
}

#[test]
fn export_keeps_unreferenced_static_media() {
    let fixture = Fixture::new("<img src=pic.png> front");
    fs::write(fixture.media.join("pic.png"), b"image").unwrap();
    fs::write(fixture.media.join("_unused.js"), b"script").unwrap();
    fs::write(fixture.media.join("latex-unused.png"), b"latex").unwrap();
    fs::write(fixture.media.join("orphan.png"), b"orphan").unwrap();
    let package = fixture.dir.path().join("static.apkg");
    export_apkg_with_options(
        &fixture.collection,
        &fixture.media,
        &package,
        ExportOptions::default(),
    )
    .unwrap();
    let mapping: serde_json::Value =
        serde_json::from_slice(&zip_bytes(&package, "media")).unwrap();
    let mut names: Vec<&str> = mapping
        .as_object()
        .unwrap()
        .values()
        .map(|name| name.as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["_unused.js", "latex-unused.png", "pic.png"]);
}

#[test]
fn colpkg_layout_matches_the_desktop_reader() {
    // Desktop Anki restore reads the meta entry for the collection name and
    // version, then fetches each media file by its numeric index from the
    // media map. Ranki writes that same apkg style layout inside a colpkg.
    let fixture = Fixture::new("<img src=pic.png> front");
    fs::write(fixture.media.join("pic.png"), b"image").unwrap();
    let package = fixture.dir.path().join("layout.colpkg");
    export_colpkg(&fixture.collection, &fixture.media, &package).unwrap();
    assert_eq!(zip_bytes(&package, "meta"), vec![0x08, 0x02]);
    assert!(zip_bytes(&package, "collection.anki21").starts_with(b"SQLite"));
    assert!(zip_bytes(&package, "collection.anki2").starts_with(b"SQLite"));
    assert_eq!(zip_bytes(&package, "0"), b"image");
    let mapping: serde_json::Value =
        serde_json::from_slice(&zip_bytes(&package, "media")).unwrap();
    assert_eq!(mapping, serde_json::json!({"0": "pic.png"}));
}
