#![expect(
    clippy::redundant_pub_crate,
    reason = "the plan helpers are crate visible for the facade and store"
)]
//! Exam plans in collection config, and the new-card limits they apply.
//!
//! Plans live under one namespaced config key, next to the rollover hour, and
//! never in deck JSON: Anki decodes decks with a protobuf schema that drops
//! unknown fields, so Anki's next save would erase a plan written there.

use std::collections::HashMap;

use ranki_core::plan::limit as plan_limit;
use ranki_core::plan::project;
use ranki_model::DeckPreset;
use ranki_model::DeckStats;
use ranki_model::EXAM_PLANS_KEY;
use ranki_model::EffectiveDeck;
use ranki_model::ExamDeckState;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::Id;
use ranki_model::Store as _;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;

use crate::Collection;
use crate::anki;
use crate::col::conf_text;
use crate::col::parse_conf;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::invalid;
use crate::records;

/// Returns every stored plan.
pub(crate) fn read_exam_plans(
    conn: &Connection,
) -> Result<Vec<ExamPlan>, StoreError> {
    let Some(stored) = config_value(conn, EXAM_PLANS_KEY)? else {
        return Ok(Vec::new());
    };
    serde_json::from_value(stored).map_err(|error| invalid(error.to_string()))
}

/// Writes one plan, replacing the deck's plan and pruning finished ones.
pub(crate) fn write_exam_plan(
    collection: &mut Collection,
    plan: &ExamPlan,
) -> Result<(), StoreError> {
    let today = anki::local_day(anki::now_secs()?)?;
    if let Some(rejection) = plan.rejection(today) {
        return Err(invalid(rejection.message()));
    }
    if !collection
        .deck_list()?
        .iter()
        .any(|deck| deck.id == plan.deck)
    {
        return Err(StoreError::NotFound(format!("deck {}", plan.deck)));
    }
    let mut plans = read_exam_plans(&collection.conn)?;
    plans.retain(|stored| stored.deck != plan.deck && stored.is_live(today));
    plans.push(*plan);
    let transaction = collection.conn.transaction().map_err(backend)?;
    let _ = update_col(&transaction, false)?;
    write_plans(&transaction, &plans)?;
    transaction.commit().map_err(backend)
}

/// Removes a deck's plan, reporting whether one was stored.
pub(crate) fn delete_exam_plan(
    collection: &mut Collection,
    deck: Id,
) -> Result<bool, StoreError> {
    let mut plans = read_exam_plans(&collection.conn)?;
    let before = plans.len();
    plans.retain(|plan| plan.deck != deck);
    if plans.len() == before {
        return Ok(false);
    }
    let transaction = collection.conn.transaction().map_err(backend)?;
    let _ = update_col(&transaction, false)?;
    write_plans(&transaction, &plans)?;
    transaction.commit().map_err(backend)?;
    Ok(true)
}

/// Drops the plans of removed decks inside the deck removal's transaction.
pub(crate) fn drop_plans(
    conn: &Connection,
    ids: &[Id],
) -> Result<(), StoreError> {
    let mut plans = read_exam_plans(conn)?;
    let before = plans.len();
    plans.retain(|plan| !ids.contains(&plan.deck));
    if plans.len() == before {
        return Ok(());
    }
    write_plans(conn, &plans)
}

/// Projects every live plan as of `now_secs`.
pub(crate) fn exam_status(
    collection: &Collection,
    now_secs: i64,
) -> Result<Vec<ExamStatus>, StoreError> {
    let today = anki::local_day(now_secs)?;
    let mut statuses = Vec::new();
    for plan in read_exam_plans(&collection.conn)? {
        if !plan.is_live(today) {
            continue;
        }
        match exam_preview(collection, &plan, now_secs) {
            Ok(status) => statuses.push(status),
            Err(StoreError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(statuses)
}

/// Projects one plan without storing it.
pub(crate) fn exam_preview(
    collection: &Collection,
    plan: &ExamPlan,
    now_secs: i64,
) -> Result<ExamStatus, StoreError> {
    let today = anki::local_day(now_secs)?;
    let decks = collection.effective_decks()?;
    let deck = decks
        .iter()
        .find(|deck| deck.id == plan.deck)
        .ok_or_else(|| StoreError::NotFound(format!("deck {}", plan.deck)))?;
    let preset = collection.preset(deck.preset_id)?.unwrap_or_default();
    let counts: HashMap<Id, DeckStats> =
        collection.deck_stats(now_secs)?.into_iter().collect();
    let state = exam_state(
        deck,
        preset.new_per_day,
        today,
        counts.get(&plan.deck).copied().unwrap_or_default(),
    );
    Ok(ExamStatus {
        plan: *plan,
        phase: plan.phase(today),
        projection: project(today, plan, state, &preset),
    })
}

/// Applies each plan's pace to the gathered decks, as a per-day override.
///
/// The override never touches the stored preset: Anki would sync that as a
/// config change the user did not ask for. A deck limit below the pace wins.
#[expect(
    clippy::too_many_arguments,
    reason = "a gather pass needs its decks, plans, counts and day"
)]
pub(crate) fn apply_plan_limits(
    decks: &mut [EffectiveDeck],
    presets: &[DeckPreset],
    plans: &[ExamPlan],
    stats: &HashMap<Id, DeckStats>,
    today: i64,
) {
    let mut by_deck = HashMap::with_capacity(plans.len());
    for plan in plans {
        let _ = by_deck.entry(plan.deck).or_insert(*plan);
    }
    if by_deck.is_empty() {
        return;
    }
    let names: HashMap<Id, String> = decks
        .iter()
        .map(|deck| (deck.id, deck.name.clone()))
        .collect();
    for deck in decks {
        let Some(plan) = governing_plan(deck, &by_deck, &names) else {
            continue;
        };
        let counts = stats.get(&deck.id).copied().unwrap_or_default();
        let preset_limit = presets
            .iter()
            .find(|preset| preset.id == deck.preset_id)
            .map_or_else(
                || DeckPreset::default().new_per_day,
                |preset| preset.new_per_day,
            );
        let deck_state = exam_state(deck, preset_limit, today, counts);
        if let Some(applied) = plan_limit(today, &plan, deck_state) {
            deck.overrides.new_limit = Some(applied);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the state takes the deck, its preset limit, the day and its counts"
)]
fn exam_state(
    deck: &EffectiveDeck,
    preset_limit: u32,
    today: i64,
    counts: DeckStats,
) -> ExamDeckState {
    ExamDeckState {
        unseen: u32::try_from(counts.new_cards).unwrap_or(u32::MAX),
        due: u32::try_from(counts.review_cards).unwrap_or(u32::MAX),
        manual_new_limit: deck.overrides.new_limit,
        preset_new_limit: preset_limit,
        introduced_today: introduced_today(deck, today),
    }
}

/// Cards this deck introduced today, which the queue subtracts from its limit.
fn introduced_today(deck: &EffectiveDeck, today: i64) -> u32 {
    if i64::from(deck.common.last_day_studied) != today {
        return 0;
    }
    deck.common.new_studied.max(0).unsigned_abs()
}

/// The plan that governs a deck: its own, or the closest parent's.
fn governing_plan(
    deck: &EffectiveDeck,
    plans: &HashMap<Id, ExamPlan>,
    names: &HashMap<Id, String>,
) -> Option<ExamPlan> {
    if let Some(plan) = plans.get(&deck.id) {
        return Some(*plan);
    }
    let mut prefix = deck.name.as_str();
    while let Some((parent, _)) = prefix.rsplit_once("::") {
        let ancestor = names
            .iter()
            .find(|(_, name)| name.as_str() == parent)
            .map(|(id, _)| *id);
        if let Some(id) = ancestor
            && let Some(plan) = plans.get(&id)
        {
            return Some(*plan);
        }
        prefix = parent;
    }
    None
}

fn write_plans(
    conn: &Connection,
    plans: &[ExamPlan],
) -> Result<(), StoreError> {
    let value = serde_json::to_value(plans).map_err(backend)?;
    if records::table_exists(conn, "config")? {
        conn.execute(
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs, usn = excluded.usn",
            params![
                EXAM_PLANS_KEY,
                anki::now_secs()?,
                value.to_string().into_bytes()
            ],
        )
        .map_err(backend)?;
        return Ok(());
    }
    let col = records::read_col(conn)?;
    let mut config = parse_conf(&col.conf)?;
    let object = config
        .as_object_mut()
        .ok_or_else(|| invalid("conf is not an object"))?;
    let _ = object.insert(EXAM_PLANS_KEY.to_owned(), value);
    let text = serde_json::to_string(&config).map_err(backend)?;
    conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
        .map(|_| ())
        .map_err(backend)
}

fn config_value(
    conn: &Connection,
    key: &str,
) -> Result<Option<Json>, StoreError> {
    if records::table_exists(conn, "config")? {
        let stored: Option<SqlValue> = conn
            .query_row("SELECT val FROM config WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(backend)?;
        return stored.map(stored_json).transpose();
    }
    let config = parse_conf(&conf_text(conn)?)?;
    Ok(config.get(key).cloned())
}

/// Decodes a stored config value. A value that cannot be read is an error:
/// treating it as absent would let the next save overwrite it.
fn stored_json(value: SqlValue) -> Result<Json, StoreError> {
    match value {
        SqlValue::Blob(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| invalid(error.to_string())),
        SqlValue::Text(text) => serde_json::from_str(&text)
            .map_err(|error| invalid(error.to_string())),
        SqlValue::Integer(number) => Ok(Json::from(number)),
        SqlValue::Real(_) | SqlValue::Null => Err(invalid(format!(
            "{EXAM_PLANS_KEY} holds an unreadable value"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ranki_model::DeckOverrides;
    use ranki_model::DeckStats;
    use ranki_model::EffectiveDeck;
    use ranki_model::ExamPlan;

    use super::apply_plan_limits;

    fn plan(deck: i64, date: i64) -> ExamPlan {
        ExamPlan {
            deck,
            date,
            buffer_days: 0,
            review_cap: 999,
            created_at: 0,
        }
    }

    fn deck(id: i64, name: &str, new_limit: Option<u32>) -> EffectiveDeck {
        EffectiveDeck {
            id,
            name: name.to_owned(),
            overrides: DeckOverrides {
                new_limit,
                ..DeckOverrides::default()
            },
            ..EffectiveDeck::default()
        }
    }

    fn counts(deck: i64, unseen: usize) -> HashMap<i64, DeckStats> {
        let mut counts = HashMap::new();
        let _ = counts.insert(
            deck,
            DeckStats {
                new_cards: unseen,
                ..DeckStats::default()
            },
        );
        counts
    }

    fn limits(decks: &[EffectiveDeck]) -> Vec<Option<u32>> {
        decks.iter().map(|deck| deck.overrides.new_limit).collect()
    }

    #[test]
    fn a_parent_plan_covers_its_subtree() {
        let mut decks =
            vec![deck(1, "Exams", Some(20)), deck(2, "Exams::Bio", None)];
        let mut counts = counts(1, 100);
        let _ = counts.insert(
            2,
            DeckStats {
                new_cards: 100,
                ..DeckStats::default()
            },
        );
        apply_plan_limits(&mut decks, &[], &[plan(1, 20_010)], &counts, 20_000);
        assert_eq!(limits(&decks), [Some(10), Some(10)]);
    }

    #[test]
    fn the_closest_parent_plan_wins() {
        let mut decks = vec![
            deck(1, "Exams", Some(20)),
            deck(2, "Exams::Bio", Some(20)),
            deck(3, "Exams::Bio::Cells", None),
        ];
        let mut counts = counts(1, 100);
        for deck in [2, 3] {
            let _ = counts.insert(
                deck,
                DeckStats {
                    new_cards: 100,
                    ..DeckStats::default()
                },
            );
        }
        apply_plan_limits(
            &mut decks,
            &[],
            &[plan(1, 20_010), plan(2, 20_020)],
            &counts,
            20_000,
        );
        assert_eq!(limits(&decks), [Some(10), Some(5), Some(5)]);
    }

    #[test]
    fn a_child_plan_wins_over_its_parent() {
        let mut decks =
            vec![deck(1, "Exams", Some(20)), deck(2, "Exams::Bio", None)];
        let mut counts = counts(1, 100);
        let _ = counts.insert(
            2,
            DeckStats {
                new_cards: 100,
                ..DeckStats::default()
            },
        );
        apply_plan_limits(
            &mut decks,
            &[],
            &[plan(1, 20_010), plan(2, 20_020)],
            &counts,
            20_000,
        );
        assert_eq!(limits(&decks), [Some(10), Some(5)]);
    }

    #[test]
    fn a_lower_deck_limit_is_never_raised() {
        let mut decks = vec![deck(1, "Exams", Some(2))];
        apply_plan_limits(
            &mut decks,
            &[],
            &[plan(1, 20_010)],
            &counts(1, 100),
            20_000,
        );
        assert_eq!(limits(&decks), [Some(2)]);
    }

    #[test]
    fn a_plan_raises_a_preset_limit_when_the_deck_has_no_override() {
        let mut decks = vec![deck(1, "Exams", None)];
        apply_plan_limits(
            &mut decks,
            &[],
            &[plan(1, 20_010)],
            &counts(1, 300),
            20_000,
        );
        assert_eq!(
            limits(&decks),
            [Some(30)],
            "300 cards in 10 days is 30 a day"
        );
    }
}
