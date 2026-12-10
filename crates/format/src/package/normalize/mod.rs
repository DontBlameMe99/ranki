//! Canonical records for an export snapshot.

mod apply;

use rusqlite::Connection;
use serde_json::Value;

use crate::FormatError;

use self::apply::apply_normalization;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two export choices map directly onto CLI flags"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "connection, two export choices, and pruning are separate inputs"
)]
pub fn normalize_export_collection(
    connection: &Connection,
    with_scheduling: bool,
    with_deck_configs: bool,
    prune: bool,
    preserve_filtered: bool,
) -> Result<(), FormatError> {
    apply_normalization(
        connection,
        with_scheduling,
        with_deck_configs,
        prune,
        preserve_filtered,
    )
}

pub(super) fn canonical_tags(tags: &str) -> String {
    let kept = tags
        .split_whitespace()
        .filter(|tag| {
            !tag.eq_ignore_ascii_case("marked")
                && !tag.eq_ignore_ascii_case("leech")
        })
        .collect::<Vec<_>>()
        .join(" ");
    if kept.is_empty() {
        String::new()
    } else {
        format!(" {kept} ")
    }
}

pub(super) fn conf_id(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
}
