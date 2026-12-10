//! End-to-end coverage through the built binary.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::assert_is_empty,
    reason = "test assertions"
)]

use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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

    fn write_config(&self, ui: &str) {
        let path = self.config.join("ranki/config.toml");
        fs::write(path, format!("[ui]\n{ui}\n")).unwrap();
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

fn media_names(dir: &Path) -> Vec<String> {
    if !dir.exists() {
        return Vec::new();
    }
    let mut names = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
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

fn sync_temporary_names(dir: &Path) -> Vec<String> {
    let mut names = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            name.starts_with(".ranki-sync-")
                && Path::new(name).extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("tmp")
                })
        })
        .collect::<Vec<_>>();
    names.sort();
    names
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
fn explicit_data_and_config_dirs_work_without_home() {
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

#[test]
fn bare_invocation_prints_help_when_stdout_is_not_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app.command().output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Usage: ranki"), "{stdout}");
    assert!(stdout.contains("completions"), "{stdout}");
    assert!(!app.collection().exists());
}

#[test]
fn help_groups_sync_flags_and_lists_completions() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let help = app.run(&["--help"]);
    assert!(help.contains("Usage: ranki"), "{help}");
    assert!(help.contains("Sync options:"), "{help}");
    assert!(help.contains("--sync-hkey-file"), "{help}");
    assert!(help.contains("completions"), "{help}");
    let completion_help = app.run(&["completions", "--help"]);
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        assert!(completion_help.contains(shell), "{completion_help}");
    }
}

#[test]
fn version_works_on_the_root_command_and_subcommands() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let root = app.run(&["--version"]);
    assert!(root.starts_with("ranki "), "{root}");
    let subcommand = app.run(&["completions", "--version"]);
    assert!(subcommand.starts_with("ranki-completions "), "{subcommand}");
    assert_eq!(
        subcommand.trim_end().rsplit(' ').next(),
        root.trim_end().rsplit(' ').next()
    );
}

#[test]
fn completions_subcommand_prints_a_script_for_each_shell() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    for (shell, marker) in [
        ("bash", "complete -F _ranki"),
        ("zsh", "#compdef ranki"),
        ("fish", "complete -c ranki"),
        ("powershell", "Register-ArgumentCompleter"),
        ("elvish", "edit:completion:arg-completer[ranki]"),
    ] {
        let script = app.run(&["completions", shell]);
        assert!(script.contains(marker), "{shell}: {script}");
        assert!(script.contains("completions"), "{shell}: {script}");
    }
    assert!(!app.collection().exists());
}

#[test]
fn completion_env_registers_shell_support_without_starting_gui() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .env("_RANKI_COMPLETE", "bash")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("_RANKI_COMPLETE=\"bash\""), "{stdout}");
    assert!(stdout.contains("ranki"), "{stdout}");
    assert!(!app.collection().exists());
}

#[test]
fn completion_env_answers_the_completion_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .env("_RANKI_COMPLETE", "bash")
        .env("_CLAP_COMPLETE_INDEX", "1")
        .args(["--", "ranki", "com"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.lines().any(|line| line == "completions"), "{stdout}");
    assert!(!app.collection().exists());
}

#[test]
fn invalid_completion_env_fails_without_starting_gui() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .env("_RANKI_COMPLETE", "unknown-shell")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("unknown shell"), "{stderr}");
    assert!(!app.collection().exists());
}

#[test]
fn disabled_completion_env_runs_cli_normally() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    for value in ["0", ""] {
        let output = app
            .command()
            .env("_RANKI_COMPLETE", value)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{value}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("Usage: ranki"), "{value}: {stdout}");
        assert!(!app.collection().exists());
    }
}

#[test]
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
}

#[test]
fn missing_collection_is_created_only_in_the_isolated_data_root() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let path = app.collection();
    assert!(!path.exists());
    app.run(&["check"]);
    assert!(path.is_file());
    assert_eq!(path.parent(), Some(app.data.join("ranki").as_path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn invalid_rating_fails_without_creating_a_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app.command().args(["answer", "1", "9"]).output().unwrap();
    assert!(!output.status.success());
    assert!(!app.collection().exists());
}

#[test]
fn read_commands_fail_without_creating_a_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    for args in [
        &["decks"][..],
        &["due"],
        &["search", "front"],
        &["show", "1"],
        &["stats"],
        &["models"],
        &["deck-limits", "Default"],
        &["deck-limits", "Default", "--json"],
        &["rollover"],
        &["rollover", "--json"],
    ] {
        let stderr = app.failure(args);
        assert!(
            stderr.contains("cannot open collection"),
            "{args:?}: {stderr}"
        );
        assert!(!app.collection().exists(), "{args:?}");
    }
    assert!(fs::read_dir(&app.data).unwrap().next().is_none());
}

#[test]
fn answer_fails_without_creating_a_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let stderr = app.failure(&["answer", "1", "3"]);
    assert!(stderr.contains("cannot open collection"), "{stderr}");
    assert!(!app.collection().exists());
}

#[test]
fn empty_xdg_and_a_stray_appdata_do_not_move_the_data_directory() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let stray = dir.path().join("stray");
    let output = app
        .command()
        .env("HOME", &home)
        .env("XDG_DATA_HOME", "")
        .env("APPDATA", &stray)
        .env("LOCALAPPDATA", &stray)
        .args(["check"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(home.join(".local/share/ranki/collection.anki2").is_file());
    assert!(!stray.exists());
}

#[test]
fn collection_works_without_home_when_data_home_is_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .env_remove("HOME")
        .env_remove("RANKI_COLLECTION")
        .args(["check"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(app.collection().is_file());
}

#[test]
fn collection_works_without_home_with_isolated_config() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    fs::write(
        app.config.join("ranki/config.toml"),
        "[ui]\ntheme = 'dark'\n",
    )
    .unwrap();
    let output = app
        .command()
        .env_remove("HOME")
        .env_remove("RANKI_COLLECTION")
        .args(["check"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(app.collection().is_file());
}

#[test]
fn unknown_config_keys_are_reported_by_full_path() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    fs::write(
        app.config.join("ranki/config.toml"),
        "[ui]\nthem = 'dark'\n",
    )
    .unwrap();
    let output = app.command().args(["check"]).output().unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ui.them"), "{stderr}");
}

#[test]
fn deck_create_rename_and_remove_commands_update_the_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let path = app.collection();

    let created = app.run(&["deck-create", "Study::Languages"]);
    let fields: Vec<_> = created.trim().split('\t').collect();
    assert_eq!(fields[0], "created");
    assert_eq!(fields[2], "Study::Languages");
    let id: i64 = fields[1].parse().unwrap();
    assert!(id > 0);

    let renamed = app.run(&["deck-rename", &id.to_string(), "Learning"]);
    assert_eq!(renamed.trim(), format!("renamed\t{id}\tLearning"));
    assert!(app.run(&["decks"]).contains("Learning"));

    let card_id = app
        .run(&[
            "add-note",
            "--model",
            "1",
            "--deck",
            &id.to_string(),
            "--field",
            "deck command",
            "--field",
            "answer",
        ])
        .trim()
        .parse::<i64>()
        .unwrap();
    assert!(card_id > 0);

    let failure = app
        .command()
        .args(["deck-remove", &id.to_string()])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(
        String::from_utf8_lossy(&failure.stderr).contains("--force"),
        "{}",
        String::from_utf8_lossy(&failure.stderr)
    );

    let removed = app.run(&["deck-remove", &id.to_string(), "--force"]);
    assert_eq!(removed.trim(), format!("removed\t{id}\tLearning"));
    let decks = app.run(&["decks"]);
    assert!(!decks.contains("Learning"), "{decks}");

    let store = Collection::open(&path).unwrap();
    assert_eq!(store.find_cards("deck command").unwrap(), [] as [i64; 0]);
}

#[test]
fn deck_limits_and_rollover_round_trip_through_the_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let path = app.collection();

    let created = app.run(&["deck-create", "Study"]);
    let id: i64 = created.trim().split('\t').nth(1).unwrap().parse().unwrap();

    assert_eq!(
        app.run(&["deck-limits", "Study"]),
        "new_per_day\t20\nreviews_per_day\t200\n"
    );
    assert_eq!(
        app.run(&["deck-limits", &id.to_string(), "--new", "5"]),
        "new_per_day\t5\nreviews_per_day\t200\n"
    );
    assert_eq!(
        app.run(&["deck-limits", "study", "--reviews", "40", "--json"])
            .trim(),
        format!(
            "{{\"deck\":{id},\"name\":\"Study\",\"new_per_day\":5,\"reviews_per_day\":40}}"
        )
    );
    assert_eq!(
        app.run(&["deck-limits", "Default", "--json"]).trim(),
        "{\"deck\":1,\"name\":\"Default\",\"new_per_day\":20,\"reviews_per_day\":200}"
    );
    assert_eq!(app.run(&["rollover"]), "rollover\t4\n");
    assert_eq!(
        app.run(&["rollover", "--set", "9", "--json"]).trim(),
        "{\"rollover\":9}"
    );
    assert_eq!(app.run(&["rollover", "--json"]).trim(), "{\"rollover\":9}");

    let failure = app
        .command()
        .args(["deck-limits", "Study", "--new", "10000"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(
        String::from_utf8_lossy(&failure.stderr).contains("0 and 9999"),
        "{}",
        String::from_utf8_lossy(&failure.stderr)
    );

    let store = Collection::open(&path).unwrap();
    assert_eq!(store.anki_config().unwrap().rollover, 9);
    let settings = store.deck_settings(id).unwrap().unwrap();
    assert_eq!(settings.new_per_day, 5);
    assert_eq!(settings.reviews_per_day, 40);
}

#[test]
fn config_defaults_seed_a_new_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    fs::write(
        app.config.join("ranki/config.toml"),
        "[defaults]\nrollover = 7\nnew_per_day = 3\nreviews_per_day = 30\n",
    )
    .unwrap();

    let created = app.run(&["deck-create", "First"]);
    let id: i64 = created.trim().split('\t').nth(1).unwrap().parse().unwrap();

    assert_eq!(app.run(&["rollover", "--json"]).trim(), "{\"rollover\":7}");
    assert_eq!(
        app.run(&["deck-limits", "Default", "--json"]).trim(),
        "{\"deck\":1,\"name\":\"Default\",\"new_per_day\":3,\"reviews_per_day\":30}"
    );
    assert_eq!(
        app.run(&["deck-limits", "First", "--json"]).trim(),
        format!(
            "{{\"deck\":{id},\"name\":\"First\",\"new_per_day\":3,\"reviews_per_day\":30}}"
        )
    );
}

#[test]
fn deck_remove_refuses_to_delete_the_default_deck() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .args(["deck-remove", "1", "--force"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Default deck"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(app.run(&["decks"]).contains("Default"));
}

#[test]
fn export_flags_control_envelope_and_media() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "flags-source");
    let destination = Isolated::new(&dir, "flags-destination");
    let package = dir.path().join("flags.apkg");
    let package_arg = package.to_str().unwrap();

    source.run(&[
        "add-note",
        "--model",
        "1",
        "--deck",
        "1",
        "--field",
        "<img src=flag.png> flagged front",
        "--field",
        "back",
    ]);
    fs::create_dir_all(source.media()).unwrap();
    fs::write(source.media().join("flag.png"), b"image").unwrap();
    source.run(&[
        "export",
        package_arg,
        "--legacy",
        "--no-scheduling",
        "--no-deck-configs",
        "--no-media",
    ]);

    let bytes = fs::read(&package).unwrap();
    let names = String::from_utf8_lossy(&bytes);
    assert!(names.contains("collection.anki21"));
    assert!(names.contains("collection.anki2"));
    assert!(!names.contains("collection.anki21b"));

    let report = destination.run(&["import", package_arg]);
    assert!(report.contains("media=0"), "{report}");
    let media = destination.media();
    assert_eq!(fs::read_dir(&media).unwrap().count(), 0);
    assert_ne!(destination.run(&["search", "flagged"]).trim(), "");
}

#[test]
fn import_no_media_leaves_the_packages_media_out() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "import-media-source");
    let destination = Isolated::new(&dir, "import-media-destination");
    let package = dir.path().join("media.apkg");
    let package_arg = package.to_str().unwrap();

    source.run(&[
        "add-note",
        "--model",
        "1",
        "--deck",
        "1",
        "--field",
        "<img src=pic.png> front",
        "--field",
        "back",
    ]);
    fs::create_dir_all(source.media()).unwrap();
    fs::write(source.media().join("pic.png"), b"image").unwrap();
    source.run(&["export", package_arg]);

    let report = destination.run(&["import", package_arg, "--no-media"]);
    assert!(report.contains("cards=1 media=0"), "{report}");
    let media = destination.media();
    assert!(!media.join("pic.png").exists());
    assert!(!media.with_extension("media.db2").exists());
    assert_ne!(destination.run(&["search", "front"]).trim(), "");
}

#[test]
fn import_refuses_no_media_for_a_colpkg_restore() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "restore-media-source");
    let package = dir.path().join("backup.colpkg");
    let package_arg = package.to_str().unwrap();
    source.run(&["export-colpkg", package_arg]);

    let output = source
        .command()
        .args(["import", package_arg, "--yes", "--no-media"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--no-media"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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

#[test]
fn colpkg_import_requires_yes_for_any_filename() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    add_basic_note(&source, "colpkg front", "back", &[]);

    for (name, destination_name) in [
        ("backup.colpkg", "restore-colpkg"),
        ("backup.apkg", "restore-apkg"),
    ] {
        let package = dir.path().join(name);
        source.run(&["export-colpkg", package.to_str().unwrap()]);
        let destination = Isolated::new(&dir, destination_name);
        let stderr =
            destination.failure(&["import", package.to_str().unwrap()]);
        assert!(stderr.contains("--yes"), "{name}: {stderr}");
        assert!(!destination.collection().exists(), "{name}");

        let report =
            destination.run(&["import", package.to_str().unwrap(), "--yes"]);
        assert!(report.contains("restored"), "{name}: {report}");
        assert!(destination.collection().is_file(), "{name}");
    }
}

#[test]
fn apkg_named_colpkg_merges_without_yes() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    add_basic_note(&source, "merged front", "back", &[]);
    let package = dir.path().join("merge.colpkg");
    source.run(&["export", package.to_str().unwrap()]);

    let destination = Isolated::new(&dir, "destination");
    add_basic_note(&destination, "existing front", "back", &[]);
    let report = destination.run(&["import", package.to_str().unwrap()]);
    assert!(report.contains("notes=1"), "{report}");

    let store = Collection::open(&destination.collection()).unwrap();
    assert_eq!(store.find_cards("existing front").unwrap().len(), 1);
    assert_eq!(store.find_cards("merged front").unwrap().len(), 1);
    drop(store);
    assert!(
        !destination
            .collection()
            .with_extension("pre-restore.anki2")
            .exists()
    );
}

#[test]
fn apkg_import_json_emits_one_status_object() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "json-source");
    add_basic_note(&source, "json front", "back", &[]);
    let package = dir.path().join("json.apkg");
    source.run(&["export", package.to_str().unwrap()]);

    let destination = Isolated::new(&dir, "json-destination");
    let report =
        destination.run(&["--json", "import", package.to_str().unwrap()]);
    let status: serde_json::Value =
        serde_json::from_str(report.trim()).unwrap();
    assert_eq!(status["action"], "import");
    assert_eq!(status["notes"], 1);
    assert_eq!(status["new"], 1);
    assert_eq!(status["cards"], 1);
    assert_eq!(status["media"], 0);
}

#[cfg(target_os = "linux")]
#[test]
fn colpkg_restore_preflight_fails_when_sync_state_invalidation_fails() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    add_basic_note(&source, "restore front", "back", &[]);
    let package = dir.path().join("backup.colpkg");
    source.run(&["export-colpkg", package.to_str().unwrap()]);

    let destination = Isolated::new(&dir, "destination");
    let data_dir = destination.data.join("ranki/ranki-sync.json");
    fs::create_dir_all(&data_dir).unwrap();
    let sync_state = data_dir.join("ranki-sync.json");
    symlink("/proc/self/mem", &sync_state).unwrap();
    // /proc/self/mem is a regular file whose reads fail for root and unprivileged users.

    let run = |args: &[&str]| -> String {
        let output = destination
            .command()
            .args(["--data-dir", data_dir.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "command failed: {args:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let failure = |args: &[&str]| -> String {
        let output = destination
            .command()
            .args(["--data-dir", data_dir.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "command unexpectedly succeeded: {args:?}"
        );
        String::from_utf8(output.stderr).unwrap()
    };

    run(&["check"]);
    run(&[
        "add-note",
        "--model",
        "Basic",
        "--deck",
        "1",
        "--field",
        "destination front",
        "--field",
        "back",
    ]);
    let collection = data_dir.join("collection.anki2");
    let collection_before = fs::read(&collection).unwrap();
    let state_target = fs::read_link(&sync_state).unwrap();

    let stderr = failure(&["import", package.to_str().unwrap(), "--yes"]);
    assert!(stderr.contains("sync state preflight failed"), "{stderr}");

    assert_eq!(fs::read(&collection).unwrap(), collection_before);
    assert_eq!(run(&["search", "restore front"]).trim(), "");
    assert_eq!(run(&["search", "destination front"]).lines().count(), 1);

    assert!(data_dir.is_dir());
    assert_eq!(fs::read_link(&sync_state).unwrap(), state_target);
    let backups: Vec<_> = fs::read_dir(&data_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("pre-restore"))
        .collect();
    assert!(backups.is_empty(), "{backups:?}");
    let temporaries = sync_temporary_names(&data_dir);
    assert!(temporaries.is_empty(), "{temporaries:?}");
}

#[test]
fn colpkg_restore_invalidates_sync_state_without_temporary_files() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    add_basic_note(&source, "clean front", "back", &[]);
    let package = dir.path().join("backup.colpkg");
    source.run(&["export-colpkg", package.to_str().unwrap()]);

    let destination = Isolated::new(&dir, "destination");
    destination.run(&["check"]);
    let sync_state = destination.data.join("ranki/ranki-sync.json");
    fs::write(&sync_state, r#"{"last_local_mod":7,"kept":true}"#).unwrap();

    let output = destination
        .command()
        .args(["import", package.to_str().unwrap(), "--yes"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("sync state could not be invalidated"),
        "{stderr}"
    );

    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(&sync_state).unwrap()).unwrap();
    assert_eq!(state["last_local_mod"], 0);
    assert_eq!(state["kept"], true);
    let temporaries = sync_temporary_names(sync_state.parent().unwrap());
    assert!(temporaries.is_empty(), "{temporaries:?}");
}

#[test]
fn failed_colpkg_restore_leaves_the_collection_usable() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "source");
    add_basic_note(&source, "restore front", "back", &[]);
    let package = dir.path().join("backup.colpkg");
    source.run(&["export-colpkg", package.to_str().unwrap()]);

    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    add_basic_note(&app, "kept front", "back", &[]);
    let sync_state = app.data.join("ranki/ranki-sync.json");
    fs::write(&sync_state, r#"{"last_local_mod":7,"kept":true}"#).unwrap();
    let collection = app.collection();
    let untouched = fs::read(&collection).unwrap();
    let media = app.media();
    let _ = fs::remove_dir(&media);
    // A file where the media directory belongs fails the restore after the
    // sync state invalidation is committed and before the collection is
    // replaced.
    fs::write(&media, b"not a directory").unwrap();

    let stderr = app.failure(&["import", package.to_str().unwrap(), "--yes"]);
    assert!(!stderr.is_empty(), "the restore reports a failure");

    assert_eq!(fs::read(&collection).unwrap(), untouched);
    assert_eq!(app.run(&["search", "kept front"]).lines().count(), 1);
    let state: Value =
        serde_json::from_slice(&fs::read(&sync_state).unwrap()).unwrap();
    assert_eq!(state["last_local_mod"], 7, "the state file is put back");
    let temporaries = sync_temporary_names(sync_state.parent().unwrap());
    assert!(temporaries.is_empty(), "{temporaries:?}");
}

#[test]
fn invalid_import_update_policy_is_rejected_before_sync() {
    let dir = tempfile::tempdir().unwrap();
    let isolated = Isolated::new(&dir, "invalid-policy");
    let output = isolated
        .command()
        .args(["import", "missing.apkg", "--update-notes", "newer"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid update condition"), "{stderr}");
}

fn connect_ready_line(child: &mut Child) -> String {
    let stderr = child.stderr.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let read = BufReader::new(stderr).read_line(&mut line);
        let _ = sender.send((read, line));
    });
    let (read, line) = receiver
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|error| {
            let _ = child.kill();
            let _ = child.wait();
            panic!("connect child did not become ready: {error}");
        });
    child.kill().unwrap();
    child.wait().unwrap();
    read.unwrap();
    line
}

#[test]
fn connect_creates_a_missing_collection_and_reports_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert!(!app.collection().exists());

    let mut child = app
        .command()
        .args(["connect", "--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let line = connect_ready_line(&mut child);
    assert_eq!(line.trim(), format!("listening on 127.0.0.1:{port}"));
    assert!(app.collection().is_file());
}

#[test]
fn connect_port_zero_reports_the_bound_port() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let mut child = app
        .command()
        .args(["connect", "--port", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let line = connect_ready_line(&mut child);
    let address = line.trim();
    let port = address
        .strip_prefix("listening on 127.0.0.1:")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert_ne!(port, 0);
    assert!(app.collection().is_file());
}

#[test]
fn corrupt_collection_error_names_the_collection_path() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let collection = app.collection();
    fs::create_dir_all(collection.parent().unwrap()).unwrap();
    fs::write(&collection, b"not a sqlite database").unwrap();

    let stderr = app.failure(&["decks"]);
    assert!(stderr.contains("cannot open collection"), "{stderr}");
    assert!(
        stderr.contains(&collection.display().to_string()),
        "{stderr}"
    );
}

#[test]
fn deck_names_work_for_add_note_due_stats_and_show() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["deck-create", "Study::Languages"]);

    let add_args = [
        "add-note",
        "--model",
        "Basic",
        "--deck",
        "study::languages",
        "--field",
        "named deck front",
        "--field",
        "answer",
    ];
    let card_id = app.run(&add_args).trim().parse::<i64>().unwrap();
    assert!(card_id > 0);

    assert_eq!(
        app.run(&["search", "named deck"]).trim(),
        card_id.to_string()
    );

    let due = app.run(&["due", "--deck", "STUDY::LANGUAGES"]);
    let prefix = format!("{card_id}\t");
    assert!(due.lines().any(|line| line.starts_with(&prefix)), "{due}");

    let stats = app.run(&["stats", "--deck", "study::languages"]);
    assert!(stats.contains("total=1"), "{stats}");

    let shown = app.run(&["show", &card_id.to_string()]);
    assert!(shown.contains(&format!("card\t{card_id}\t")), "{shown}");
    assert!(shown.contains("Study::Languages"), "{shown}");
    assert!(shown.contains("Basic"), "{shown}");
    assert!(shown.contains("Front\tnamed deck front"), "{shown}");
    assert!(shown.contains("Back\tanswer"), "{shown}");
}

#[test]
fn empty_default_deck_resolves_by_name_and_id() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["deck-create", "Other"]);
    let decks = app.run(&["decks"]);
    assert!(!decks.contains("Default"), "{decks}");

    let card_id = app
        .run(&[
            "add-note",
            "--model",
            "Basic",
            "--deck",
            "default",
            "--field",
            "default deck front",
            "--field",
            "answer",
        ])
        .trim()
        .parse::<i64>()
        .unwrap();
    assert!(card_id > 0);
    assert!(app.run(&["stats", "--deck", "1"]).contains("total=1"));
    let due = app.run(&["due", "--deck", "Default"]);
    assert!(due.contains(&card_id.to_string()), "{due}");
    let shown = app.run(&["show", &card_id.to_string()]);
    assert!(shown.contains("Default"), "{shown}");
}

#[test]
fn explicit_sync_reports_missing_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .env_remove("RANKI_SYNC_HKEY")
        .env_remove("RANKI_SYNC_USERNAME")
        .env_remove("RANKI_SYNC_PASSWORD")
        .args(["sync"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("no sync credentials are available"),
        "{stderr}"
    );
}

#[test]
fn no_sync_is_rejected_for_the_sync_command() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    for args in [["--no-sync", "sync"], ["sync", "--no-sync"]] {
        let stderr = app.failure(&args);
        assert!(stderr.contains("--no-sync"), "{args:?}: {stderr}");
    }
    assert!(!app.collection().exists());
}

#[test]
fn export_commands_report_success_and_require_force_for_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&[
        "add-note",
        "--model",
        "Basic",
        "--deck",
        "1",
        "--field",
        "export front",
        "--field",
        "answer",
    ]);
    let apkg = dir.path().join("backup.apkg");
    let colpkg = dir.path().join("backup.colpkg");

    for (command, package) in [("export", &apkg), ("export-colpkg", &colpkg)] {
        let package_arg = package.to_str().unwrap();
        let output = app.run(&[command, package_arg]);
        assert!(output.contains("exported"), "{output}");
        assert!(output.contains(package_arg), "{output}");
        assert!(package.is_file());

        let stderr = app.failure(&[command, package_arg]);
        assert!(stderr.contains("--force"), "{stderr}");

        let output = app.run(&[command, package_arg, "--force"]);
        assert!(output.contains("exported"), "{output}");
    }
}

#[cfg(unix)]
#[test]
fn export_refuses_a_dangling_symlink_destination() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let target = dir.path().join("missing-target.apkg");
    let link = dir.path().join("backup.apkg");
    symlink(&target, &link).unwrap();

    let stderr = app.failure(&["export", link.to_str().unwrap()]);
    assert!(stderr.contains("already exists"), "{stderr}");
    assert!(!target.exists());
}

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
fn full_sync_requires_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    for flag in ["--full-upload", "--full-download"] {
        let stderr = app.failure(&["sync", flag]);
        assert!(stderr.contains("--yes"), "{stderr}");
    }
}

#[test]
fn help_documents_flags_and_search_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let due = app.run(&["due", "--help"]);
    assert!(due.contains("default: 20"), "{due}");
    let add = app.run(&["add-note", "--help"]);
    assert!(add.contains("field order"), "{add}");
    let remove = app.run(&["deck-remove", "--help"]);
    assert!(remove.contains("contain cards"), "{remove}");
    let search = app.run(&["search", "--help"]);
    for token in [
        "deck:",
        "tag:",
        "note:",
        "is:",
        "prop:due",
        "prop:ivl",
        "quoted text",
        "*",
        "one card id per line",
    ] {
        assert!(search.contains(token), "missing {token}: {search}");
    }
}

#[test]
fn search_prop_due_skips_new_cards() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let answered = add_basic_note(&app, "answered front", "back", &[]);
    add_basic_note(&app, "fresh front", "back", &[]);
    app.run(&["answer", &answered.to_string(), "3"]);

    assert_eq!(
        app.run(&["search", "prop:due>=-1"]).trim(),
        answered.to_string()
    );
    assert_eq!(app.run(&["search", "prop:due<0"]).trim(), "");
    assert_eq!(
        app.run(&["search", "prop:ivl>=0"]).trim().lines().count(),
        2
    );
}

#[test]
fn deleting_a_note_removes_the_media_only_it_used() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let mut cards = Vec::new();
    for (name, rect) in [
        ("first.png", "0.1,0.1,0.2,0.2"),
        ("second.png", "0.3,0.3,0.1,0.1"),
    ] {
        let image = dir.path().join(name);
        fs::write(&image, format!("fake {name}")).unwrap();
        let card = app.run(&[
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            image.to_str().unwrap(),
            "--rect",
            rect,
        ]);
        cards.push(card.trim().parse::<i64>().unwrap());
    }
    let media = app.media();
    assert_eq!(media_names(&media), ["first.png", "second.png"]);

    let note = stored_note_and_card(&app, cards[0]).0.id;
    let output = app
        .command()
        .args(["note-delete", &note.to_string()])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("removed 1 unused file"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(media_names(&media), ["second.png"]);
}

#[test]
fn image_occlusion_failures_clean_up_staged_and_reserved_media() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let image = dir.path().join("diagram.png");
    fs::write(&image, b"fake png").unwrap();
    let image_arg = image.to_str().unwrap();
    let media = app.data.join("ranki/collection.media");
    let invalid_deck = [
        "add-image-occlusion",
        "--deck",
        "999",
        "--image",
        image_arg,
        "--rect",
        "0.1,0.1,0.2,0.2",
    ];

    let stderr = app.failure(&invalid_deck);
    assert!(stderr.contains("deck 999"), "{stderr}");
    assert!(media_names(&media).is_empty(), "{:?}", media_names(&media));

    let valid = [
        "add-image-occlusion",
        "--deck",
        "1",
        "--image",
        image_arg,
        "--rect",
        "0.1,0.1,0.2,0.2",
    ];
    let first = app.run(&valid);
    assert!(first.trim().parse::<i64>().is_ok(), "{first}");
    assert_eq!(media_names(&media), ["diagram.png"]);

    fs::remove_file(media.join("diagram.png")).unwrap();
    let stderr = app.failure(&valid);
    assert!(stderr.contains("duplicate"), "{stderr}");
    assert!(media_names(&media).is_empty(), "{:?}", media_names(&media));
}

#[cfg(unix)]
#[test]
fn image_occlusion_stdout_failure_keeps_committed_media() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let image = dir.path().join("diagram.png");
    fs::write(&image, b"fake png").unwrap();
    let media = app.media();

    let full = fs::File::options().write(true).open("/dev/full").unwrap();
    let output = app
        .command()
        .args([
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            image.to_str().unwrap(),
            "--rect",
            "0.1,0.1,0.2,0.2",
        ])
        .stdout(Stdio::from(full))
        .output()
        .unwrap();
    assert!(!output.status.success(), "command unexpectedly succeeded");
    assert_eq!(fs::read(media.join("diagram.png")).unwrap(), b"fake png");
    assert!(app.run(&["stats"]).contains("total=1"));
}

#[cfg(unix)]
#[test]
fn image_occlusion_publishes_media_like_a_plain_write() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let image = dir.path().join("diagram.png");
    fs::write(&image, b"fake png").unwrap();
    app.run(&[
        "add-image-occlusion",
        "--deck",
        "1",
        "--image",
        image.to_str().unwrap(),
        "--rect",
        "0.1,0.1,0.2,0.2",
    ]);

    let media = app.media();
    let probe = media.join("plain.bin");
    fs::write(&probe, b"x").unwrap();
    let expected = fs::metadata(&probe).unwrap().permissions().mode() & 0o777;
    let published = fs::metadata(media.join("diagram.png"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        published, expected,
        "the published media file keeps the mode a plain write in the same directory gives"
    );
}

#[test]
fn image_occlusion_keeps_an_existing_media_file() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let media = app.data.join("ranki/collection.media");
    fs::create_dir_all(&media).unwrap();
    fs::write(media.join("diagram.png"), b"original").unwrap();
    let image = dir.path().join("diagram.png");
    fs::write(&image, b"replacement").unwrap();

    let stderr = app.failure(&[
        "add-image-occlusion",
        "--deck",
        "1",
        "--image",
        image.to_str().unwrap(),
        "--rect",
        "0.1,0.1,0.2,0.2",
    ]);
    assert!(stderr.contains("media file already exists"), "{stderr}");
    assert_eq!(fs::read(media.join("diagram.png")).unwrap(), b"original");
    assert_eq!(media_names(&media), ["diagram.png"]);
    assert!(app.run(&["stats"]).contains("total=0"));
}

#[test]
fn models_include_ordered_field_and_template_names_without_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let models = app.run(&["models"]);
    let basic: Vec<_> = models
        .lines()
        .filter(|line| line.contains("\tBasic\t"))
        .collect();
    assert_eq!(basic.len(), 1, "{models}");
    let columns: Vec<_> = basic[0].split('\t').collect();
    assert_eq!(columns[1], "Basic");
    assert_eq!(columns[4], "Front");
    assert_eq!(columns[5], "Back");
    assert_eq!(columns[6], "Card 1");
    assert!(!models.contains("stock\t"), "{models}");
    assert_eq!(models.lines().count(), 6, "{models}");
    for name in [
        "Basic (and reversed card)",
        "Basic (optional reversed card)",
        "Basic (type in the answer)",
        "Cloze",
        "Image Occlusion",
    ] {
        assert!(
            models
                .lines()
                .any(|line| line.split('\t').nth(1) == Some(name)),
            "{name} is installed in a new collection: {models}"
        );
    }
}

#[test]
fn note_edit_keeps_card_identity_and_review_history() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "front", "back", &[]);
    app.run(&["answer", &card_id.to_string(), "3"]);

    let store = Collection::open(&app.collection()).unwrap();
    let card_before = store.card(card_id).unwrap().unwrap();
    let notes_before: Vec<_> = store
        .review_history()
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    drop(store);

    let (note, _) = stored_note_and_card(&app, card_id);
    app.run(&[
        "note-edit",
        &note.id.to_string(),
        "--field",
        "edited front",
        "--field",
        "back",
    ]);

    let store = Collection::open(&app.collection()).unwrap();
    let card_after = store.card(card_id).unwrap().unwrap();
    let notes_after: Vec<_> = store
        .review_history()
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(card_after.id, card_before.id);
    assert_eq!(card_after.reps, card_before.reps);
    assert_eq!(card_after.interval, card_before.interval);
    assert_eq!(card_after.due, card_before.due);
    assert_eq!(notes_after, notes_before);
    assert_eq!(notes_after.len(), 1);
}

#[test]
fn note_edit_moves_cards_to_a_deck_by_name_or_id() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let created = app.run(&["deck-create", "Target"]);
    let target_id: i64 =
        created.trim().split('\t').nth(1).unwrap().parse().unwrap();
    let card_id = add_basic_note(&app, "front", "back", &[]);
    let (note, _) = stored_note_and_card(&app, card_id);
    let note_id = note.id.to_string();

    app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "front",
        "--field",
        "back",
        "--deck",
        "target",
    ]);
    let (_, card) = stored_note_and_card(&app, card_id);
    assert_eq!(card.deck_id, target_id);

    let created = app.run(&["deck-create", "Second"]);
    let second_id: i64 =
        created.trim().split('\t').nth(1).unwrap().parse().unwrap();
    app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "front",
        "--field",
        "back",
        "--deck",
        &second_id.to_string(),
    ]);
    let (_, card) = stored_note_and_card(&app, card_id);
    assert_eq!(card.deck_id, second_id);
}

#[test]
fn note_edit_preserves_tags_when_omitted_and_clears_them_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "old front", "back", &["keep", "other"]);
    let (note, _) = stored_note_and_card(&app, card_id);
    let note_id = note.id.to_string();

    app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "front two",
        "--field",
        "back",
    ]);
    let (preserved, _) = stored_note_and_card(&app, card_id);
    assert_eq!(preserved.tags, ["keep", "other"]);

    app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "front three",
        "--field",
        "back",
        "--clear-tags",
    ]);
    let (cleared, _) = stored_note_and_card(&app, card_id);
    assert_eq!(cleared.tags, [] as [String; 0]);

    let stderr = app.failure(&[
        "note-edit",
        &note_id,
        "--field",
        "front four",
        "--field",
        "back",
        "--tag",
        "x",
        "--clear-tags",
    ]);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    let (unchanged, _) = stored_note_and_card(&app, card_id);
    assert_eq!(unchanged.fields, ["front three", "back"]);
}

#[test]
fn note_edit_rejects_a_stale_expected_modified() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "stale front", "back", &[]);
    let (note, _) = stored_note_and_card(&app, card_id);
    let note_id = note.id.to_string();
    let stale = (note.modified - 1).to_string();

    let stderr = app.failure(&[
        "note-edit",
        &note_id,
        "--field",
        "changed front",
        "--field",
        "back",
        "--expected-modified",
        &stale,
    ]);
    assert!(stderr.contains("note changed"), "{stderr}");
    let (unchanged, _) = stored_note_and_card(&app, card_id);
    assert_eq!(unchanged.fields, ["stale front", "back"]);

    let shown = app.run(&["show", &card_id.to_string()]);
    let modified = shown_note_modified(&shown).to_string();
    let output = app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "fresh front",
        "--field",
        "back",
        "--expected-modified",
        &modified,
    ]);
    assert!(output.starts_with("edited\t"), "{output}");
}

#[test]
fn note_edit_updates_fields_replaces_tags_and_reports_modified() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "old front", "old back", &["old"]);
    let (before, card_before) = stored_note_and_card(&app, card_id);

    let shown = app.run(&["show", &card_id.to_string()]);
    assert_eq!(shown_note_modified(&shown), before.modified);

    let note_id = before.id.to_string();
    let expected = before.modified.to_string();
    let output = app.run(&[
        "note-edit",
        &note_id,
        "--field",
        "new front",
        "--field",
        "new back",
        "--tag",
        "alpha",
        "--tag",
        "beta",
        "--expected-modified",
        &expected,
    ]);
    let columns: Vec<_> = output.trim().split('\t').collect();
    assert_eq!(columns.len(), 3, "{output}");
    assert_eq!(columns[0], "edited");
    assert_eq!(columns[1], note_id);
    let modified: i64 = columns[2].parse().unwrap();

    let (after, card_after) = stored_note_and_card(&app, card_id);
    assert_eq!(after.fields, ["new front", "new back"]);
    assert_eq!(after.tags, ["alpha", "beta"]);
    assert_eq!(after.modified, modified);
    assert_eq!(card_after.id, card_before.id);
    assert_eq!(card_after.note_id, after.id);
    assert_eq!(card_after.deck_id, card_before.deck_id);
}

#[test]
fn note_edit_validates_note_fields_and_field_contract() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "valid front", "back", &[]);
    let (note, _) = stored_note_and_card(&app, card_id);
    let note_id = note.id.to_string();

    let stderr = app.failure(&[
        "note-edit",
        "999999",
        "--field",
        "front",
        "--field",
        "back",
    ]);
    assert!(stderr.contains("note not found: 999999"), "{stderr}");

    let stderr = app.failure(&["note-edit", &note_id, "--field", "only"]);
    assert!(
        stderr.contains("1 fields for Basic; expected 2 in order: Front, Back"),
        "{stderr}"
    );

    let stderr = app.failure(&[
        "note-edit",
        &note_id,
        "--field",
        "one",
        "--field",
        "two",
        "--field",
        "three",
    ]);
    assert!(
        stderr.contains("3 fields for Basic; expected 2 in order: Front, Back"),
        "{stderr}"
    );

    let stderr = app.failure(&[
        "note-edit",
        &note_id,
        "--field",
        "   ",
        "--field",
        "back",
    ]);
    assert!(stderr.contains("first field must not be empty"), "{stderr}");

    let stderr = app.failure(&["note-edit", &note_id]);
    assert!(stderr.contains("--field"), "{stderr}");

    let (unchanged, _) = stored_note_and_card(&app, card_id);
    assert_eq!(unchanged.fields, ["valid front", "back"]);
}

#[test]
fn note_edit_without_a_deck_leaves_split_cards_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let created = app.run(&["deck-create", "Other"]);
    let other_id: i64 =
        created.trim().split('\t').nth(1).unwrap().parse().unwrap();
    let added = app.run(&[
        "add-note",
        "--model",
        "Basic (and reversed card)",
        "--deck",
        "1",
        "--field",
        "front",
        "--field",
        "back",
    ]);
    let card_id = added.lines().next().unwrap().parse().unwrap();
    let (note, _) = stored_note_and_card(&app, card_id);
    let mut store = Collection::open(&app.collection()).unwrap();
    let mut cards = store.find_cards("").unwrap();
    cards.sort_unstable();
    assert_eq!(cards.len(), 2);
    let mut card = store.card(cards[1]).unwrap().unwrap();
    card.deck_id = other_id;
    store.update_card(&card, card.modified).unwrap();
    drop(store);

    app.run(&[
        "note-edit",
        &note.id.to_string(),
        "--field",
        "edited front",
        "--field",
        "back",
    ]);

    let store = Collection::open(&app.collection()).unwrap();
    let mut decks: Vec<_> = cards
        .iter()
        .map(|id| store.card(*id).unwrap().unwrap().deck_id)
        .collect();
    decks.sort_unstable();
    assert_eq!(decks, [1, other_id]);
}

#[test]
fn occlusion_markers_cannot_be_mixed_with_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let output = app
        .command()
        .args([
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            "/tmp/diagram.png",
            "--occlusion",
            "{{c1::image-occlusion:rect:left=.1:top=.1:width=.2:height=.2}}",
            "--rect",
            "0.1,0.1,0.2,0.2",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn rating_words_are_accepted_for_answer() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = app
        .run(&[
            "add-note",
            "--model",
            "Basic",
            "--deck",
            "1",
            "--field",
            "rated front",
            "--field",
            "answer",
        ])
        .trim()
        .parse::<i64>()
        .unwrap();

    let output = app.run(&["answer", &card_id.to_string(), "GOOD"]);
    assert!(output.contains(&card_id.to_string()), "{output}");
}

#[test]
fn unknown_deck_names_fail_instead_of_empty_results() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let cases: [&[&str]; 3] = [
        &[
            "add-note", "--model", "Basic", "--deck", "Nope", "--field",
            "question", "--field", "answer",
        ],
        &["due", "--deck", "Nope"],
        &["stats", "--deck", "Nope"],
    ];
    for args in cases {
        let stderr = app.failure(args);
        assert!(stderr.contains("deck not found: Nope"), "{stderr}");
    }
    assert!(app.run(&["stats"]).contains("total=0"));
}

#[test]
fn numeric_deck_names_work_when_no_deck_id_matches() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let created = app.run(&["deck-create", "123"]);
    let deck_id: i64 =
        created.trim().split('\t').nth(1).unwrap().parse().unwrap();

    let card_id = app
        .run(&[
            "add-note",
            "--model",
            "Basic",
            "--deck",
            "123",
            "--field",
            "numeric deck front",
            "--field",
            "answer",
        ])
        .trim()
        .parse::<i64>()
        .unwrap();
    assert!(card_id > 0);

    let stats = app.run(&["stats", "--deck", "123"]);
    assert!(stats.contains("total=1"), "{stats}");
    let by_id = app.run(&["stats", "--deck", &deck_id.to_string()]);
    assert!(by_id.contains("total=1"), "{by_id}");
}

#[test]
fn decks_json_includes_default_deck() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.run(&["check"]);
    let value = json_output(&app.run(&["decks", "--json"]));
    let decks = value["decks"].as_array().unwrap();
    let default = decks
        .iter()
        .find(|deck| deck["name"].as_str() == Some("Default"))
        .unwrap_or_else(|| panic!("Default deck missing: {value}"));
    assert_eq!(default["id"].as_i64(), Some(1));
}

#[test]
fn json_cards_include_due_search_and_long_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "json front", "json back", &[]);

    let due = json_output(&app.run(&["due", "--json"]));
    assert!(due.is_object(), "{due}");
    let due_card = json_card(&due, card_id);
    assert!(due_card["deck_id"].is_number(), "{due}");
    assert!(due_card["due"].is_number(), "{due}");

    let search = json_output(&app.run(&["search", "--json", "deck:Default"]));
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

#[test]
fn show_json_includes_card_deck_note_and_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "shown front", "shown back", &[]);

    let shown =
        json_output(&app.run(&["show", &card_id.to_string(), "--json"]));
    for key in ["card", "deck", "note", "fields"] {
        assert!(shown[key].is_object(), "{key} missing: {shown}");
    }
    assert_eq!(shown["card"]["card_id"].as_i64(), Some(card_id));
    let fields = shown["fields"].as_object().unwrap();
    assert!(fields.contains_key("Front"), "{shown}");
    assert!(fields.contains_key("Back"), "{shown}");
}

#[test]
fn stats_and_models_json_have_expected_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    add_basic_note(&app, "stats front", "stats back", &[]);

    let stats = json_output(&app.run(&["stats", "--json"]));
    assert!(stats.is_object(), "{stats}");
    for key in ["new", "learning", "review", "total"] {
        assert!(stats[key].is_number(), "{key} missing: {stats}");
    }
    assert_eq!(stats["total"].as_i64(), Some(1));

    let value = json_output(&app.run(&["models", "--json"]));
    let models = value["models"].as_array().unwrap();
    let basic = models
        .iter()
        .find(|model| model["name"].as_str() == Some("Basic"))
        .unwrap_or_else(|| panic!("Basic model missing: {value}"));
    assert_eq!(basic["id"].as_str(), Some("1"));
    let fields = basic["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 2, "{value}");
    assert_eq!(fields[0].as_str(), Some("Front"));
    assert_eq!(fields[1].as_str(), Some("Back"));
    assert!(!basic["templates"].as_array().unwrap().is_empty());
}

#[test]
fn answer_json_reports_updated_card_schedule() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "answer front", "answer back", &[]);

    let answer = json_output(&app.run(&[
        "answer",
        &card_id.to_string(),
        "good",
        "--json",
    ]));
    assert_eq!(answer["card_id"].as_i64(), Some(card_id));
    for key in ["due", "interval", "factor"] {
        assert!(answer[key].is_number(), "{key} missing: {answer}");
    }
    assert!(answer.get("ease").is_some(), "{answer}");
}

#[test]
fn deck_names_work_for_rename_remove_and_image_occlusion() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let created = app.run(&["deck-create", "Temporary"]);
    assert!(created.contains("Temporary"), "{created}");

    let image = dir.path().join("diagram.png");
    fs::write(&image, b"fake png").unwrap();
    let added = app.run(&[
        "add-image-occlusion",
        "--deck",
        "Default",
        "--image",
        image.to_str().unwrap(),
        "--rect",
        "0.1,0.1,0.2,0.2",
    ]);
    assert!(added.trim().parse::<i64>().unwrap() > 0, "{added}");
    assert_eq!(media_names(&app.media()), ["diagram.png"]);

    let renamed = app.run(&["deck-rename", "Temporary", "Renamed Deck"]);
    assert!(renamed.contains("Renamed Deck"), "{renamed}");
    let decks = app.run(&["decks"]);
    assert!(decks.contains("Renamed Deck"), "{decks}");
    assert!(!decks.contains("Temporary"), "{decks}");

    let removed = app.run(&["deck-remove", "Renamed Deck"]);
    assert!(removed.contains("Renamed Deck"), "{removed}");
    assert!(!app.run(&["decks"]).contains("Renamed Deck"));
}

#[test]
fn note_edit_with_a_tag_preserves_fields_and_rejects_single_field() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "tagged front", "tagged back", &[]);
    let (note, _) = stored_note_and_card(&app, card_id);
    let note_id = note.id.to_string();

    let edited = app.run(&["note-edit", &note_id, "--tag", "one"]);
    assert!(edited.starts_with("edited\t"), "{edited}");
    let (after, _) = stored_note_and_card(&app, card_id);
    assert_eq!(after.fields, ["tagged front", "tagged back"]);
    assert_eq!(after.tags, ["one"]);

    let stderr = app.failure(&["note-edit", &note_id, "--field", "only"]);
    assert!(
        stderr.contains("1 fields for Basic; expected 2 in order: Front, Back"),
        "{stderr}"
    );
    let (unchanged, _) = stored_note_and_card(&app, card_id);
    assert_eq!(unchanged.fields, ["tagged front", "tagged back"]);
}

#[test]
fn due_rejects_zero_limit_as_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");

    let output = app
        .command()
        .args(["due", "--limit", "0"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("invalid value"), "{stderr}");
    assert!(stderr.contains("limit"), "{stderr}");
}

#[test]
fn search_accepts_a_leading_hyphen_query() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let card_id = add_basic_note(&app, "-foo literal query", "answer", &[]);

    assert_eq!(app.run(&["search", "-foo"]).trim(), card_id.to_string());
}

#[test]
fn global_data_dir_creates_collection_in_custom_directory() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let custom = dir.path().join("custom-data");

    app.run(&["--data-dir", custom.to_str().unwrap(), "check"]);
    let decks = app.run(&["--data-dir", custom.to_str().unwrap(), "decks"]);
    assert!(decks.contains("Default"), "{decks}");
    assert!(custom.join("collection.anki2").is_file());
    assert!(!app.collection().exists());
}

#[test]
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

#[test]
fn note_delete_removes_every_card_on_the_note_and_keeps_other_notes() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let target_cards: Vec<i64> = app
        .run(&[
            "add-note",
            "--model",
            "Basic (and reversed card)",
            "--deck",
            "1",
            "--field",
            "note delete target",
            "--field",
            "back",
        ])
        .lines()
        .map(|line| line.parse().unwrap())
        .collect();
    assert_eq!(target_cards.len(), 2);
    let kept_card = add_basic_note(&app, "note delete kept", "back", &[]);
    let target_note = stored_note_and_card(&app, target_cards[0]).0.id;
    let kept_note = stored_note_and_card(&app, kept_card).0.id;
    assert_ne!(target_note, kept_note);

    let deleted =
        json_line(&app, &["note-delete", &target_note.to_string(), "--json"]);
    assert_eq!(
        deleted,
        json!({"action": "note-delete", "note_id": target_note})
    );

    let store = Collection::open(&app.collection()).unwrap();
    assert_eq!(store.find_cards("").unwrap(), [kept_card]);
    for card in target_cards {
        assert!(store.card(card).unwrap().is_none());
    }
    assert!(store.note(target_note).unwrap().is_none());
    assert_eq!(store.card(kept_card).unwrap().unwrap().note_id, kept_note);
    assert!(store.note(kept_note).unwrap().is_some());
    drop(store);
    assert_eq!(app.run(&["search", "note delete target"]).trim(), "");
    assert_eq!(app.run(&["search", "note delete kept"]).lines().count(), 1);
}

#[test]
fn help_lists_json_output_and_card_commands() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let help = app.run(&["--help"]);
    for name in [
        "--json",
        "card-info",
        "card-suspend",
        "card-unsuspend",
        "card-move",
        "card-delete",
        "note-delete",
    ] {
        assert!(help.contains(name), "missing {name}: {help}");
    }
    let move_help = app.run(&["card-move", "--help"]);
    assert!(move_help.contains("--deck"), "{move_help}");
}

#[test]
fn card_info_rejects_a_missing_collection_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    let stderr = app.failure(&["card-info", "1"]);
    assert!(stderr.contains("cannot open collection"), "{stderr}");
    assert!(!app.collection().exists());
}

#[test]
fn card_mutations_report_a_missing_card_in_an_existing_collection() {
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&str, &[&str]); 5] = [
        ("suspend", &["card-suspend", "1"]),
        ("unsuspend", &["card-unsuspend", "1"]),
        ("move", &["card-move", "1", "--deck", "1"]),
        ("delete", &["card-delete", "1"]),
        ("note-delete", &["note-delete", "1"]),
    ];
    for (name, args) in cases {
        let app = Isolated::new(&dir, name);
        app.run(&["check"]);
        let stderr = app.failure(args);
        let expected = if name == "note-delete" {
            "note not found: 1"
        } else {
            "card not found: 1"
        };
        assert!(stderr.contains(expected), "{name}: {stderr}");
    }
}

#[test]
fn card_mutations_fail_without_creating_a_collection() {
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&str, &[&str]); 5] = [
        ("suspend", &["card-suspend", "1"]),
        ("unsuspend", &["card-unsuspend", "1"]),
        ("move", &["card-move", "1", "--deck", "1"]),
        ("delete", &["card-delete", "1"]),
        ("note-delete", &["note-delete", "1"]),
    ];
    for (name, args) in cases {
        let app = Isolated::new(&dir, name);
        let stderr = app.failure(args);
        assert!(
            stderr.contains("cannot open collection"),
            "{name}: {stderr}"
        );
        assert!(!app.collection().exists(), "{name}");
    }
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

fn shown_note_modified(output: &str) -> i64 {
    let line = output
        .lines()
        .find(|line| line.starts_with("note\t"))
        .unwrap();
    let columns: Vec<_> = line.split('\t').collect();
    assert_eq!(columns.get(5), Some(&"modified"), "{line}");
    columns.get(6).unwrap().parse().unwrap()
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

#[test]
fn image_occlusion_keeps_a_dollar_in_the_image_name() {
    let dir = tempfile::tempdir().unwrap();
    let app = Isolated::new(&dir, "app");
    app.write_config("math_syntax = \"typst\"");
    app.run(&["check"]);
    let image = dir.path().join("cost$5.png");
    fs::write(&image, b"fake png").unwrap();
    let stdout = app.run(&[
        "add-image-occlusion",
        "--deck",
        "1",
        "--image",
        image.to_str().unwrap(),
        "--rect",
        "0.1,0.1,0.2,0.2",
        "--header",
        "Header $x^2$",
    ]);
    assert!(stdout.trim().parse::<i64>().is_ok(), "{stdout}");
    let shown = app.run(&["search", "", "--long"]);
    assert!(shown.contains("cost$5.png"), "{shown}");
    assert!(shown.contains("Header \\(x^2\\)"), "{shown}");
}

/// Runs a command with a pinned clock, so package note stamps are deterministic.
fn run_at(isolated: &Isolated, seconds: i64, args: &[&str]) -> String {
    let output = isolated
        .command()
        .env("RANKI_DEV_NOW_SECS", seconds.to_string())
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "command failed: {args:?}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_linked_package_updates_itself_when_the_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "shared-source");
    let destination = Isolated::new(&dir, "shared-destination");
    let revision = Isolated::new(&dir, "shared-revision");
    let package = dir.path().join("shared.apkg");
    let package_arg = package.to_str().unwrap();

    // The author publishes the deck.
    run_at(&source, 1_700_000_000, &["check"]);
    run_at(
        &source,
        1_700_000_000,
        &[
            "add-note",
            "--model",
            "1",
            "--deck",
            "1",
            "--field",
            "first version",
            "--field",
            "back",
        ],
    );
    run_at(&source, 1_700_000_000, &["export", package_arg]);

    // The user imports it and studies the card.
    destination.run(&["import", package_arg]);
    let listed = destination.run(&["shared"]);
    assert!(listed.contains("shared.apkg"), "{listed}");
    assert!(listed.contains("up to date"), "{listed}");
    let card_id = destination
        .run(&["search", "first version"])
        .trim()
        .to_owned();
    destination.run(&["answer", &card_id, "3"]);
    let studied = {
        let store = Collection::open(&destination.collection()).unwrap();
        store.card(card_id.parse().unwrap()).unwrap().unwrap()
    };

    // The author publishes a newer copy at the same path.
    revision.run(&["import", package_arg]);
    {
        let mut store = Collection::open(&revision.collection()).unwrap();
        let card = store.find_cards("first version").unwrap()[0];
        let note_id = store.card(card).unwrap().unwrap().note_id;
        let mut note = store.note(note_id).unwrap().unwrap();
        note.fields[0] = String::from("second version");
        store.update_note(&note, 1).unwrap();
    }
    revision.run(&["export", package_arg, "--force"]);
    let pending = destination.run(&["shared"]);
    assert!(pending.contains("newer file waiting"), "{pending}");

    // Any command that can change the collection applies the newer copy first.
    destination.run(&["rollover", "--set", "5"]);

    let (fields, after) = {
        let store = Collection::open(&destination.collection()).unwrap();
        let card = store.card(card_id.parse().unwrap()).unwrap().unwrap();
        let note = store.note(card.note_id).unwrap().unwrap();
        (note.fields, card)
    };
    assert_eq!(fields[0], "second version");
    assert_eq!(after.reps, studied.reps);
    assert_eq!(after.interval, studied.interval);
    assert_eq!(after.due, studied.due);
    assert!(
        destination.run(&["shared"]).contains("up to date"),
        "{}",
        destination.run(&["shared"])
    );
}

#[test]
fn shared_reports_an_update_and_forgets_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "forget-source");
    let destination = Isolated::new(&dir, "forget-destination");
    let package = dir.path().join("forget.apkg");
    let package_arg = package.to_str().unwrap();

    run_at(&source, 1_700_000_000, &["check"]);
    run_at(
        &source,
        1_700_000_000,
        &[
            "add-note",
            "--model",
            "1",
            "--deck",
            "1",
            "--field",
            "first version",
            "--field",
            "back",
        ],
    );
    run_at(&source, 1_700_000_000, &["export", package_arg]);
    destination.run(&["import", package_arg]);
    assert!(
        destination
            .run(&["shared", "--update"])
            .contains("no linked package changed")
    );

    destination.run(&["shared", "--forget"]);
    assert!(destination.run(&["shared"]).contains("no linked packages"));
}

#[test]
fn an_import_with_never_keeps_the_note_text() {
    let dir = tempfile::tempdir().unwrap();
    let source = Isolated::new(&dir, "never-source");
    let destination = Isolated::new(&dir, "never-destination");
    let package = dir.path().join("never.apkg");
    let package_arg = package.to_str().unwrap();

    run_at(&source, 1_700_000_000, &["check"]);
    run_at(
        &source,
        1_700_000_000,
        &[
            "add-note",
            "--model",
            "1",
            "--deck",
            "1",
            "--field",
            "first version",
            "--field",
            "back",
        ],
    );
    run_at(&source, 1_700_000_000, &["export", package_arg]);
    destination.run(&["import", package_arg]);

    // The author republishes the deck at the same path.
    let revision = Isolated::new(&dir, "never-revision");
    revision.run(&["import", package_arg]);
    {
        let mut store = Collection::open(&revision.collection()).unwrap();
        let card = store.find_cards("first version").unwrap()[0];
        let note_id = store.card(card).unwrap().unwrap().note_id;
        let mut note = store.note(note_id).unwrap().unwrap();
        note.fields[0] = String::from("second version");
        store.update_note(&note, 1).unwrap();
    }
    revision.run(&["export", package_arg, "--force"]);

    // An explicit import that refuses note updates must not have its text
    // replaced by the automatic pass either.
    let report =
        destination.run(&["import", package_arg, "--update-notes", "never"]);
    assert!(report.contains("updated=0"), "{report}");
    let stored = {
        let store = Collection::open(&destination.collection()).unwrap();
        let card = store.find_cards("first version").unwrap()[0];
        let note_id = store.card(card).unwrap().unwrap().note_id;
        store.note(note_id).unwrap().unwrap()
    };
    assert_eq!(stored.fields[0], "first version");
}
