use std::collections::BTreeMap;
use std::collections::BTreeSet;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde_json::Map;
use serde_json::Value;

use crate::ExportOptions;
use crate::FormatError;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::error::json_error;
use crate::package::sql::ids_from;
use crate::package::sql::placeholders;
use crate::package::sql::table_exists;

fn canonical_tags(tags: &str) -> String {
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

fn conf_id(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
}

struct DeckNormalization {
    filtered: Vec<i64>,
    state: Option<DecksState>,
}

#[derive(Clone, Copy, Debug)]
pub struct Normalization {
    with_scheduling: bool,
    with_deck_configs: bool,
    prune: bool,
    preserve_filtered: bool,
}

impl Normalization {
    pub(crate) const fn for_apkg(options: ExportOptions) -> Self {
        Self {
            with_scheduling: options.with_scheduling,
            with_deck_configs: options.with_deck_configs,
            prune: true,
            preserve_filtered: false,
        }
    }

    pub(crate) const fn for_colpkg(options: ExportOptions) -> Self {
        Self {
            with_scheduling: options.with_scheduling,
            with_deck_configs: options.with_deck_configs,
            prune: false,
            preserve_filtered: options.with_scheduling
                && !options.with_deck_configs,
        }
    }

    pub fn apply(self, connection: &Connection) -> Result<(), FormatError> {
        let transaction = connection
            .unchecked_transaction()
            .map_err(db_error("cannot start export normalization"))?;
        transaction
            .execute_batch(
                "DELETE FROM graves;
                 DELETE FROM cards WHERE nid NOT IN (SELECT id FROM notes);
                 DELETE FROM revlog WHERE cid NOT IN (SELECT id FROM cards);",
            )
            .map_err(db_error("cannot remove unused export records"))?;
        if !self.with_scheduling {
            reset_scheduling(&transaction)?;
        }
        let normalized = self.normalize_decks(&transaction)?;
        if !self.preserve_filtered
            && self.with_scheduling
            && !normalized.filtered.is_empty()
        {
            restore_filtered_cards(&transaction, &normalized.filtered)?;
        }
        if self.prune {
            self.prune_metadata(&transaction, normalized.state)?;
        } else if !self.with_deck_configs {
            reset_deck_configs(
                &transaction,
                "cannot clear exported deck configs",
            )?;
        }
        transaction
            .commit()
            .map_err(db_error("cannot commit export normalization"))
    }

    fn normalize_decks(
        self,
        connection: &Connection,
    ) -> Result<DeckNormalization, FormatError> {
        let stored: Option<String> = connection
            .query_row("SELECT decks FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error("cannot read exported decks"))?;
        let Some(decks_json) = stored.filter(|value| !value.trim().is_empty())
        else {
            return Ok(DeckNormalization {
                filtered: Vec::new(),
                state: None,
            });
        };
        let Ok(mut value) = serde_json::from_str::<Value>(&decks_json) else {
            return Ok(DeckNormalization {
                filtered: Vec::new(),
                state: None,
            });
        };
        let mut normalizer = DeckNormalizer::new(self);
        if let Some(object) = value.as_object_mut() {
            normalizer.normalize_object(object);
        }
        let filtered = normalizer.filtered;
        let encoded = serde_json::to_string(&value)
            .map_err(json_error("cannot write exported decks"))?;
        if encoded != decks_json {
            connection
                .execute(
                    "UPDATE col SET decks = ?1 WHERE id = 1",
                    params![encoded.as_str()],
                )
                .map_err(db_error("cannot write exported decks"))?;
            return Ok(DeckNormalization {
                filtered,
                state: Some(DecksState::new(value, encoded)),
            });
        }
        Ok(DeckNormalization {
            filtered,
            state: Some(DecksState::new(value, decks_json)),
        })
    }

    fn prune_metadata(
        self,
        connection: &Connection,
        decks_state: Option<DecksState>,
    ) -> Result<(), FormatError> {
        let used_models =
            ids_from(connection, "SELECT DISTINCT mid FROM notes")?;
        let used_decks =
            ids_from(connection, "SELECT DISTINCT did FROM cards")?;
        let used_original = ids_from(
            connection,
            "SELECT DISTINCT odid FROM cards WHERE odid != 0",
        )?;
        let mut decks = used_decks.clone();
        decks.extend(used_original);
        let deck_names = DeckNames::from_state(decks_state.as_ref());
        for deck in used_decks.iter().copied().collect::<Vec<_>>() {
            deck_names.add_parents(&mut decks, deck);
        }
        let mut decks_state = decks_state;
        let retained_configs = match decks_state.as_mut() {
            Some(state) => state.retain_decks(connection, &decks)?,
            None => BTreeSet::new(),
        };
        prune_json_ids(connection, "models", &used_models)?;
        let configs = if self.with_deck_configs {
            retained_configs
        } else {
            BTreeSet::from([1_i64])
        };
        prune_json_ids(connection, "dconf", &configs)?;
        if !self.with_deck_configs {
            reset_deck_configs(
                connection,
                "cannot reset exported deck configs",
            )?;
        }
        if table_exists(connection, "notetypes")? {
            let list = placeholders(used_models.len());
            connection
                .execute(
                    &format!("DELETE FROM notetypes WHERE id NOT IN ({list})"),
                    rusqlite::params_from_iter(used_models.iter().copied()),
                )
                .map_err(db_error("cannot prune exported note types"))?;
            connection
                .execute_batch(
                    "DELETE FROM fields WHERE ntid NOT IN (SELECT id FROM notetypes);
                     DELETE FROM templates WHERE ntid NOT IN (SELECT id FROM notetypes);",
                )
                .map_err(db_error("cannot prune exported note type fields"))?;
        }
        if table_exists(connection, "decks")? && !decks.is_empty() {
            let list = placeholders(decks.len());
            connection
                .execute(
                    &format!("DELETE FROM decks WHERE id NOT IN ({list})"),
                    rusqlite::params_from_iter(decks.iter().copied()),
                )
                .map_err(db_error("cannot prune exported decks"))?;
        }
        Ok(())
    }
}

fn reset_scheduling(connection: &Connection) -> Result<(), FormatError> {
    connection
        .execute_batch(
            "DELETE FROM revlog;
             UPDATE cards SET did = odid WHERE odid != 0;
             UPDATE cards SET type = 0, queue = 0,
                 due = (
                     SELECT ordered.position - 1
                     FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS position FROM cards) AS ordered
                     WHERE ordered.id = cards.id
                 ),
                 ivl = 0, factor = 0, reps = 0, lapses = 0, left = 0,
                 odid = 0, odue = 0, flags = 0, data = '';",
        )
        .map_err(db_error("cannot reset exported scheduling"))?;
    remove_system_tags(connection)
}

fn restore_filtered_cards(
    connection: &Connection,
    filtered: &[i64],
) -> Result<(), FormatError> {
    let list = placeholders(filtered.len());
    connection
        .execute(
            &format!(
                "UPDATE cards SET
                    due = CASE WHEN odue > 0 THEN odue ELSE due END,
                    odid = 0, odue = 0
                 WHERE did IN ({list})"
            ),
            rusqlite::params_from_iter(filtered.iter().copied()),
        )
        .map_err(db_error("cannot restore cards from filtered decks"))?;
    Ok(())
}

fn reset_deck_configs(
    connection: &Connection,
    cleared: &'static str,
) -> Result<(), FormatError> {
    let mut configs = BTreeMap::new();
    configs.insert(
        "1".to_owned(),
        ranki_storage::schema11_default_deck_config(0),
    );
    connection
        .execute(
            "UPDATE col SET dconf = ?1 WHERE id = 1",
            params![
                serde_json::to_string(&configs)
                    .map_err(json_error("cannot encode deck configs"))?
            ],
        )
        .map_err(db_error(cleared))?;
    Ok(())
}

fn remove_system_tags(connection: &Connection) -> Result<(), FormatError> {
    let rows = connection.query_all(
        Query::new("SELECT id, tags FROM notes", "cannot read exported tags"),
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut update = connection
        .prepare("UPDATE notes SET tags = ?1 WHERE id = ?2")
        .map_err(db_error("cannot write exported tags"))?;
    for (id, tags) in rows {
        let normalized_tags = canonical_tags(&tags);
        if normalized_tags != tags {
            update
                .execute(params![normalized_tags, id])
                .map_err(db_error("cannot write exported tags"))?;
        }
    }
    Ok(())
}

fn keep_deck_id(id: &str, decks: &BTreeSet<i64>) -> bool {
    id.parse::<i64>().is_ok_and(|value| decks.contains(&value))
}

struct DecksState {
    value: Value,
    text: String,
}

impl DecksState {
    const fn new(value: Value, text: String) -> Self {
        Self { value, text }
    }

    fn retain_decks(
        &mut self,
        connection: &Connection,
        decks: &BTreeSet<i64>,
    ) -> Result<BTreeSet<i64>, FormatError> {
        let before = self.value.as_object().map_or(0, Map::len);
        if let Some(object) = self.value.as_object_mut() {
            object.retain(|id, _| keep_deck_id(id, decks));
        }
        let after = self.value.as_object().map_or(0, Map::len);
        if after != before {
            self.save(connection)?;
        }
        Ok(self.config_ids())
    }

    fn save(&self, connection: &Connection) -> Result<(), FormatError> {
        let encoded = serde_json::to_string(&self.value)
            .map_err(json_error("cannot write exported metadata"))?;
        if encoded == self.text {
            return Ok(());
        }
        connection
            .execute("UPDATE col SET decks = ?1 WHERE id = 1", params![encoded])
            .map_err(db_error("cannot write exported metadata"))?;
        Ok(())
    }

    fn config_ids(&self) -> BTreeSet<i64> {
        self.value
            .as_object()
            .map(|object| {
                object
                    .values()
                    .filter_map(|deck| deck.get("conf").and_then(conf_id))
                    .collect()
            })
            .unwrap_or_default()
    }
}

struct DeckNormalizer {
    policy: Normalization,
    filtered: Vec<i64>,
}

impl DeckNormalizer {
    const fn new(policy: Normalization) -> Self {
        Self {
            policy,
            filtered: Vec::new(),
        }
    }

    fn normalize_object(&mut self, object: &mut Map<String, Value>) {
        for (key, entry) in object.iter_mut() {
            self.normalize_entry(key, entry);
        }
        if !self.policy.with_deck_configs {
            reset_deck_configs_in_decks(object);
        }
    }

    fn normalize_entry(&mut self, key: &str, entry: &mut Value) {
        if let Some(deck) = entry.as_object_mut() {
            self.normalize_deck(key, deck);
        }
    }

    fn normalize_deck(&mut self, key: &str, deck: &mut Map<String, Value>) {
        let is_filtered =
            deck.get("dyn").and_then(Value::as_i64).unwrap_or_default() != 0;
        if !self.policy.with_scheduling {
            reset_day_counts(deck);
        }
        if !is_filtered || self.policy.preserve_filtered {
            return;
        }
        if let Ok(id) = key.parse::<i64>() {
            self.filtered.push(id);
        }
        let _ = deck.insert("dyn".to_owned(), Value::from(0));
        reset_day_counts(deck);
        let _ = deck.insert("extendNew".to_owned(), Value::from(0));
        let _ = deck.insert("extendRev".to_owned(), Value::from(0));
        if self.policy.with_deck_configs
            && deck.get("conf").and_then(conf_id).is_none()
        {
            let _ = deck.insert("conf".to_owned(), Value::from(1));
        }
    }
}

fn reset_day_counts(deck: &mut Map<String, Value>) {
    for key in ["lrnToday", "revToday", "newToday", "timeToday"] {
        let _ = deck.insert(key.to_owned(), serde_json::json!([0, 0]));
    }
}

fn reset_deck_configs_in_decks(decks: &mut Map<String, Value>) {
    for deck in decks.values_mut().filter_map(Value::as_object_mut) {
        let _ = deck.insert("conf".to_owned(), Value::from(1));
    }
}

#[derive(Default)]
struct DeckNames {
    names: BTreeMap<i64, String>,
    by_name: BTreeMap<String, i64>,
}

fn deck_names_from_state(state: Option<&DecksState>) -> BTreeMap<i64, String> {
    let Some(object) =
        state.and_then(|decks_state| decks_state.value.as_object())
    else {
        return BTreeMap::new();
    };
    let mut names = BTreeMap::new();
    for (id, deck) in object {
        add_deck_name(&mut names, id, deck);
    }
    names
}

fn add_deck_name(names: &mut BTreeMap<i64, String>, id: &str, deck: &Value) {
    let Some(deck_id) = id.parse::<i64>().ok() else {
        return;
    };
    let Some(name) = deck.get("name").and_then(Value::as_str) else {
        return;
    };
    let _ = names.insert(deck_id, name.to_owned());
}

impl DeckNames {
    fn from_state(state: Option<&DecksState>) -> Self {
        let names = deck_names_from_state(state);
        let by_name =
            names.iter().map(|(id, name)| (name.clone(), *id)).collect();
        Self { names, by_name }
    }

    fn add_parents(&self, decks: &mut BTreeSet<i64>, deck_id: i64) {
        let Some(name) = self.names.get(&deck_id) else {
            return;
        };
        let mut parts = name.split("::").collect::<Vec<_>>();
        while parts.len() > 1 {
            parts.pop();
            let parent = parts.join("::");
            self.insert_parent(decks, &parent);
        }
    }

    fn insert_parent(&self, decks: &mut BTreeSet<i64>, parent: &str) {
        if let Some(id) = self.by_name.get(parent) {
            let _ = decks.insert(*id);
        }
    }
}

fn prune_json_ids(
    connection: &Connection,
    key: &str,
    ids: &BTreeSet<i64>,
) -> Result<(), FormatError> {
    let stored: Option<String> = connection
        .query_row(&format!("SELECT {key} FROM col WHERE id = 1"), [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(db_error("cannot read exported metadata"))?;
    let Some(json_text) = stored.filter(|value| !value.trim().is_empty())
    else {
        return Ok(());
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&json_text) else {
        return Ok(());
    };
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };
    let before = object.len();
    object.retain(|id, _| {
        id.parse::<i64>().is_ok_and(|value| ids.contains(&value))
    });
    if value.as_object().map_or(0, Map::len) != before {
        let encoded = serde_json::to_string(&value)
            .map_err(json_error("cannot write exported metadata"))?;
        if encoded != json_text {
            connection
                .execute(
                    &format!("UPDATE col SET {key} = ?1 WHERE id = 1"),
                    params![encoded],
                )
                .map_err(db_error("cannot write exported metadata"))?;
        }
    }
    Ok(())
}
