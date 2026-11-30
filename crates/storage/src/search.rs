//! A small, parameterized subset of Anki's search syntax, plus card
//! paging.

use crate::Collection;
use crate::anki;
use crate::conn::backend;
use crate::conn::invalid;
use crate::deck_subtree_ids;
use crate::queue;
use crate::search;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::NoteModel;
use ranki_model::StoreError;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use std::mem;
/// The tables a search clause needs to read.
pub enum SearchSource {
    /// The clause reads note fields, tags, or note types.
    Notes,
    /// The clause only filters cards by deck.
    Deck,
    /// The clause only filters cards by state or matches everything.
    Cards,
}

pub struct SearchQuery {
    pub clause: String,
    pub params: Vec<SqlValue>,
    pub source: SearchSource,
}

#[expect(
    clippy::too_many_arguments,
    reason = "search clauses need tokens, decks, models and current timing"
)]
pub fn build(
    tokens: &[String],
    decks: &[Deck],
    models: &[NoteModel],
    today: i64,
    learn_cutoff: i64,
) -> Result<SearchQuery, StoreError> {
    let mut conditions = Vec::new();
    let mut params = Vec::new();
    let mut needs_notes = false;
    for token in tokens {
        let condition = match token.split_once(':') {
            Some(("deck", value)) => deck_condition(value, decks, &mut params),
            Some(("tag", value)) => {
                needs_notes = true;
                params.push(SqlValue::Text(like_pattern(value, true)));
                "(' ' || n.tags || ' ') LIKE ? ESCAPE '\\'".into()
            }
            Some(("note", value)) => {
                needs_notes = true;
                model_condition(value, models, &mut params)
            }
            Some(("is", value)) => state_condition(value, today, learn_cutoff)?,
            _ => {
                needs_notes = true;
                params.push(SqlValue::Text(like_pattern(token, false)));
                "n.flds LIKE ? ESCAPE '\\'".into()
            }
        };
        conditions.push(condition);
    }
    if conditions.is_empty() {
        conditions.push("1 = 1".into());
    }
    let source = if needs_notes {
        SearchSource::Notes
    } else if tokens.len() == 1
        && tokens.first().is_some_and(|token| {
            matches!(token.split_once(':'), Some(("deck", _)))
        })
    {
        SearchSource::Deck
    } else {
        SearchSource::Cards
    };
    Ok(SearchQuery {
        clause: conditions.join(" AND "),
        params,
        source,
    })
}

/// Whether a token set needs a deck or note-type lookup to build its clause.
///
/// Deck and note-type filters resolve names against the collection, and that
/// lookup reads and parses the whole collection row. Plain field text and
/// `is:`/`tag:` filters never need it.
pub fn needs_decks(tokens: &[String]) -> bool {
    tokens
        .iter()
        .any(|token| matches!(token.split_once(':'), Some(("deck", _))))
}

pub fn needs_models(tokens: &[String]) -> bool {
    tokens
        .iter()
        .any(|token| matches!(token.split_once(':'), Some(("note", _))))
}

/// Whether a query needs the current day and learn-ahead cutoff.
pub fn needs_timing(tokens: &[String]) -> bool {
    tokens.iter().any(|token| {
        token.split_once(':').is_some_and(|(key, value)| {
            key.eq_ignore_ascii_case("is") && value.eq_ignore_ascii_case("due")
        })
    })
}

pub fn tokenize(query: &str) -> Result<Vec<String>, StoreError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for character in query.chars() {
        if escaped {
            current.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character.is_whitespace() && !quoted {
            flush_token(&mut tokens, &mut current);
        } else {
            current.push(character);
        }
    }
    if quoted {
        return Err(StoreError::InvalidData(
            "unterminated quote in search".into(),
        ));
    }
    if escaped {
        current.push('\\');
    }
    flush_token(&mut tokens, &mut current);
    Ok(tokens)
}

fn flush_token(tokens: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        tokens.push(mem::take(current));
    }
}
fn deck_matches(name: &str, pattern: &str) -> bool {
    if wildcard_match(name, pattern) {
        return true;
    }
    let prefix = format!("{}::", pattern.to_lowercase());
    name.to_lowercase().starts_with(&prefix)
}

fn deck_condition(
    value: &str,
    decks: &[Deck],
    params: &mut Vec<SqlValue>,
) -> String {
    let mut ids = Vec::new();
    for deck in decks {
        if deck_matches(&deck.name, value) {
            ids.extend(deck_subtree_ids(decks, &deck.name));
        }
    }
    ids.sort_unstable();
    ids.dedup();
    id_condition("c.did", &ids, params)
}

fn model_condition(
    value: &str,
    models: &[NoteModel],
    params: &mut Vec<SqlValue>,
) -> String {
    let ids: Vec<Id> = models
        .iter()
        .filter(|model| wildcard_match(&model.name, value))
        .map(|model| model.id)
        .collect();
    id_condition("n.mid", &ids, params)
}

fn id_condition(
    column: &str,
    ids: &[Id],
    params: &mut Vec<SqlValue>,
) -> String {
    if ids.is_empty() {
        return "0".into();
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    params.extend(ids.iter().map(|id| SqlValue::Integer(*id)));
    format!("{column} IN ({placeholders})")
}

fn state_condition(
    value: &str,
    today: i64,
    learn_cutoff: i64,
) -> Result<String, StoreError> {
    let condition = match value.to_ascii_lowercase().as_str() {
        "new" => String::from("c.type = 0"),
        "learn" | "learning" | "relearn" => String::from("c.type IN (1, 3)"),
        "review" => String::from("c.type IN (2, 3)"),
        "suspended" => String::from("c.queue = -1"),
        "buried" => String::from("c.queue IN (-2, -3)"),
        "due" => format!(
            "((c.queue IN (2, 3) AND c.due <= {today}) OR \
             (c.queue IN (1, 4) AND c.due <= {learn_cutoff}))"
        ),
        _ => {
            return Err(StoreError::InvalidData(format!(
                "unsupported is: filter: {value}"
            )));
        }
    };
    Ok(condition)
}

fn like_pattern(value: &str, wrap: bool) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
        .replace('*', "%");
    if wrap {
        format!("% {escaped} %")
    } else {
        format!("%{escaped}%")
    }
}

fn wildcard_match(text: &str, pattern: &str) -> bool {
    let lowercase_text = text.to_lowercase();
    let lowercase_pattern = pattern.to_lowercase();
    let parts: Vec<&str> = lowercase_pattern.split('*').collect();
    let Some(first) = parts.first() else {
        return false;
    };
    if parts.len() == 1 {
        return lowercase_text == *first;
    }
    if !lowercase_text.starts_with(first) {
        return false;
    }
    let mut position = first.len();
    for (index, part) in parts.iter().enumerate().skip(1) {
        if index.saturating_add(1) == parts.len() {
            return lowercase_text
                .get(position..)
                .is_some_and(|tail| tail.ends_with(part));
        }
        let Some(found) = lowercase_text
            .get(position..)
            .and_then(|tail| tail.find(part))
        else {
            return false;
        };
        position = position.saturating_add(found).saturating_add(part.len());
    }
    true
}

impl Collection {
    /// Builds a search query with the current day and learn-ahead cutoff.
    pub(crate) fn search_query_timed(
        &self,
        query: &str,
    ) -> Result<search::SearchQuery, StoreError> {
        let tokens = search::tokenize(query)?;
        let decks = if search::needs_decks(&tokens) {
            self.deck_list()?
        } else {
            Vec::new()
        };
        let models = if search::needs_models(&tokens) {
            self.model_list()?
        } else {
            Vec::new()
        };
        let (today, learn_cutoff) = if search::needs_timing(&tokens) {
            let now = anki::now_secs()?;
            let timing = self.timing(now)?;
            (
                i64::from(timing.days_elapsed),
                now.saturating_add(queue::learn_ahead_secs(&self.conn)?),
            )
        } else {
            (0, 0)
        };
        search::build(&tokens, &decks, &models, today, learn_cutoff)
    }

    /// Chooses the smallest source that satisfies a card-id search.
    pub(crate) fn card_source(
        &self,
        search: &search::SearchQuery,
    ) -> Result<&'static str, StoreError> {
        match search.source {
            search::SearchSource::Notes => {
                Ok("cards c JOIN notes n ON n.id = c.nid")
            }
            search::SearchSource::Deck if self.deck_is_broad(search)? => {
                Ok("cards c NOT INDEXED")
            }
            search::SearchSource::Deck | search::SearchSource::Cards => {
                Ok("cards c")
            }
        }
    }

    /// A broad deck filter is cheaper as a rowid scan than as an index lookup
    /// followed by a sort. Counts are exact and use the deck index.
    fn deck_is_broad(
        &self,
        search: &search::SearchQuery,
    ) -> Result<bool, StoreError> {
        let total = self
            .conn
            .query_row("SELECT COUNT(*) FROM cards", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(backend)?;
        if total == 0 {
            return Ok(false);
        }
        let sql =
            format!("SELECT COUNT(*) FROM cards c WHERE {}", search.clause);
        let matched = self
            .conn
            .query_row(&sql, params_from_iter(search.params.clone()), |row| {
                row.get::<_, i64>(0)
            })
            .map_err(backend)?;
        Ok(matched.saturating_mul(2) >= total)
    }

    /// Returns up to `limit` matching card ids starting at `offset`.
    ///
    /// # Errors
    /// Returns an error when the query is invalid, a page bound is too large,
    /// or the database cannot be read.
    #[expect(
        clippy::too_many_arguments,
        reason = "page bounds stay explicit at the call site"
    )]
    pub fn find_cards_page(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Id>, StoreError> {
        let limit_value =
            i64::try_from(limit).map_err(|_| invalid("limit too large"))?;
        let offset_value =
            i64::try_from(offset).map_err(|_| invalid("offset too large"))?;
        let search = self.search_query_timed(query)?;
        let source = self.card_source(&search)?;
        let sql = format!(
            "SELECT c.id FROM {source} WHERE {} ORDER BY c.id LIMIT ? OFFSET ?",
            search.clause
        );
        let mut parameters = search.params;
        parameters.push(SqlValue::Integer(limit_value));
        parameters.push(SqlValue::Integer(offset_value));
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), |row| row.get::<_, Id>(0))
            .map_err(backend)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(backend)?);
        }
        Ok(ids)
    }
}
