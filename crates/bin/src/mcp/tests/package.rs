//! Package tools and the blocking workers they run on.

use std::fs;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ranki_model::MathSyntax;
use ranki_storage::Collection;
use rmcp::Json;
use rmcp::handler::server::wrapper::Parameters;
use tokio::time::timeout;

use super::add_card;
use super::find_input;
use super::mcp_server;
use super::ok;
use crate::mcp::MAX_BLOCKING_TOOLS;
use crate::mcp::PackageGate;
use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::ListDecksInput;
use crate::mcp::inputs::PackageInput;
use crate::mcp::needs_blocking;
use crate::mcp::views::ImportResult;

#[test]
fn package_tools_export_and_import_inside_the_collection_directory() {
    let (directory, server) = mcp_server();
    add_card(&server, "<img src=\"image.png\"> Front");
    let media_dir = directory.path().join("collection.media");
    fs::create_dir_all(&media_dir).unwrap();
    fs::write(media_dir.join("image.png"), b"png").unwrap();
    let export = PackageInput {
        path: String::from("backup.apkg"),
        confirm: true,
    };
    let exported = ok(server.export_apkg(Parameters(PackageInput {
        path: export.path.clone(),
        confirm: true,
    })));
    assert!(exported.bytes > 0);
    assert!(directory.path().join("backup.apkg").is_file());
    assert!(server.export_apkg(Parameters(export)).err().is_some());

    let path = directory.path().join("other.anki2");
    let collection = Collection::create(&path).unwrap();
    let paths = ranki_model::DataPaths {
        collection: path,
        media_dir: directory.path().join("collection.media"),
        sync_state: directory.path().join("ranki-sync.json"),
    };
    let scheduler =
        ranki_core::from_settings(&ranki_model::Settings::default());
    let other = RankiMcp::new(collection, paths, scheduler, MathSyntax::Latex);
    let imported = ok(other.import_apkg(Parameters(PackageInput {
        path: String::from("backup.apkg"),
        confirm: true,
    })));
    assert_eq!(imported.notes_added, 1);
    assert_eq!(imported.cards_added, 1);
    assert_eq!(imported.media_count, 1);
    let found = ok(other.find_cards(Parameters(find_input("Front"))));
    assert_eq!(found.card_ids.len(), 1);

    let missing = other
        .import_apkg(Parameters(PackageInput {
            path: String::from("missing.apkg"),
            confirm: true,
        }))
        .err()
        .unwrap();
    let ToolError::Call(error) = missing else {
        panic!("missing packages must be tool errors");
    };
    assert!(error.to_string().contains("package not found"));
}

#[cfg(unix)]
#[test]
fn package_paths_work_through_a_symlinked_app_directory() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let real = directory.path().join("real");
    fs::create_dir_all(&real).unwrap();
    let collection_path = real.join("collection.anki2");
    let collection = Collection::create(&collection_path).unwrap();
    let link = directory.path().join("link");
    symlink(&real, &link).unwrap();
    let paths = ranki_model::DataPaths {
        collection: link.join("collection.anki2"),
        media_dir: link.join("collection.media"),
        sync_state: link.join("ranki-sync.json"),
    };
    let scheduler =
        ranki_core::from_settings(&ranki_model::Settings::default());
    let server = RankiMcp::new(collection, paths, scheduler, MathSyntax::Latex);

    assert!(
        server.file("backup.apkg").is_ok(),
        "package path was rejected through the symlinked app directory"
    );
}

#[cfg(unix)]
#[test]
fn package_paths_reject_a_final_component_symlink() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let paths = ranki_model::DataPaths::new(directory.path());
    let collection = Collection::create(&paths.collection).unwrap();
    let scheduler =
        ranki_core::from_settings(&ranki_model::Settings::default());
    let server = RankiMcp::new(collection, paths, scheduler, MathSyntax::Latex);

    let outside = directory.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let target = outside.join("secret.apkg");
    fs::write(&target, b"outside").unwrap();
    symlink(&target, directory.path().join("escape.apkg")).unwrap();

    assert!(server.file("escape.apkg").is_err());
    let ToolError::Call(error) = server
        .export_apkg(Parameters(PackageInput {
            path: String::from("escape.apkg"),
            confirm: true,
        }))
        .err()
        .unwrap()
    else {
        panic!("symlink export must be a tool error");
    };
    assert!(error.to_string().contains("must not be a symlink"));
    assert_eq!(fs::read(&target).unwrap(), b"outside");
}
struct GateGuard(Arc<PackageGate>);

impl Drop for GateGuard {
    fn drop(&mut self) {
        self.0.open();
    }
}

async fn gated_import(
    server: Arc<RankiMcp>,
) -> Result<Json<ImportResult>, ToolError> {
    server
        .run_blocking(move |server| {
            server.import_apkg(Parameters(PackageInput {
                path: String::from("blocked.apkg"),
                confirm: true,
            }))
        })
        .await
}
#[test]
fn only_package_tools_use_blocking_slots() {
    assert!(needs_blocking("import_apkg"));
    assert!(needs_blocking("export_apkg"));
    assert!(!needs_blocking("list_decks"));
    assert!(!needs_blocking("list_models"));
    assert!(!needs_blocking("find_cards"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_package_tool_does_not_stall_lightweight_work() {
    let gate = PackageGate::new();
    let _guard = GateGuard(Arc::clone(&gate));
    let watchdog = {
        let gate = Arc::clone(&gate);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            gate.open();
        })
    };
    let (_directory, core) = mcp_server();
    let server = Arc::new(RankiMcp {
        package_gate: Some(Arc::clone(&gate)),
        ..core
    });

    let blocked: Vec<_> = (0..MAX_BLOCKING_TOOLS)
        .map(|_| {
            let server = Arc::clone(&server);
            tokio::spawn(async move { gated_import(server).await })
        })
        .collect();
    for _ in 0..100 {
        if gate.entered_by(MAX_BLOCKING_TOOLS) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        gate.entered_by(MAX_BLOCKING_TOOLS),
        "all imports must reach the gate"
    );

    let (sender, receiver) = mpsc::channel();
    let light = tokio::spawn({
        let server = Arc::clone(&server);
        async move {
            let listed = ok(server.list_decks(Parameters(ListDecksInput {})));
            let _ = sender.send(listed.decks.len());
        }
    });
    let responsive = receiver.recv_timeout(Duration::from_millis(300)).ok();
    gate.open();
    assert!(
        responsive.is_some_and(|count| count > 0),
        "lightweight work must continue while all blocking slots are busy"
    );

    for task in blocked {
        let result = timeout(Duration::from_secs(5), task)
            .await
            .expect("import must finish after the gate opens")
            .expect("import task must not panic");
        assert!(result.is_err());
    }
    let _ = light.await;
    let _ = watchdog.join();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_package_tool_releases_its_blocking_slot() {
    let gate = PackageGate::new();
    let _guard = GateGuard(Arc::clone(&gate));
    let (_directory, core) = mcp_server();
    let server = Arc::new(RankiMcp {
        package_gate: Some(Arc::clone(&gate)),
        ..core
    });

    let blocked = tokio::spawn({
        let server = Arc::clone(&server);
        async move { gated_import(server).await }
    });
    for _ in 0..100 {
        if gate.entered_by(1) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(gate.entered_by(1), "import must reach the gate");

    blocked.abort();
    let cancelled = timeout(Duration::from_secs(5), blocked)
        .await
        .expect("aborted import must settle");
    assert!(matches!(cancelled, Err(error) if error.is_cancelled()));
    gate.open();

    for _ in 0..100 {
        if server.blocking.available_permits() == MAX_BLOCKING_TOOLS {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        server.blocking.available_permits(),
        MAX_BLOCKING_TOOLS,
        "cancelled work must release its slot"
    );
    let listed = ok(server
        .run_blocking(|server| server.list_decks(Parameters(ListDecksInput {})))
        .await);
    assert!(!listed.decks.is_empty());
}
