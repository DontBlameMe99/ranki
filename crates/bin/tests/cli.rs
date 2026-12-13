//! End-to-end coverage through the built binary.

#![expect(clippy::unwrap_used, clippy::panic, reason = "test assertions")]

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use ranki_model::Card;
use ranki_model::Note;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

struct Isolated {
    data: PathBuf,
    config: PathBuf,
    cache: PathBuf,
}

impl Isolated {
    fn new(dir: &TempDir, name: &str) -> Self {
        let root = dir.path().join(name);
        let data = root.join("xdg/data");
        let config = root.join("xdg/config");
        let cache = root.join("xdg/cache");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(config.join("ranki")).unwrap();
        fs::create_dir_all(cache.join("ranki")).unwrap();
        Self {
            data,
            config,
            cache,
        }
    }

    fn collection(&self) -> PathBuf {
        self.data.join("ranki/collection.anki2")
    }

    fn media(&self) -> PathBuf {
        self.data.join("ranki/collection.media")
    }

    fn command(&self) -> Command {
        self.command_with_binary(Path::new(env!("CARGO_BIN_EXE_ranki")))
    }

    fn command_with_binary(&self, binary: &Path) -> Command {
        let mut command = Command::new(binary);
        command
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_CACHE_HOME", &self.cache)
            .env_remove("RANKI_DATA_DIR")
            .env_remove("RANKI_CONFIG_DIR")
            .env_remove("RANKI_CACHE_DIR")
            .env_remove("RANKI_COLLECTION")
            .env_remove("RANKI_DEV_NOW_SECS")
            .env_remove("RANKI_SYNC_HKEY")
            .env_remove("RANKI_SYNC_PASSWORD")
            .env_remove("RANKI_SYNC_USERNAME")
            .env_remove("_RANKI_COMPLETE");
        command
    }

    fn run(&self, args: &[&str]) -> String {
        let output = self.command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "command failed: {:?}\n{}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn failure(&self, args: &[&str]) -> String {
        let output = self.command().args(args).output().unwrap();
        assert!(
            !output.status.success(),
            "command unexpectedly succeeded: {args:?}"
        );
        String::from_utf8(output.stderr).unwrap()
    }
}

fn json_output(output: &str) -> Value {
    serde_json::from_str(output)
        .unwrap_or_else(|error| panic!("invalid JSON: {output}\n{error}"))
}

fn json_card(value: &Value, card_id: i64) -> &Value {
    value["cards"]
        .as_array()
        .unwrap_or_else(|| panic!("cards array missing: {value}"))
        .iter()
        .find(|card| card["card_id"].as_i64() == Some(card_id))
        .unwrap_or_else(|| panic!("card {card_id} missing: {value}"))
}

#[expect(clippy::panic, reason = "test diagnostics name the invalid JSON line")]
fn json_lines(app: &Isolated, args: &[&str]) -> Vec<Value> {
    let stdout = app.run(args);
    stdout
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|error| {
                panic!("invalid JSON line {line:?} from {args:?}: {error}")
            })
        })
        .collect()
}

fn json_line(app: &Isolated, args: &[&str]) -> Value {
    let lines = json_lines(app, args);
    assert_eq!(lines.len(), 1, "{args:?}: {lines:?}");
    lines.into_iter().next().unwrap()
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the full workflow plus the explicit-dirs scenario read as one CLI flow"
)]
fn full_cli_workflow_exports_and_reimports_a_collection() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    let destination = Isolated::new(&dir, "destination");
    let source_collection = source.collection();

    source.run(&["check"]);
    let decks = source.run(&["decks"]);
    assert!(decks.contains("Default"), "{decks}");
    assert!(source_collection.is_file());

    let note_id = source.run(&[
        "add-note",
        "--model",
        "1",
        "--deck",
        "1",
        "--field",
        "integration front",
        "--field",
        "integration back",
        "--tag",
        "cli-test",
    ]);
    let card_id = note_id.trim().parse::<i64>().unwrap();
    assert!(card_id > 0);

    let found = source.run(&["search", "integration"]);
    assert_eq!(found.trim(), card_id.to_string());

    let due = source.run(&["due", "--limit", "5"]);
    assert!(due.contains(&card_id.to_string()), "{due}");

    source.run(&["answer", &card_id.to_string(), "3"]);

    let stats = source.run(&["stats"]);
    assert!(stats.contains("total=1"), "{stats}");

    let package = dir.path().join("backup.apkg");
    let package_arg = package.to_str().unwrap();
    source.run(&["export", package_arg]);
    assert!(package.is_file());

    let destination_collection = destination.collection();
    let report = destination.run(&["import", package_arg]);
    assert!(report.contains("notes=1"), "{report}");
    assert!(destination_collection.is_file());

    let fresh_stats = destination.run(&["stats"]);
    assert!(fresh_stats.contains("total=1"), "{fresh_stats}");
    assert_eq!(
        destination.run(&["search", "integration"]).trim(),
        found.trim()
    );

    let store = Collection::open(&destination_collection).unwrap();
    let imported = store.find_cards("integration").unwrap();
    assert_eq!(imported.len(), 1);
    let note = store
        .note(store.card(imported[0]).unwrap().unwrap().note_id)
        .unwrap()
        .unwrap();
    assert!(note.fields.iter().any(|field| field == "integration front"));
    assert!(note.tags.iter().any(|tag| tag == "cli-test"));
    drop(store);

    assert_eq!(source.run(&["check"]).trim(), "ok");
    assert_eq!(destination.run(&["check"]).trim(), "ok");
    {
        // Explicit data and config dirs work without HOME.
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("app-data");
        let config = dir.path().join("app-config");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("config.toml"), "[ui]\nthem = 'dark'\n").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_ranki"))
            .env_remove("HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env("RANKI_DATA_DIR", &data)
            .env("RANKI_CONFIG_DIR", &config)
            .args(["check"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(data.join("collection.anki2").is_file());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("ui.them"), "{stderr}");
    }
}

#[test]
fn colpkg_import_replaces_collection_and_restores_conflicting_media() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "restore-source");
    let destination = Isolated::new(&dir, "restore-destination");
    let package = dir.path().join("backup.colpkg");
    let package_arg = package.to_str().unwrap();

    source.run(&[
        "add-note",
        "--model",
        "1",
        "--deck",
        "1",
        "--field",
        "<img src=pic.png> restored front",
        "--field",
        "back",
    ]);
    fs::create_dir_all(source.media()).unwrap();
    fs::write(source.media().join("pic.png"), b"new").unwrap();
    source.run(&["export-colpkg", package_arg]);

    destination.run(&[
        "add-note",
        "--model",
        "1",
        "--deck",
        "1",
        "--field",
        "old front",
        "--field",
        "back",
    ]);
    fs::create_dir_all(destination.media()).unwrap();
    fs::write(destination.media().join("pic.png"), b"old").unwrap();

    let output = destination.run(&["import", package_arg, "--yes"]);
    assert!(output.contains("restored media=1"), "{output}");

    let backup = destination.collection().with_extension("pre-restore.anki2");
    assert!(backup.is_file());
    let backup_bytes = fs::read(&backup).unwrap();
    let backup_text = String::from_utf8_lossy(&backup_bytes);
    assert!(backup_text.contains("old front"));
    assert!(!backup_text.contains("restored front"));

    let collection = destination.collection();
    let restored_bytes = fs::read(&collection).unwrap();
    let restored = String::from_utf8_lossy(&restored_bytes);
    assert!(restored.contains("restored front"));
    assert!(!restored.contains("old front"));

    let media = destination.media();
    let files = fs::read_dir(&media)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    assert!(files.iter().any(|path| fs::read(path).unwrap() == b"old"));
    assert!(files.iter().any(|path| fs::read(path).unwrap() == b"new"));

    let db = media.with_extension("media.db2");
    let db_bytes = fs::read(db).unwrap();
    let db_text = String::from_utf8_lossy(&db_bytes);
    assert!(db_text.contains("CREATE TABLE media"));
    assert!(db_text.contains("pic-"), "{db_text}");
}

#[cfg(unix)]
#[test]
fn exports_refuse_the_active_collection_even_with_force() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&[
        "add-note",
        "--model",
        "Basic",
        "--deck",
        "1",
        "--field",
        "keep this collection",
        "--field",
        "answer",
    ]);
    let collection = app.collection();
    let before = fs::read(&collection).unwrap();
    let package_arg = collection.to_str().unwrap();

    for command in ["export", "export-colpkg"] {
        let stderr = app.failure(&[command, package_arg, "--force"]);
        assert!(stderr.contains("active collection"), "{stderr}");
    }
    assert_eq!(fs::read(&collection).unwrap(), before);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "json positions plus the import status and --long scenarios"
)]
fn json_flag_positions_cover_read_commands_and_escape_user_text() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let deck_name = "json \"deck\" \\ \t tab \n newline \u{1} end";
    app.run(&["deck-create", deck_name]);
    let front = "escapefix quote \" backslash \\ tab \t newline \n end";
    let back = "answer quote \" backslash \\ tab \t newline \n end";
    let card_id = add_basic_note(&app, front, back, &[]);

    let text = app.run(&["show", &card_id.to_string()]);
    assert!(text.contains(&format!("field\tFront\t{front}")), "{text:?}");
    assert!(text.contains("card\t"), "{text:?}");

    let before = json_output(&app.run(&["--json", "decks"]));
    assert_eq!(before, json_output(&app.run(&["decks", "--json"])));
    let decks = before["decks"].as_array().unwrap();
    assert!(
        decks
            .iter()
            .any(|deck| deck["name"].as_str() == Some(deck_name)),
        "{before:?}"
    );
    let raw = app.run(&["decks", "--json"]);
    assert!(raw.contains("\\u0001"), "{raw:?}");

    let due = json_output(&app.run(&["due", "--limit", "50", "--json"]));
    let due_card = json_card(&due, card_id);
    assert!(due_card["deck_id"].is_i64(), "{due:?}");
    assert!(due_card["due"].is_i64(), "{due:?}");

    let search = json_output(&app.run(&["--json", "search", "escapefix"]));
    json_card(&search, card_id);

    let shown =
        json_output(&app.run(&["show", &card_id.to_string(), "--json"]));
    assert_eq!(shown["card"]["card_id"].as_i64(), Some(card_id));
    assert_eq!(shown["fields"]["Front"].as_str(), Some(front));
    assert_eq!(shown["fields"]["Back"].as_str(), Some(back));

    let info =
        json_output(&app.run(&["--json", "card-info", &card_id.to_string()]));
    assert_eq!(info, shown);

    let stats = json_output(&app.run(&["stats", "--json"]));
    assert_eq!(stats["total"].as_i64(), Some(1));
    assert!(stats["new"].is_i64(), "{stats:?}");

    let models = json_output(&app.run(&["--json", "models"]));
    let basic = models["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"].as_str() == Some("1"))
        .unwrap();
    assert_eq!(basic["name"].as_str(), Some("Basic"));
    assert_eq!(basic["fields"][0].as_str(), Some("Front"));
    assert_eq!(basic["fields"][1].as_str(), Some("Back"));
    assert_eq!(basic["templates"][0].as_str(), Some("Card 1"));

    let answer =
        json_output(&app.run(&["answer", &card_id.to_string(), "3", "--json"]));
    assert_eq!(answer["card_id"].as_i64(), Some(card_id));
    assert!(answer["due"].is_i64(), "{answer:?}");
    {
        // One apkg import emits one JSON status object.
        let dir = tempfile::tempdir().unwrap();
        let source = Isolated::new(&dir, "json-source");
        add_basic_note(&source, "json front", "back", &[]);
        let package = dir.path().join("json.apkg");
        source.run(&["export", package.to_str().unwrap()]);
        let destination = Isolated::new(&dir, "json-destination");
        let report =
            destination.run(&["--json", "import", package.to_str().unwrap()]);
        let import_report: serde_json::Value =
            serde_json::from_str(report.trim()).unwrap();
        assert_eq!(import_report["action"], "import");
        assert_eq!(import_report["notes"], 1);
        assert_eq!(import_report["new"], 1);
        assert_eq!(import_report["cards"], 1);
        assert_eq!(import_report["media"], 0);
    }
    {
        // --long adds the fields object and a non-empty question.
        let dir = tempfile::tempdir().unwrap();
        let app = Isolated::new(&dir, "app");
        let card_id = add_basic_note(&app, "json front", "json back", &[]);
        let due = json_output(&app.run(&["due", "--json"]));
        assert!(due.is_object(), "{due}");
        let due_card = json_card(&due, card_id);
        assert!(due_card["deck_id"].is_number(), "{due}");
        assert!(due_card["due"].is_number(), "{due}");
        let search =
            json_output(&app.run(&["search", "--json", "deck:Default"]));
        assert!(search.is_object(), "{search}");
        json_card(&search, card_id);
        for args in [
            &["due", "--long", "--json"][..],
            &["search", "--long", "--json", "deck:Default"][..],
        ] {
            let value = json_output(&app.run(args));
            let card = json_card(&value, card_id);
            let fields = card["fields"]
                .as_object()
                .unwrap_or_else(|| panic!("fields object missing: {value}"));
            assert!(fields.contains_key("Front"), "{value}");
            assert!(fields.contains_key("Back"), "{value}");
            assert!(
                card["question"]
                    .as_str()
                    .is_some_and(|question| !question.is_empty()),
                "{value}"
            );
        }
    }
}

#[test]
fn card_commands_work_end_to_end_with_json_status() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let created = app.run(&["deck-create", "Move Target"]);
    let target_id: i64 = created.split('\t').nth(1).unwrap().parse().unwrap();
    let card_id = add_basic_note(&app, "card command front", "back", &[]);
    let card = card_id.to_string();
    let due_line = format!("{card_id}\t");

    assert_eq!(
        app.run(&["card-suspend", &card]).trim_end(),
        format!("suspended\t{card_id}")
    );
    let due = app.run(&["due", "--limit", "50"]);
    assert!(
        !due.lines().any(|line| line.starts_with(&due_line)),
        "{due}"
    );

    let unsuspended = json_line(&app, &["--json", "card-unsuspend", &card]);
    assert_eq!(
        unsuspended,
        json!({"action": "card-unsuspend", "card_id": card_id})
    );
    let due = app.run(&["due", "--limit", "50"]);
    assert!(due.lines().any(|line| line.starts_with(&due_line)), "{due}");

    let suspended = json_line(&app, &["card-suspend", &card, "--json"]);
    assert_eq!(
        suspended,
        json!({"action": "card-suspend", "card_id": card_id})
    );
    let due = app.run(&["due", "--limit", "50"]);
    assert!(
        !due.lines().any(|line| line.starts_with(&due_line)),
        "{due}"
    );

    let moved = json_line(
        &app,
        &["card-move", &card, "--deck", "move target", "--json"],
    );
    assert_eq!(
        moved,
        json!({"action": "card-move", "card_id": card_id, "deck_id": target_id})
    );
    let info = json_line(&app, &["--json", "card-info", &card]);
    assert_eq!(info["card"]["deck_id"].as_i64(), Some(target_id));

    let deleted = json_line(&app, &["--json", "card-delete", &card]);
    assert_eq!(
        deleted,
        json!({"action": "card-delete", "card_id": card_id})
    );
    let stderr = app.failure(&["card-info", &card]);
    assert!(
        stderr.contains(&format!("card not found: {card_id}")),
        "{stderr}"
    );
    assert_eq!(app.run(&["search", "card command front"]).trim(), "");
    let stderr = app.failure(&["search", "bogus:1"]);
    assert!(stderr.contains("unsupported search operand"), "{stderr}");

    let second = add_basic_note(&app, "note delete front", "back", &[]);
    let note_id = stored_note_and_card(&app, second).0.id;
    let deleted_note =
        json_line(&app, &["note-delete", &note_id.to_string(), "--json"]);
    assert_eq!(
        deleted_note,
        json!({"action": "note-delete", "note_id": note_id})
    );
    assert_eq!(app.run(&["search", "note delete front"]).trim(), "");
}

#[expect(
    clippy::too_many_arguments,
    reason = "the fixture builds one note from its explicit parts"
)]
fn add_basic_note(
    app: &Isolated,
    front: &str,
    back: &str,
    tags: &[&str],
) -> i64 {
    let mut args = vec![
        "add-note", "--model", "Basic", "--deck", "1", "--field", front,
        "--field", back,
    ];
    for tag in tags {
        args.push("--tag");
        args.push(tag);
    }
    app.run(&args).trim().parse().unwrap()
}

fn stored_note_and_card(app: &Isolated, card_id: i64) -> (Note, Card) {
    let store = Collection::open(&app.collection()).unwrap();
    let card = store.card(card_id).unwrap().unwrap();
    let note = store.note(card.note_id).unwrap().unwrap();
    (note, card)
}

#[test]
fn json_math_failure_reports_failing_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "math-json");
    fs::write(
        app.config.join("ranki/config.toml"),
        "[ui]\nmath_syntax = 'typst'\n",
    )
    .unwrap();

    let output = app
        .command()
        .args([
            "add-note", "--model", "1", "--deck", "1", "--field", "$x^2",
            "--field", "Back", "--json",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let value = json_output(&String::from_utf8(output.stdout).unwrap());
    assert_eq!(value["error"], json!("invalid math"));
    assert_eq!(value["fields"][0]["field"], json!(0));
    assert!(
        value["fields"][0]["message"]
            .as_str()
            .is_some_and(|text| text.contains("math"))
    );
    assert!(!app.collection().exists() || stored_note_count(&app) == 0);
}

fn stored_note_count(app: &Isolated) -> usize {
    let store = Collection::open(&app.collection()).unwrap();
    store.find_cards("").unwrap().len()
}
