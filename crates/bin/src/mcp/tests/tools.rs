//! Tool handlers driven end to end through the server.

use rmcp::handler::server::wrapper::Parameters;

use super::mcp_server;
use super::ok;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::GetDeckConfigInput;
use crate::mcp::inputs::GetRolloverInput;
use crate::mcp::inputs::SetDeckConfigInput;
use crate::mcp::inputs::SetRolloverInput;

#[test]
fn deck_config_and_rollover_tools_round_trip() {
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

    let written = ok(server.set_deck_config(Parameters(SetDeckConfigInput {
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
