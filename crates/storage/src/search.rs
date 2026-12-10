//! A small, parameterized subset of Anki's search syntax, plus card
//! paging.

use crate::Collection;
use crate::anki;
use crate::conn::backend;
use crate::conn::invalid;
use crate::deck_subtree_ids;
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

/// What a plain-text token matches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlainMatch {
    /// Note fields only, as `ranki search` and `AnkiConnect` searches do.
    Fields,
    /// Note fields, tags, deck names, and note-type names, so the browser's
    /// search box finds a card by anything it can show about the note.
    Everywhere,
}

/// A parsed search expression. Adjacent terms join with an implicit AND.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    /// An empty query, which matches everything.
    All,
    Term(String, bool),
    Not(Box<Self>),
    And(Vec<Self>),
    Or(Vec<Self>),
}

#[expect(
    clippy::too_many_arguments,
    reason = "search clauses need tokens, decks, models and current timing"
)]
pub fn build(
    expr: &Expr,
    decks: &[Deck],
    models: &[NoteModel],
    today: i64,
    next_day_at: i64,
    learn_cutoff: i64,
    plain: PlainMatch,
) -> Result<SearchQuery, StoreError> {
    let mut builder = Builder {
        decks,
        models,
        today,
        next_day_at,
        learn_cutoff,
        plain,
        params: Vec::new(),
        needs_notes: false,
    };
    let clause = builder.condition(expr)?;
    let source = if builder.needs_notes {
        SearchSource::Notes
    } else if matches!(expr, Expr::Term(token, bare) if *bare && is_operand(token, "deck"))
    {
        SearchSource::Deck
    } else {
        SearchSource::Cards
    };
    Ok(SearchQuery {
        clause,
        params: builder.params,
        source,
    })
}

struct Builder<'a> {
    decks: &'a [Deck],
    models: &'a [NoteModel],
    today: i64,
    next_day_at: i64,
    learn_cutoff: i64,
    plain: PlainMatch,
    params: Vec<SqlValue>,
    needs_notes: bool,
}

impl Builder<'_> {
    fn condition(&mut self, expr: &Expr) -> Result<String, StoreError> {
        match expr {
            Expr::All => Ok("1 = 1".into()),
            Expr::Term(token, bare) => self.term(token, *bare),
            Expr::Not(inner) => Ok(format!("NOT ({})", self.condition(inner)?)),
            Expr::And(nodes) => self.join_condition(nodes, " AND "),
            Expr::Or(nodes) => self.join_condition(nodes, " OR "),
        }
    }

    fn join_condition(
        &mut self,
        nodes: &[Expr],
        joiner: &str,
    ) -> Result<String, StoreError> {
        let mut conditions = Vec::with_capacity(nodes.len());
        for node in nodes {
            conditions.push(self.condition(node)?);
        }
        Ok(match conditions.len() {
            1 => conditions.join(joiner),
            _ => format!("({})", conditions.join(joiner)),
        })
    }

    fn term(
        &mut self,
        token: &str,
        bare_colon: bool,
    ) -> Result<String, StoreError> {
        if bare_colon && let Some((key, value)) = token.split_once(':') {
            return self.operand(key, value);
        }
        if let Some((key, value)) = token.split_once(':')
            && let Some(condition) = self.field_condition(key, value)
        {
            return Ok(condition);
        }
        self.needs_notes = true;
        Ok(plain_condition(
            token,
            self.plain,
            self.decks,
            self.models,
            &mut self.params,
        ))
    }

    fn operand(
        &mut self,
        key: &str,
        value: &str,
    ) -> Result<String, StoreError> {
        if key.eq_ignore_ascii_case("deck") {
            return Ok(deck_condition(value, self.decks, &mut self.params));
        }
        if key.eq_ignore_ascii_case("tag") {
            self.needs_notes = true;
            self.params.push(SqlValue::Text(like_pattern(value, true)));
            return Ok("(' ' || n.tags || ' ') LIKE ? ESCAPE '\\'".into());
        }
        if key.eq_ignore_ascii_case("note") {
            self.needs_notes = true;
            return Ok(model_condition(value, self.models, &mut self.params));
        }
        if key.eq_ignore_ascii_case("is") {
            if matches!(value.to_ascii_lowercase().as_str(), "leech" | "marked")
            {
                self.needs_notes = true;
            }
            return state_condition(
                value,
                self.today,
                self.learn_cutoff,
                &mut self.params,
            );
        }
        if key.eq_ignore_ascii_case("prop") {
            return prop_condition(value, self.today, self.next_day_at);
        }
        if key.eq_ignore_ascii_case("added") {
            return added_condition(value, self.next_day_at, &mut self.params);
        }
        if key.eq_ignore_ascii_case("edited") {
            self.needs_notes = true;
            return edited_condition(value, self.next_day_at, &mut self.params);
        }
        if key.eq_ignore_ascii_case("rated") {
            return rated_condition(value, self.next_day_at, &mut self.params);
        }
        if key.eq_ignore_ascii_case("cid") {
            return id_list_condition("c.id", value, "cid", &mut self.params);
        }
        if key.eq_ignore_ascii_case("nid") {
            return id_list_condition("c.nid", value, "nid", &mut self.params);
        }
        if let Some(condition) = self.field_condition(key, value) {
            return Ok(condition);
        }
        Err(StoreError::InvalidData(format!(
            "unsupported search operand: {key}"
        )))
    }

    /// Field scoped search such as `Front:dog`. The key resolves against
    /// field names on every note type. The value must match inside that
    /// one field, never across the separator between fields.
    fn field_condition(&mut self, key: &str, value: &str) -> Option<String> {
        let pattern = like_pattern(value, false);
        let mut branches = Vec::new();
        for model in self.models {
            for (index, field) in model.fields.iter().enumerate() {
                if !wildcard_match(field, key) {
                    continue;
                }
                self.needs_notes = true;
                self.params.push(SqlValue::Integer(model.id));
                self.params.push(SqlValue::Text(pattern.clone()));
                branches.push(format!(
                    "(n.mid = ? AND EXISTS (WITH RECURSIVE parts(rest, idx) AS \
                     (SELECT n.flds, 0 UNION ALL \
                     SELECT substr(rest, instr(rest, char(31)) + 1), idx + 1 \
                     FROM parts WHERE instr(rest, char(31)) > 0 AND idx < {index}) \
                     SELECT 1 FROM parts WHERE idx = {index} AND \
                     (CASE WHEN instr(rest, char(31)) = 0 THEN rest \
                     ELSE substr(rest, 1, instr(rest, char(31)) - 1) END) \
                     LIKE ? ESCAPE '\\'))"
                ));
            }
        }
        match branches.len() {
            0 => None,
            1 => branches.pop(),
            _ => Some(format!("({})", branches.join(" OR "))),
        }
    }
}

fn is_operand(token: &str, name: &str) -> bool {
    token
        .split_once(':')
        .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
}

/// Whether a token set needs a deck or note-type lookup to build its clause.
///
/// Deck and note-type filters resolve names against the collection, and that
/// lookup reads and parses the whole collection row. Plain text needs it only
/// when it matches everywhere, and `is:`/`tag:` filters never do.
pub fn needs_decks(tokens: &[(String, bool)], plain: PlainMatch) -> bool {
    plain_needs_names(plain, tokens) || has_operand(tokens, "deck")
}

pub fn needs_models(tokens: &[(String, bool)], plain: PlainMatch) -> bool {
    plain_needs_names(plain, tokens)
        || has_operand(tokens, "note")
        || has_field_term(tokens)
}

/// Whether a term names a field, so models must load to resolve it. A bare
/// colon term whose key is no known operand is a field candidate.
fn has_field_term(tokens: &[(String, bool)]) -> bool {
    tokens.iter().any(|(token, bare)| {
        let Some((key, _)) = token.split_once(':') else {
            return false;
        };
        if KNOWN_OPERANDS
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
        {
            return false;
        }
        *bare || key.contains(' ')
    })
}

const KNOWN_OPERANDS: [&str; 10] = [
    "deck", "tag", "note", "is", "prop", "added", "edited", "rated", "cid",
    "nid",
];

/// A plain token matches deck and note-type names when it matches everywhere,
/// so the name lookup runs only when one of those tokens is present.
fn plain_needs_names(plain: PlainMatch, tokens: &[(String, bool)]) -> bool {
    plain == PlainMatch::Everywhere
        && tokens.iter().any(|(token, bare)| is_plain(token, *bare))
}

fn has_operand(tokens: &[(String, bool)], name: &str) -> bool {
    tokens
        .iter()
        .any(|(token, bare)| *bare && is_operand(token, name))
}
/// Whether a token carries no operand, so it is matched as text. A quoted
/// or escaped first colon is plain text, not an operand.
const fn is_plain(_token: &str, bare_colon: bool) -> bool {
    !bare_colon
}
/// Whether a query needs the current day and learn-ahead cutoff.
pub fn needs_timing(tokens: &[(String, bool)]) -> bool {
    tokens.iter().any(|(token, bare)| {
        if !*bare {
            return false;
        }
        token.split_once(':').is_some_and(|(key, value)| {
            (key.eq_ignore_ascii_case("is")
                && value.eq_ignore_ascii_case("due"))
                || (key.eq_ignore_ascii_case("prop")
                    && value.get(..3).is_some_and(|name| name == "due"))
                || key.eq_ignore_ascii_case("added")
                || key.eq_ignore_ascii_case("edited")
                || key.eq_ignore_ascii_case("rated")
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Term(String, bool),
    Not,
    LParen,
    RParen,
    Or,
}

const MAX_DEPTH: usize = 64;

/// Splits a query into terms and grammar tokens. Quotes group words and a
/// backslash escapes the next character, so an escaped or quoted `or`, `-`,
/// or parenthesis stays part of a term.
#[expect(clippy::too_many_lines, reason = "one pass over the query characters")]
pub fn lex(query: &str) -> Result<Vec<Token>, StoreError> {
    let chars: Vec<char> = query.chars().collect();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut literal = false;
    let mut bare_colon = false;
    let mut colon_seen = false;
    let mut quoted = false;
    let mut escaped = false;
    for (index, &character) in chars.iter().enumerate() {
        if escaped {
            if character == ':' && !colon_seen {
                colon_seen = true;
            }
            current.push(character);
            literal = true;
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == '"' {
            quoted = !quoted;
            literal = true;
            continue;
        }
        if !quoted {
            if character.is_whitespace() {
                flush_token(
                    &mut tokens,
                    &mut current,
                    &mut literal,
                    &mut bare_colon,
                    &mut colon_seen,
                );
                continue;
            }
            if character == '(' {
                flush_token(
                    &mut tokens,
                    &mut current,
                    &mut literal,
                    &mut bare_colon,
                    &mut colon_seen,
                );
                tokens.push(Token::LParen);
                continue;
            }
            if character == ')' {
                flush_token(
                    &mut tokens,
                    &mut current,
                    &mut literal,
                    &mut bare_colon,
                    &mut colon_seen,
                );
                tokens.push(Token::RParen);
                continue;
            }
            if character == '-' && current.is_empty() && !literal {
                let negates = chars
                    .get(index.saturating_add(1))
                    .is_some_and(|next| !next.is_whitespace());
                if negates {
                    tokens.push(Token::Not);
                    continue;
                }
            }
        }
        if character == ':' && !colon_seen {
            colon_seen = true;
            bare_colon = !quoted;
        }
        current.push(character);
    }
    if quoted {
        return Err(StoreError::InvalidData(
            "unterminated quote in search".into(),
        ));
    }
    if escaped {
        current.push('\\');
    }
    flush_token(
        &mut tokens,
        &mut current,
        &mut literal,
        &mut bare_colon,
        &mut colon_seen,
    );
    Ok(tokens)
}

#[expect(
    clippy::too_many_arguments,
    reason = "flush needs the token list and the per-term lexer state"
)]
fn flush_token(
    tokens: &mut Vec<Token>,
    current: &mut String,
    literal: &mut bool,
    bare_colon: &mut bool,
    colon_seen: &mut bool,
) {
    if current.is_empty() {
        *literal = false;
        *bare_colon = false;
        *colon_seen = false;
        return;
    }
    let term = mem::take(current);
    if !*literal && term.eq_ignore_ascii_case("or") {
        tokens.push(Token::Or);
    } else {
        tokens.push(Token::Term(term, *bare_colon));
    }
    *literal = false;
    *bare_colon = false;
    *colon_seen = false;
}

/// Parses lexed tokens into an expression. Adjacent terms join with AND, OR
/// binds loosest, and a leading minus negates the next term or group.
pub fn parse(tokens: &[Token]) -> Result<Expr, StoreError> {
    if tokens.is_empty() {
        return Ok(Expr::All);
    }
    let mut parser = Parser { tokens, pos: 0 };
    let expr = parser.parse_or(0)?;
    if parser.pos != tokens.len() {
        return Err(invalid("unopened group in search"));
    }
    Ok(expr)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn parse_or(&mut self, depth: usize) -> Result<Expr, StoreError> {
        let mut nodes = vec![self.parse_and(depth)?];
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos = self.pos.saturating_add(1);
            nodes.push(self.parse_and(depth)?);
        }
        Ok(unwrap_single(nodes, Expr::Or))
    }

    fn parse_and(&mut self, depth: usize) -> Result<Expr, StoreError> {
        let mut nodes = Vec::new();
        while matches!(
            self.peek(),
            Some(Token::Term(_, _) | Token::Not | Token::LParen)
        ) {
            nodes.push(self.parse_unary(depth)?);
        }
        if nodes.is_empty() {
            return Err(invalid("missing search term"));
        }
        Ok(unwrap_single(nodes, Expr::And))
    }

    fn parse_unary(&mut self, depth: usize) -> Result<Expr, StoreError> {
        if depth > MAX_DEPTH {
            return Err(invalid("search groups nested too deeply"));
        }
        match self.peek() {
            Some(Token::Not) => {
                self.pos = self.pos.saturating_add(1);
                Ok(Expr::Not(Box::new(
                    self.parse_unary(depth.saturating_add(1))?,
                )))
            }
            Some(Token::LParen) => {
                self.pos = self.pos.saturating_add(1);
                let inner = self.parse_or(depth.saturating_add(1))?;
                if matches!(self.peek(), Some(Token::RParen)) {
                    self.pos = self.pos.saturating_add(1);
                    Ok(inner)
                } else {
                    Err(invalid("unclosed group in search"))
                }
            }
            Some(Token::Term(text, bare)) => {
                let cloned = (text.clone(), *bare);
                self.pos = self.pos.saturating_add(1);
                Ok(Expr::Term(cloned.0, cloned.1))
            }
            _ => Err(invalid("missing search term")),
        }
    }
}

fn unwrap_single(nodes: Vec<Expr>, join: fn(Vec<Expr>) -> Expr) -> Expr {
    if let [only] = nodes.as_slice() {
        only.clone()
    } else {
        join(nodes)
    }
}

/// The terms in an expression, in order. Loading decisions read these
/// before the expression builds its clause.
pub fn expr_terms(expr: &Expr) -> Vec<(String, bool)> {
    let mut terms = Vec::new();
    collect_terms(expr, &mut terms);
    terms
}

fn collect_terms(expr: &Expr, terms: &mut Vec<(String, bool)>) {
    match expr {
        Expr::All => {}
        Expr::Term(term, bare) => terms.push((term.clone(), *bare)),
        Expr::Not(inner) => collect_terms(inner, terms),
        Expr::And(nodes) | Expr::Or(nodes) => {
            for node in nodes {
                collect_terms(node, terms);
            }
        }
    }
}

/// The condition a token without an operand contributes. Everywhere also
/// matches tags, deck names, and note-type names.
#[expect(
    clippy::too_many_arguments,
    reason = "the condition needs the token, the match mode, the names, and the parameter list"
)]
fn plain_condition(
    token: &str,
    plain: PlainMatch,
    decks: &[Deck],
    models: &[NoteModel],
    params: &mut Vec<SqlValue>,
) -> String {
    params.push(SqlValue::Text(like_pattern(token, false)));
    let mut condition = String::from("n.flds LIKE ? ESCAPE '\\'");
    if plain == PlainMatch::Fields {
        return condition;
    }
    params.push(SqlValue::Text(like_pattern(token, false)));
    condition.push_str(" OR n.tags LIKE ? ESCAPE '\\'");
    let covered = matching_deck_ids(token, decks);
    condition.push_str(" OR ");
    condition.push_str(&id_condition("c.did", &covered, params));
    let covered = matching_model_ids(token, models);
    condition.push_str(" OR ");
    condition.push_str(&id_condition("n.mid", &covered, params));
    format!("({condition})")
}

fn matching_deck_ids(token: &str, decks: &[Deck]) -> Vec<Id> {
    let mut ids = Vec::new();
    for deck in decks {
        if name_matches(&deck.name, token) {
            ids.extend(deck_subtree_ids(decks, &deck.name));
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn matching_model_ids(token: &str, models: &[NoteModel]) -> Vec<Id> {
    models
        .iter()
        .filter(|model| name_matches(&model.name, token))
        .map(|model| model.id)
        .collect()
}

/// Whether a deck or note-type name holds the token, ignoring case.
fn name_matches(name: &str, token: &str) -> bool {
    wildcard_match(name, token)
        || name.to_lowercase().contains(&token.to_lowercase())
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

fn parse_days(value: &str, operand: &str) -> Result<i64, StoreError> {
    value
        .parse::<u32>()
        .map(|days| i64::from(days.max(1)))
        .map_err(|_| {
            StoreError::InvalidData(format!(
                "invalid {operand}: value: {value}"
            ))
        })
}

const fn day_cutoff_secs(next_day_at: i64, days: i64) -> i64 {
    next_day_at.saturating_sub(days.saturating_mul(86_400))
}

/// `added:N` matches cards whose note id time is in the last N days. Note
/// ids are millisecond timestamps, and `c.nid` carries the note id, so the
/// cards table answers without a notes join.
fn added_condition(
    value: &str,
    next_day_at: i64,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let days = parse_days(value, "added")?;
    let cutoff_ms = day_cutoff_secs(next_day_at, days).saturating_mul(1_000);
    params.push(SqlValue::Integer(cutoff_ms));
    Ok("c.nid > ?".into())
}

/// `edited:N` matches notes modified in the last N days, by `n.mod`.
fn edited_condition(
    value: &str,
    next_day_at: i64,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let days = parse_days(value, "edited")?;
    params.push(SqlValue::Integer(day_cutoff_secs(next_day_at, days)));
    Ok("n.mod > ?".into())
}

/// `rated:N` and `rated:N:E` match cards answered in the last N days,
/// optionally with button E (1 to 4), from the review log. Review log ids
/// are millisecond timestamps.
fn rated_condition(
    value: &str,
    next_day_at: i64,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let (days_text, ease_text) = match value.split_once(':') {
        Some((days, ease)) => (days, Some(ease)),
        None => (value, None),
    };
    let days = parse_days(days_text, "rated")?;
    let cutoff_ms = day_cutoff_secs(next_day_at, days).saturating_mul(1_000);
    params.push(SqlValue::Integer(cutoff_ms));
    let ease_condition = match ease_text {
        None => "ease > 0",
        Some(text) => {
            let ease = text.parse::<i64>().map_err(|_| {
                StoreError::InvalidData(format!(
                    "invalid rated: value: {value}"
                ))
            })?;
            if !(1..=4).contains(&ease) {
                return Err(StoreError::InvalidData(format!(
                    "invalid rated: value: {value}"
                )));
            }
            params.push(SqlValue::Integer(ease));
            "ease = ?"
        }
    };
    Ok(format!(
        "c.id IN (SELECT cid FROM revlog WHERE id >= ? AND {ease_condition})"
    ))
}

/// `cid:` and `nid:` take one id or a comma list of ids.
#[expect(
    clippy::too_many_arguments,
    reason = "the column, value, operand name, and parameters belong together"
)]
fn id_list_condition(
    column: &str,
    value: &str,
    operand: &str,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let mut ids = Vec::new();
    for part in value.split(',') {
        let valid =
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        if !valid {
            return Err(StoreError::InvalidData(format!(
                "invalid {operand}: value: {value}"
            )));
        }
        ids.push(part.parse::<i64>().map_err(|_| {
            StoreError::InvalidData(format!(
                "invalid {operand}: value: {value}"
            ))
        })?);
    }
    Ok(id_condition(column, &ids, params))
}
#[expect(
    clippy::too_many_arguments,
    reason = "the filter value, timing, and parameters belong together"
)]
fn state_condition(
    value: &str,
    today: i64,
    learn_cutoff: i64,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let condition = match value.to_ascii_lowercase().as_str() {
        "new" => String::from("c.type = 0"),
        "learn" | "learning" | "relearn" => String::from("c.type IN (1, 3)"),
        "review" => String::from("c.type IN (2, 3)"),
        "suspended" => String::from("c.queue = -1"),
        "buried" => String::from("c.queue IN (-2, -3)"),
        "mature" => String::from("(c.type = 2 AND c.ivl >= 21)"),
        "young" => String::from("(c.type = 2 AND c.ivl < 21)"),
        "leech" | "marked" => {
            let tag = value.to_ascii_lowercase();
            params.push(SqlValue::Text(like_pattern(&tag, true)));
            String::from("(' ' || n.tags || ' ') LIKE ? ESCAPE '\\'")
        }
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

/// Anki's `prop:due`, `prop:ivl`, `prop:reps`, and `prop:lapses` comparisons,
/// plus `prop:secs` and its alias `prop:time` for total review seconds.
///
/// `prop:due` counts days away from today, so 0 is today, 1 is tomorrow, and -1
/// was yesterday. Suspended, buried, and new cards never match. Review and day learning cards
/// store a day number. Learning and preview cards store a timestamp that Anki
/// divides into days against the next day boundary, truncating toward zero.
fn prop_condition(
    value: &str,
    today: i64,
    next_day_at: i64,
) -> Result<String, StoreError> {
    let unsupported = || {
        StoreError::InvalidData(format!("unsupported prop: filter: {value}"))
    };
    let Some(split) = value.find(['<', '>', '=', '!']) else {
        return Err(unsupported());
    };
    let (name, comparison) = value.split_at(split);
    let operator_len = match comparison.as_bytes() {
        [b'<' | b'>' | b'!', b'=', ..] => 2,
        _ => 1,
    };
    let (operator, digits) = comparison.split_at(operator_len);
    let number = digits.parse::<i64>().map_err(|_| {
        StoreError::InvalidData(format!("invalid prop: value: {value}"))
    })?;
    match name {
        "due" => {
            let day = number.saturating_add(today);
            let due = "(CASE WHEN c.odue != 0 THEN c.odue ELSE c.due END)";
            Ok(format!(
                "((c.queue IN (2, 3) AND {due} {operator} {day}) OR \
                 (c.queue IN (1, 4) AND ({due} - {next_day_at}) / 86400 {operator} {number}))"
            ))
        }
        "ivl" if number >= 0 => Ok(format!("c.ivl {operator} {number}")),
        "ivl" => Err(StoreError::InvalidData(format!(
            "invalid prop: interval: {value}"
        ))),
        "reps" if number >= 0 => Ok(format!("c.reps {operator} {number}")),
        "lapses" if number >= 0 => Ok(format!("c.lapses {operator} {number}")),
        "secs" | "time" if number >= 0 => Ok(format!(
            "((SELECT COALESCE(SUM(r.time), 0) FROM revlog r              WHERE r.cid = c.id) / 1000) {operator} {number}"
        )),
        "reps" | "lapses" | "secs" | "time" => Err(StoreError::InvalidData(
            format!("invalid prop: value: {value}"),
        )),
        _ => Err(unsupported()),
    }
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
        self.search_query_timed_with(query, search::PlainMatch::Fields)
    }

    /// Builds a search query, choosing what a plain token matches.
    pub(crate) fn search_query_timed_with(
        &self,
        query: &str,
        plain: search::PlainMatch,
    ) -> Result<search::SearchQuery, StoreError> {
        let tokens = search::lex(query)?;
        let expr = search::parse(&tokens)?;
        let terms = search::expr_terms(&expr);
        let decks = if search::needs_decks(&terms, plain) {
            self.deck_list()?
        } else {
            Vec::new()
        };
        let models = if search::needs_models(&terms, plain) {
            self.model_list()?
        } else {
            Vec::new()
        };
        let (today, next_day_at, learn_cutoff) = if search::needs_timing(&terms)
        {
            let now = anki::now_secs()?;
            let timing = self.timing(now)?;
            (
                i64::from(timing.days_elapsed),
                timing.next_day_at,
                now.saturating_add(self.learn_ahead_secs()?),
            )
        } else {
            (0, 0, 0)
        };
        search::build(
            &expr,
            &decks,
            &models,
            today,
            next_day_at,
            learn_cutoff,
            plain,
        )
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

#[cfg(test)]
mod tests {
    use super::Expr;
    use super::lex;
    use super::parse;

    fn parsed(query: &str) -> Expr {
        let tokens = lex(query).expect("lex");
        parse(&tokens).expect("parse")
    }

    fn parse_result(query: &str) -> Result<Expr, ranki_model::StoreError> {
        let tokens = lex(query)?;
        parse(&tokens)
    }

    fn term(text: &str) -> Expr {
        Expr::Term(text.into(), false)
    }

    #[test]
    fn terms_join_with_implicit_and() {
        assert_eq!(
            parsed("alpha beta"),
            Expr::And(vec![term("alpha"), term("beta")])
        );
    }

    #[test]
    fn or_binds_looser_than_and() {
        assert_eq!(
            parsed("alpha beta OR gamma"),
            Expr::Or(vec![
                Expr::And(vec![term("alpha"), term("beta")]),
                term("gamma"),
            ])
        );
        assert_eq!(
            parsed("alpha or beta"),
            Expr::Or(vec![term("alpha"), term("beta")])
        );
    }

    #[test]
    fn minus_negates_terms_and_groups() {
        assert_eq!(parsed("-alpha"), Expr::Not(Box::new(term("alpha"))));
        assert_eq!(
            parsed("alpha -(beta OR gamma)"),
            Expr::And(vec![
                term("alpha"),
                Expr::Not(Box::new(Expr::Or(vec![
                    term("beta"),
                    term("gamma")
                ]))),
            ])
        );
    }

    #[test]
    fn quotes_and_escapes_keep_special_words_literal() {
        assert_eq!(parsed("\"a dog\""), term("a dog"));
        assert_eq!(parsed("\"or\""), term("or"));
        assert_eq!(parsed("\\-free"), term("-free"));
        assert_eq!(parsed("dog\\-cat"), term("dog-cat"));
        assert_eq!(parsed("\\(x\\)"), term("(x)"));
        assert_eq!(
            parsed("deck:\"french words\""),
            Expr::Term("deck:french words".into(), true)
        );
        assert_eq!(parsed("\"12:30\""), term("12:30"));
        assert_eq!(parsed("12\\:30"), term("12:30"));
    }

    #[test]
    fn malformed_groups_error() {
        for query in ["alpha OR", "OR alpha", "(alpha", "alpha)", "()"] {
            assert!(parse_result(query).is_err(), "{query}");
        }
        assert_eq!(parsed("-"), term("-"), "a lone minus is plain text");
    }

    #[test]
    fn empty_query_matches_everything() {
        assert_eq!(parsed(""), Expr::All);
        assert_eq!(parsed("  "), Expr::All);
    }

    #[test]
    fn field_search_clause_stays_small_at_high_indexes() {
        let model = ranki_model::NoteModel {
            id: 7,
            name: "Wide".into(),
            fields: (0..10).map(|index| format!("F{index}")).collect(),
            ..Default::default()
        };
        let tokens = lex("F8:dog").expect("lex");
        let expr = parse(&tokens).expect("parse");
        let query = super::build(
            &expr,
            &[],
            &[model],
            0,
            0,
            0,
            super::PlainMatch::Fields,
        )
        .expect("build");
        assert!(
            query.clause.len() < 1_500,
            "clause grows with the field index: {}",
            query.clause.len()
        );
    }
}
