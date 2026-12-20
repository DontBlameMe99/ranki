use crate::Collection;
use crate::anki;
use crate::conn::Query;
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
pub enum SearchSource {
    Notes,
    Deck,
    Cards,
}

pub struct SearchQuery {
    pub clause: String,
    pub params: Vec<SqlValue>,
    pub source: SearchSource,
    pub clock_at: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlainMatch {
    Fields,
    Everywhere,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    All,
    Term(String, bool),
    Not(Box<Self>),
    And(Vec<Self>),
    Or(Vec<Self>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchClock {
    pub today: i64,
    pub next_day_at: i64,
    pub learn_cutoff: i64,
}

pub struct SearchContext<'a> {
    pub decks: &'a [Deck],
    pub models: &'a [NoteModel],
    pub clock: SearchClock,
    pub plain: PlainMatch,
}

pub fn build(
    expr: &Expr,
    context: &SearchContext<'_>,
) -> Result<SearchQuery, StoreError> {
    let mut builder = Builder {
        decks: context.decks,
        models: context.models,
        today: context.clock.today,
        next_day_at: context.clock.next_day_at,
        learn_cutoff: context.clock.learn_cutoff,
        plain: context.plain,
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
        clock_at: None,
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
        Ok(self.plain_condition(token))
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
            self.needs_notes |= matches!(
                value.to_ascii_lowercase().as_str(),
                "leech" | "marked"
            );
            return self.state_condition(value);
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
            return id_list_condition(IdField::Card, value, &mut self.params);
        }
        if key.eq_ignore_ascii_case("nid") {
            return id_list_condition(IdField::Note, value, &mut self.params);
        }
        if let Some(condition) = self.field_condition(key, value) {
            return Ok(condition);
        }
        Err(StoreError::InvalidData(format!(
            "unsupported search operand: {key}"
        )))
    }

    fn plain_condition(&mut self, token: &str) -> String {
        self.params.push(SqlValue::Text(like_pattern(token, false)));
        let mut condition = String::from("n.flds LIKE ? ESCAPE '\\'");
        if self.plain == PlainMatch::Fields {
            return condition;
        }
        self.params.push(SqlValue::Text(like_pattern(token, false)));
        condition.push_str(" OR n.tags LIKE ? ESCAPE '\\'");
        let covered = matching_deck_ids(token, self.decks);
        condition.push_str(" OR ");
        condition.push_str(&id_condition("c.did", &covered, &mut self.params));
        let covered = matching_model_ids(token, self.models);
        condition.push_str(" OR ");
        condition.push_str(&id_condition("n.mid", &covered, &mut self.params));
        format!("({condition})")
    }

    fn state_condition(&mut self, value: &str) -> Result<String, StoreError> {
        let condition = match value.to_ascii_lowercase().as_str() {
            "new" => String::from("c.type = 0"),
            "learn" | "learning" | "relearn" => {
                String::from("c.type IN (1, 3)")
            }
            "review" => String::from("c.type IN (2, 3)"),
            "suspended" => String::from("c.queue = -1"),
            "buried" => String::from("c.queue IN (-2, -3)"),
            "mature" => String::from("(c.type = 2 AND c.ivl >= 21)"),
            "young" => String::from("(c.type = 2 AND c.ivl < 21)"),
            "leech" | "marked" => {
                let tag = value.to_ascii_lowercase();
                self.params.push(SqlValue::Text(like_pattern(&tag, true)));
                String::from("(' ' || n.tags || ' ') LIKE ? ESCAPE '\\'")
            }
            "due" => format!(
                "((c.queue IN (2, 3) AND c.due <= {}) OR \
                 (c.queue IN (1, 4) AND c.due <= {}))",
                self.today, self.learn_cutoff
            ),
            _ => {
                return Err(StoreError::InvalidData(format!(
                    "unsupported is: filter: {value}"
                )));
            }
        };
        Ok(condition)
    }

    fn field_condition(&mut self, key: &str, value: &str) -> Option<String> {
        let pattern = like_pattern(value, false);
        let matched = matching_fields(self.models, key);
        let mut branches = Vec::with_capacity(matched.len());
        for (model_id, index) in matched {
            self.needs_notes = true;
            self.params.push(SqlValue::Integer(model_id));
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
        match branches.len() {
            0 => None,
            1 => branches.pop(),
            _ => Some(format!("({})", branches.join(" OR "))),
        }
    }
}

fn matching_fields(models: &[NoteModel], key: &str) -> Vec<(Id, usize)> {
    models
        .iter()
        .flat_map(|model| {
            model
                .fields
                .iter()
                .enumerate()
                .filter(|(_, field)| wildcard_match(field, key))
                .map(move |(index, _)| (model.id, index))
        })
        .collect()
}

fn is_operand(token: &str, name: &str) -> bool {
    token
        .split_once(':')
        .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
}

pub fn needs_decks(tokens: &[(String, bool)], plain: PlainMatch) -> bool {
    plain_needs_names(plain, tokens) || has_operand(tokens, "deck")
}

pub fn needs_models(tokens: &[(String, bool)], plain: PlainMatch) -> bool {
    plain_needs_names(plain, tokens)
        || has_operand(tokens, "note")
        || has_field_term(tokens)
}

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

fn plain_needs_names(plain: PlainMatch, tokens: &[(String, bool)]) -> bool {
    plain == PlainMatch::Everywhere
        && tokens.iter().any(|(token, bare)| is_plain(token, *bare))
}

fn has_operand(tokens: &[(String, bool)], name: &str) -> bool {
    tokens
        .iter()
        .any(|(token, bare)| *bare && is_operand(token, name))
}
const fn is_plain(_token: &str, bare_colon: bool) -> bool {
    !bare_colon
}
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LexColon {
    #[default]
    Unseen,
    Bare,
    Quoted,
}

#[derive(Default)]
struct Lexer {
    tokens: Vec<Token>,
    current: String,
    literal: bool,
    colon: LexColon,
    quoted: bool,
    escaped: bool,
}

impl Lexer {
    fn step(&mut self, character: char, next: Option<char>) {
        if self.escaped {
            self.escaped_char(character);
            return;
        }
        if character == '\\' {
            self.escaped = true;
            return;
        }
        if character == '"' {
            self.quoted = !self.quoted;
            self.literal = true;
            return;
        }
        if !self.quoted {
            self.unquoted(character, next);
            return;
        }
        self.append(character);
    }

    fn escaped_char(&mut self, character: char) {
        if character == ':' && self.colon == LexColon::Unseen {
            self.colon = LexColon::Quoted;
        }
        self.current.push(character);
        self.literal = true;
        self.escaped = false;
    }

    fn unquoted(&mut self, character: char, next: Option<char>) {
        if character.is_whitespace() {
            self.flush();
            return;
        }
        if character == '(' {
            self.flush();
            self.tokens.push(Token::LParen);
            return;
        }
        if character == ')' {
            self.flush();
            self.tokens.push(Token::RParen);
            return;
        }
        let negates = next.is_some_and(|value| !value.is_whitespace());
        if character == '-'
            && self.current.is_empty()
            && !self.literal
            && negates
        {
            self.tokens.push(Token::Not);
            return;
        }
        self.append(character);
    }

    fn append(&mut self, character: char) {
        if character == ':' && self.colon == LexColon::Unseen {
            self.colon = self.colon_kind();
        }
        self.current.push(character);
    }

    const fn colon_kind(&self) -> LexColon {
        if self.quoted {
            LexColon::Quoted
        } else {
            LexColon::Bare
        }
    }

    fn flush(&mut self) {
        if self.current.is_empty() {
            self.literal = false;
            self.colon = LexColon::Unseen;
            return;
        }
        let term = mem::take(&mut self.current);
        let bare_colon = self.colon == LexColon::Bare;
        if !self.literal && term.eq_ignore_ascii_case("or") {
            self.tokens.push(Token::Or);
        } else {
            self.tokens.push(Token::Term(term, bare_colon));
        }
        self.literal = false;
        self.colon = LexColon::Unseen;
    }
}

pub fn lex(query: &str) -> Result<Vec<Token>, StoreError> {
    let mut lexer = Lexer::default();
    let mut chars = query.chars().peekable();
    while let Some(character) = chars.next() {
        lexer.step(character, chars.peek().copied());
    }
    if lexer.quoted {
        return Err(StoreError::InvalidData(
            "unterminated quote in search".into(),
        ));
    }
    if lexer.escaped {
        lexer.current.push('\\');
    }
    lexer.flush();
    Ok(lexer.tokens)
}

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
        let token = self
            .peek()
            .cloned()
            .ok_or_else(|| invalid("missing search term"))?;
        match token {
            Token::Not => {
                self.pos = self.pos.saturating_add(1);
                Ok(Expr::Not(Box::new(
                    self.parse_unary(depth.saturating_add(1))?,
                )))
            }
            Token::LParen => {
                self.pos = self.pos.saturating_add(1);
                self.parse_group(depth)
            }
            Token::Term(text, bare) => {
                self.pos = self.pos.saturating_add(1);
                Ok(Expr::Term(text, bare))
            }
            Token::RParen | Token::Or => Err(invalid("missing search term")),
        }
    }

    fn parse_group(&mut self, depth: usize) -> Result<Expr, StoreError> {
        let inner = self.parse_or(depth.saturating_add(1))?;
        if !matches!(self.peek(), Some(Token::RParen)) {
            return Err(invalid("unclosed group in search"));
        }
        self.pos = self.pos.saturating_add(1);
        Ok(inner)
    }
}

fn unwrap_single(nodes: Vec<Expr>, join: fn(Vec<Expr>) -> Expr) -> Expr {
    if let [only] = nodes.as_slice() {
        only.clone()
    } else {
        join(nodes)
    }
}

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

fn edited_condition(
    value: &str,
    next_day_at: i64,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let days = parse_days(value, "edited")?;
    params.push(SqlValue::Integer(day_cutoff_secs(next_day_at, days)));
    Ok("n.mod > ?".into())
}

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
#[derive(Clone, Copy)]
enum IdField {
    Card,
    Note,
}

impl IdField {
    const fn column(self) -> &'static str {
        match self {
            Self::Card => "c.id",
            Self::Note => "c.nid",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Card => "cid",
            Self::Note => "nid",
        }
    }
}

fn id_list_condition(
    field: IdField,
    value: &str,
    params: &mut Vec<SqlValue>,
) -> Result<String, StoreError> {
    let operand = field.label();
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
    Ok(id_condition(field.column(), &ids, params))
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: usize,
    pub offset: usize,
}

impl PageRequest {
    #[must_use]
    pub const fn new(limit: usize, offset: usize) -> Self {
        Self { limit, offset }
    }

    fn bounds(self) -> Result<(i64, i64), StoreError> {
        let limit = i64::try_from(self.limit)
            .map_err(|_| invalid("limit too large"))?;
        let offset = i64::try_from(self.offset)
            .map_err(|_| invalid("offset too large"))?;
        Ok((limit, offset))
    }
}

impl Collection {
    pub(crate) fn search_query_timed(
        &self,
        query: &str,
    ) -> Result<search::SearchQuery, StoreError> {
        self.search_query_timed_with(query, search::PlainMatch::Fields)
    }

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
        let (today, next_day_at, learn_cutoff, clock_at) =
            if search::needs_timing(&terms) {
                let now = anki::now_secs()?;
                let timing = self.timing(now)?;
                (
                    i64::from(timing.days_elapsed),
                    timing.next_day_at,
                    now.saturating_add(self.learn_ahead_secs()?),
                    Some(now),
                )
            } else {
                (0, 0, 0, None)
            };
        let clock = search::SearchClock {
            today,
            next_day_at,
            learn_cutoff,
        };
        let context = search::SearchContext {
            decks: &decks,
            models: &models,
            clock,
            plain,
        };
        let mut query = search::build(&expr, &context)?;
        query.clock_at = clock_at;
        Ok(query)
    }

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

    pub fn find_cards_page(
        &self,
        query: &str,
        page: PageRequest,
    ) -> Result<Vec<Id>, StoreError> {
        let (limit_value, offset_value) = page.bounds()?;
        let search = self.search_query_timed(query)?;
        let source = self.card_source(&search)?;
        let sql = format!(
            "SELECT c.id FROM {source} WHERE {} ORDER BY c.id LIMIT ? OFFSET ?",
            search.clause
        );
        let mut parameters = search.params;
        parameters.push(SqlValue::Integer(limit_value));
        parameters.push(SqlValue::Integer(offset_value));
        Query::new(&sql, params_from_iter(parameters))
            .fetch_all(&self.conn, |row| row.get(0))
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
        for query in ["alpha OR", "OR alpha", "(alpha", "alpha)", "()"] {
            assert!(parse_result(query).is_err(), "{query}");
        }
        assert_eq!(parsed("-"), term("-"), "a lone minus is plain text");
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
        let models = [model];
        let clock = super::SearchClock {
            today: 0,
            next_day_at: 0,
            learn_cutoff: 0,
        };
        let context = super::SearchContext {
            decks: &[],
            models: &models,
            clock,
            plain: super::PlainMatch::Fields,
        };
        let query = super::build(&expr, &context).expect("build");
        assert!(
            query.clause.len() < 1_500,
            "clause grows with the field index: {}",
            query.clause.len()
        );
    }
}
