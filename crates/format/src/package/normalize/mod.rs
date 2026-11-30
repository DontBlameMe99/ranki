//! Deciding whether an export snapshot needs canonical records and applying
//! it.

mod apply;
mod plan;

use rusqlite::Connection;
use serde_json::Value;

use crate::FormatError;
use crate::package::sql::ids_from;

use self::apply::apply_normalization;
use self::plan::plan_deck_config_default;
use self::plan::plan_deck_updates;
use self::plan::plan_negative_usn;
use self::plan::plan_orphan_records;
use self::plan::plan_pruned_metadata;
use self::plan::plan_scheduling_reset;
use self::plan::plan_tag_canonicalization;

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
    if plan_normalization(
        connection,
        with_scheduling,
        with_deck_configs,
        prune,
        preserve_filtered,
    )?
    .is_empty()
    {
        return Ok(());
    }
    apply_normalization(
        connection,
        with_scheduling,
        with_deck_configs,
        prune,
        preserve_filtered,
    )
}

#[derive(Debug, Default)]
struct NormalizationPlan {
    changes: usize,
}

impl NormalizationPlan {
    const fn add(&mut self, count: usize) {
        self.changes = self.changes.saturating_add(count);
    }

    const fn is_empty(&self) -> bool {
        self.changes == 0
    }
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

#[expect(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "the two export choices map directly onto CLI flags"
)]
fn plan_normalization(
    connection: &Connection,
    with_scheduling: bool,
    with_deck_configs: bool,
    prune: bool,
    preserve_filtered: bool,
) -> Result<NormalizationPlan, FormatError> {
    let mut plan = NormalizationPlan::default();
    plan.add(plan_orphan_records(connection)?);
    plan.add(plan_scheduling_reset(connection, with_scheduling)?);
    plan.add(plan_tag_canonicalization(connection)?);
    plan.add(plan_negative_usn(connection)?);
    let used_decks = ids_from(connection, "SELECT DISTINCT did FROM cards")?;
    plan.add(plan_deck_updates(
        connection,
        with_scheduling,
        with_deck_configs,
        prune,
        preserve_filtered,
        &used_decks,
    )?);
    plan.add(plan_deck_config_default(connection, with_deck_configs)?);
    if prune {
        plan.add(plan_pruned_metadata(connection, &used_decks)?);
    }
    Ok(plan)
}
