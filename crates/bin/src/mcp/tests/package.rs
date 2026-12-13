//! Package tools and the blocking workers they run on.

use std::fs;

use ranki_model::MathSyntax;
use ranki_storage::Collection;
use rmcp::handler::server::wrapper::Parameters;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::PackageInput;

#[cfg(unix)]
#[cfg(unix)]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "symlink rejection plus package and deck-config tool scenarios"
)]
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
    {
        // Package tools export and import inside the collection directory.
        use super::add_card;
        use super::find_input;
        use super::mcp_server;
        use super::ok;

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
        let other =
            RankiMcp::new(collection, paths, scheduler, MathSyntax::Latex);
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
    {
        // Deck config and rollover tools round trip.
        use crate::mcp::inputs::CreateDeckInput;
        use crate::mcp::inputs::GetDeckConfigInput;
        use crate::mcp::inputs::GetRolloverInput;
        use crate::mcp::inputs::SetDeckConfigInput;
        use crate::mcp::inputs::SetRolloverInput;

        use super::mcp_server;
        use super::ok;

        let (_directory, server) = mcp_server();
        let created = ok(server.create_deck(Parameters(CreateDeckInput {
            name: String::from("Limits"),
            confirm: true,
        })));

        let read = ok(server.get_deck_config(Parameters(GetDeckConfigInput {
            deck_id: Some(created.id),
            deck_name: None,
        })));
        assert_eq!(read.id, created.id);
        assert_eq!(read.name, "Limits");
        assert_eq!(read.new_per_day, 20);
        assert_eq!(read.reviews_per_day, 200);

        let written =
            ok(server.set_deck_config(Parameters(SetDeckConfigInput {
                deck_id: None,
                deck_name: Some(String::from("limits")),
                new_per_day: Some(5),
                reviews_per_day: Some(50),
                confirm: true,
            })));
        assert_eq!(written.id, created.id);
        assert_eq!(written.new_per_day, 5);
        assert_eq!(written.reviews_per_day, 50);

        let read = ok(server.get_deck_config(Parameters(GetDeckConfigInput {
            deck_id: None,
            deck_name: Some(String::from("Limits")),
        })));
        assert_eq!(read.new_per_day, 5);
        assert_eq!(read.reviews_per_day, 50);

        assert_eq!(
            ok(server.get_rollover(Parameters(GetRolloverInput {}))).hour,
            4
        );
        let written = ok(server.set_rollover(Parameters(SetRolloverInput {
            hour: 9,
            confirm: true,
        })));
        assert_eq!(written.hour, 9);
        assert_eq!(
            ok(server.get_rollover(Parameters(GetRolloverInput {}))).hour,
            9
        );
    }
}
