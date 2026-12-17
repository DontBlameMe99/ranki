use fsrs::ItemState;
use fsrs::MemoryState;
use fsrs::NextStates;
use fsrs::current_retrievability;
use ranki_model::Card;
use ranki_model::CardType;
use ranki_model::Rating;
use serde_json::Value;
use std::ops::Range;
use std::str::from_utf8;

use crate::shared::RatingSlot;
use crate::shared::ReviewTime;
use crate::shared::positive_factor;
use ranki_model::num::f32_from_f64;
use ranki_model::num::f32_from_u32;
use ranki_model::num::i64_from_f64_integral;

use super::interval::clamp_desired_retention;
use super::interval::raw_interval_days_for_stability;
use super::params::D_MAX;
use super::params::D_MIN;
use super::params::DEFAULT_DECAY;
use super::params::FsrsParams;
use super::params::MAX_DECAY;
use super::params::MIN_DECAY;
use super::params::S_MAX;
use super::params::S_MIN;

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownKey {
    Stability,
    Difficulty,
    Decay,
    DesiredRetention,
    LastReview,
    Position,
}

impl KnownKey {
    const fn name(self) -> &'static str {
        match self {
            Self::Stability => "s",
            Self::Difficulty => "d",
            Self::Decay => "decay",
            Self::DesiredRetention => "dr",
            Self::LastReview => "lrt",
            Self::Position => "pos",
        }
    }

    const fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"s" => Some(Self::Stability),
            b"d" => Some(Self::Difficulty),
            b"decay" => Some(Self::Decay),
            b"dr" => Some(Self::DesiredRetention),
            b"lrt" => Some(Self::LastReview),
            b"pos" => Some(Self::Position),
            _ => None,
        }
    }
}

struct Scanned {
    spans: Vec<(KnownKey, Range<usize>)>,
    stability: Option<f64>,
    difficulty: Option<f64>,
    last_review: Option<i64>,
    retention: Option<f64>,
    decay: Option<f64>,
    has_position: bool,
    close_brace: usize,
    entries: usize,
}

pub(super) struct CardData<'a> {
    raw: &'a str,
    scanned: Option<Scanned>,
    pub(super) memory: Option<MemoryState>,
    last_review_secs: Option<i64>,
    position_insert: Option<i64>,
}

fn scanned_memory(found: &Scanned) -> Option<MemoryState> {
    let stability = found.stability.and_then(finite_f32)?;
    let difficulty = found.difficulty.and_then(finite_f32)?;
    if stability <= 0.0 || difficulty <= 0.0 {
        return None;
    }
    Some(MemoryState {
        stability: stability.clamp(S_MIN, S_MAX),
        difficulty: difficulty.clamp(D_MIN, D_MAX),
    })
}

impl<'a> CardData<'a> {
    pub(super) fn parse(data: &'a str) -> Self {
        let scanned = scan_object(data);
        let memory = scanned.as_ref().and_then(scanned_memory);
        // An lrt of 0 is the absence of a stamp, not a review at the epoch.
        let last_review_secs = scanned
            .as_ref()
            .and_then(|found| found.last_review)
            .filter(|secs| *secs > 0);
        Self {
            raw: data,
            scanned,
            memory,
            last_review_secs,
            position_insert: None,
        }
    }

    pub(super) fn with_original_position(
        mut self,
        card: &Card,
        filtered: bool,
    ) -> Self {
        let has_position = self
            .scanned
            .as_ref()
            .is_some_and(|found| found.has_position);
        if card.card_type != CardType::New || has_position {
            return self;
        }
        let gathered = filtered && card.original_due != 0;
        let due = if gathered {
            card.original_due
        } else {
            card.due
        };
        self.position_insert = Some(due.max(0));
        self
    }

    pub(super) const fn stored_last_review_secs(&self) -> Option<i64> {
        self.last_review_secs
    }

    pub(super) fn retention_stamp(&self) -> Option<f32> {
        self.scanned
            .as_ref()
            .and_then(|found| found.retention)
            .and_then(finite_f32)
            .map(clamp_desired_retention)
    }

    pub(super) fn decay_stamp(&self) -> Option<f32> {
        self.scanned
            .as_ref()
            .and_then(|found| found.decay)
            .and_then(finite_f32)
            .map(|decay| decay.clamp(MIN_DECAY, MAX_DECAY))
    }

    pub(super) fn matches_preset(&self, retention: f32, decay: f32) -> bool {
        let Some(found) = &self.scanned else {
            return false;
        };
        let (Some(stored_retention), Some(stored_decay)) =
            (found.retention, found.decay)
        else {
            return false;
        };
        let expected_retention =
            f64::from(rounded(clamp_desired_retention(retention), 100.0));
        let expected_decay =
            f64::from(rounded(positive_factor(decay, DEFAULT_DECAY), 1_000.0));
        (stored_retention - expected_retention).abs() < 1e-6
            && (stored_decay - expected_decay).abs() < 1e-6
    }
    pub(super) fn elapsed_days(&self, card: &Card, time: ReviewTime) -> u32 {
        let last = time
            .last_review_secs
            .or(self.last_review_secs)
            .unwrap_or(card.modified);
        time.timing.elapsed_days_since(last)
    }

    pub(super) fn render(
        &self,
        memory: MemoryState,
        write: MemoryWrite,
    ) -> String {
        FieldPatch::memory(memory, write)
            .with_position(self.position_insert)
            .apply(self.raw, self.scanned.as_ref())
    }
}

struct ObjectText {
    out: String,
    needs_comma: bool,
}

impl ObjectText {
    fn new(capacity: usize) -> Self {
        Self {
            out: String::with_capacity(capacity),
            needs_comma: false,
        }
    }

    fn push_raw(&mut self, raw: &str) {
        self.out.push_str(raw);
    }

    fn push_named(&mut self, name: &str, text: &str) {
        if self.needs_comma {
            self.out.push(',');
        }
        self.out.push('"');
        self.out.push_str(name);
        self.out.push_str("\":");
        self.out.push_str(text);
        self.needs_comma = true;
    }

    fn finish(self) -> String {
        self.out
    }
}

struct FieldPatch {
    replacements: Vec<(KnownKey, String)>,
    position_insert: Option<i64>,
}

impl FieldPatch {
    fn memory(memory: MemoryState, write: MemoryWrite) -> Self {
        let stability = rounded(memory.stability, 10_000.0);
        let difficulty = rounded(memory.difficulty, 1_000.0);
        let retention =
            rounded(clamp_desired_retention(write.desired_retention), 100.0);
        let rounded_decay =
            rounded(positive_factor(write.decay, DEFAULT_DECAY), 1_000.0);
        Self {
            replacements: vec![
                (KnownKey::Stability, json_number_text(stability, 4)),
                (KnownKey::Difficulty, json_number_text(difficulty, 3)),
                (KnownKey::DesiredRetention, json_number_text(retention, 2)),
                (KnownKey::Decay, json_number_text(rounded_decay, 3)),
                (KnownKey::LastReview, write.now_secs.to_string()),
            ],
            position_insert: None,
        }
    }

    fn decay(decay: f32) -> Self {
        let rounded_decay =
            rounded(positive_factor(decay, DEFAULT_DECAY), 1_000.0);
        Self {
            replacements: vec![(
                KnownKey::Decay,
                json_number_text(rounded_decay, 3),
            )],
            position_insert: None,
        }
    }

    const fn with_position(mut self, position: Option<i64>) -> Self {
        self.position_insert = position;
        self
    }

    fn apply(self, raw: &str, scanned: Option<&Scanned>) -> String {
        match scanned {
            Some(found) => self.splice(raw, found),
            None => self.fresh(raw),
        }
    }

    fn text(&self, key: KnownKey) -> Option<&str> {
        self.replacements
            .iter()
            .find(|(candidate, _)| *candidate == key)
            .map(|(_, text)| text.as_str())
    }

    fn splice(self, raw: &str, found: &Scanned) -> String {
        let mut writer =
            SpanRewriter::new(&self, raw, raw.len().saturating_add(64));
        for (key, span) in &found.spans {
            writer.replace(*key, span);
        }
        writer.finish(found)
    }

    fn fresh(self, raw: &str) -> String {
        const ORDER: [KnownKey; 6] = [
            KnownKey::Difficulty,
            KnownKey::Decay,
            KnownKey::DesiredRetention,
            KnownKey::LastReview,
            KnownKey::Position,
            KnownKey::Stability,
        ];
        let mut out = ObjectText::new(64);
        out.push_raw("{");
        if let Some(text) = raw_wrap_text(raw) {
            out.push_named("_rankiRaw", &text);
        }
        for (wanted, text) in ORDER.into_iter().filter_map(|wanted| {
            self.entry_text(wanted).map(|text| (wanted, text))
        }) {
            out.push_named(wanted.name(), &text);
        }
        out.push_raw("}");
        out.finish()
    }

    fn entry_text(&self, key: KnownKey) -> Option<String> {
        if key == KnownKey::Position {
            return self.position_insert.map(|pos| pos.to_string());
        }
        self.text(key).map(str::to_owned)
    }
}

struct SpanRewriter<'a> {
    patch: &'a FieldPatch,
    raw: &'a str,
    out: ObjectText,
    cursor: usize,
    present: Vec<KnownKey>,
}

impl<'a> SpanRewriter<'a> {
    fn new(patch: &'a FieldPatch, raw: &'a str, capacity: usize) -> Self {
        Self {
            patch,
            raw,
            out: ObjectText::new(capacity),
            cursor: 0,
            present: Vec::new(),
        }
    }

    fn replace(&mut self, key: KnownKey, span: &Range<usize>) {
        let Some(text) = self.patch.text(key) else {
            return;
        };
        self.out.push_raw(
            self.raw.get(self.cursor..span.start).unwrap_or_default(),
        );
        self.out.push_raw(text);
        self.cursor = span.end;
        self.present.push(key);
    }

    fn finish(mut self, found: &Scanned) -> String {
        self.out.push_raw(
            self.raw
                .get(self.cursor..found.close_brace)
                .unwrap_or_default(),
        );
        self.out.needs_comma = found.entries > 0;
        let present = &self.present;
        let replacements = &self.patch.replacements;
        for (key, text) in replacements
            .iter()
            .filter(|(key, _)| !present.contains(key))
        {
            self.out.push_named(key.name(), text);
        }
        if let Some(pos) = self.patch.position_insert
            && !found.has_position
        {
            self.out
                .push_named(KnownKey::Position.name(), &pos.to_string());
        }
        self.out
            .push_raw(self.raw.get(found.close_brace..).unwrap_or_default());
        self.out.finish()
    }
}

fn raw_wrap_text(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(_)) => None,
        Ok(value) => serde_json::to_string(&value).ok(),
        Err(_) => serde_json::to_string(&Value::String(raw.to_owned())).ok(),
    }
}

const fn scanned_number(value: &ParsedValue<'_>) -> Option<f64> {
    match value {
        ParsedValue::Number(number) | ParsedValue::Integer(_, number) => {
            Some(*number)
        }
        ParsedValue::Other => None,
    }
}

struct ParsedEntry<'a> {
    key: DecodedKey,
    value: ParsedValue<'a>,
    span: Range<usize>,
}

impl Scanned {
    fn record(&mut self, entry: ParsedEntry<'_>) {
        if !entry.key.fits {
            return;
        }
        let Some(known) = KnownKey::from_name(entry.key.as_slice()) else {
            return;
        };
        self.spans.push((known, entry.span));
        let value = &entry.value;
        match known {
            KnownKey::Stability => {
                self.stability = scanned_number(value);
            }
            KnownKey::Difficulty => {
                self.difficulty = scanned_number(value);
            }
            KnownKey::LastReview => {
                self.last_review = match value {
                    ParsedValue::Integer(text, _) => text.parse::<i64>().ok(),
                    ParsedValue::Number(_) | ParsedValue::Other => None,
                };
            }
            KnownKey::Position => self.has_position = true,
            KnownKey::DesiredRetention => {
                self.retention = scanned_number(value);
            }
            KnownKey::Decay => {
                self.decay = scanned_number(value);
            }
        }
    }
}

fn scan_object(raw: &str) -> Option<Scanned> {
    let mut scanner = Scanner {
        bytes: raw.as_bytes(),
        pos: 0,
    };
    scanner.skip_ws();
    if scanner.bump()? != b'{' {
        return None;
    }
    let mut found = Scanned {
        spans: Vec::new(),
        stability: None,
        difficulty: None,
        last_review: None,
        retention: None,
        decay: None,
        has_position: false,
        close_brace: 0,
        entries: 0,
    };
    scanner.skip_ws();
    if scanner.peek() == Some(b'}') {
        found.close_brace = scanner.pos;
        scanner.pos = scanner.pos.saturating_add(1);
        scanner.skip_ws();
        return if scanner.pos == scanner.bytes.len() {
            Some(found)
        } else {
            None
        };
    }
    loop {
        scanner.skip_ws();
        let key = scanner.parse_string()?;
        scanner.skip_ws();
        if scanner.bump()? != b':' {
            return None;
        }
        scanner.skip_ws();
        let start = scanner.pos;
        let value = scanner.parse_value(2)?;
        let end = scanner.pos;
        found.entries = found.entries.saturating_add(1);
        found.record(ParsedEntry {
            key,
            value,
            span: start..end,
        });
        scanner.skip_ws();
        match scanner.bump()? {
            b',' => {}
            b'}' => {
                found.close_brace = scanner.pos.saturating_sub(1);
                break;
            }
            _ => return None,
        }
    }
    scanner.skip_ws();
    if scanner.pos == scanner.bytes.len() {
        Some(found)
    } else {
        None
    }
}

enum ParsedValue<'a> {
    Number(f64),
    Integer(&'a str, f64),
    Other,
}

struct DecodedKey {
    bytes: [u8; 8],
    len: usize,
    fits: bool,
}

impl DecodedKey {
    const fn new() -> Self {
        Self {
            bytes: [0_u8; 8],
            len: 0,
            fits: true,
        }
    }

    fn as_slice(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    fn push_byte(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len = self.len.saturating_add(1);
        } else {
            self.fits = false;
        }
    }

    fn push_char(&mut self, ch: char) {
        let mut buf = [0_u8; 4];
        let text = ch.encode_utf8(&mut buf);
        for &part in text.as_bytes() {
            self.push_byte(part);
        }
    }
}

struct Scanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn parse_string(&mut self) -> Option<DecodedKey> {
        if self.bump()? != b'"' {
            return None;
        }
        let mut decoded = DecodedKey::new();
        while self.parse_string_step(&mut decoded)? {}
        Some(decoded)
    }

    fn parse_string_step(&mut self, decoded: &mut DecodedKey) -> Option<bool> {
        let byte = self.bump()?;
        match byte {
            b'"' => Some(false),
            b'\\' => {
                let ch = self.parse_escape()?;
                decoded.push_char(ch);
                Some(true)
            }
            0x00..=0x1F => None,
            _ => {
                decoded.push_byte(byte);
                Some(true)
            }
        }
    }

    fn parse_escape(&mut self) -> Option<char> {
        let escaped = self.bump()?;
        match escaped {
            b'"' => Some('"'),
            b'\\' => Some('\\'),
            b'/' => Some('/'),
            b'b' => Some('\u{0008}'),
            b'f' => Some('\u{000C}'),
            b'n' => Some('\n'),
            b'r' => Some('\r'),
            b't' => Some('\t'),
            b'u' => self.parse_unicode_escape(),
            _ => None,
        }
    }

    fn parse_unicode_escape(&mut self) -> Option<char> {
        let first = self.parse_hex4()?;
        if (0xD800..0xDC00).contains(&first) {
            return self.parse_surrogate_pair(first);
        }
        if (0xDC00..0xE000).contains(&first) {
            return None;
        }
        char::from_u32(u32::from(first))
    }

    fn parse_surrogate_pair(&mut self, first: u16) -> Option<char> {
        if self.bump()? != b'\\' || self.bump()? != b'u' {
            return None;
        }
        let second = self.parse_hex4()?;
        if !(0xDC00..0xE000).contains(&second) {
            return None;
        }
        let combined = 0x1_0000_u32
            .wrapping_add(
                u32::from(first).wrapping_sub(0xD800).wrapping_shl(10),
            )
            .wrapping_add(u32::from(second).wrapping_sub(0xDC00));
        char::from_u32(combined)
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let mut value = 0_u16;
        for _ in 0..4 {
            let byte = self.bump()?;
            let digit = match byte {
                b'0'..=b'9' => byte.wrapping_sub(b'0'),
                b'a'..=b'f' => byte.wrapping_sub(b'a').wrapping_add(10),
                b'A'..=b'F' => byte.wrapping_sub(b'A').wrapping_add(10),
                _ => return None,
            };
            value = value.wrapping_shl(4) | u16::from(digit);
        }
        Some(value)
    }

    fn parse_value(&mut self, depth: usize) -> Option<ParsedValue<'a>> {
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(ParsedValue::Other)
            }
            b'{' => self.parse_object(depth),
            b'[' => self.parse_array(depth),
            b't' => {
                self.parse_literal(b"true")?;
                Some(ParsedValue::Other)
            }
            b'f' => {
                self.parse_literal(b"false")?;
                Some(ParsedValue::Other)
            }
            b'n' => {
                self.parse_literal(b"null")?;
                Some(ParsedValue::Other)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<ParsedValue<'a>> {
        if depth > 127 {
            return None;
        }
        self.bump()?;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.bump()?;
            return Some(ParsedValue::Other);
        }
        while self.parse_object_entry(depth)? {}
        Some(ParsedValue::Other)
    }

    fn parse_object_entry(&mut self, depth: usize) -> Option<bool> {
        self.skip_ws();
        self.parse_string()?;
        self.skip_ws();
        if self.bump()? != b':' {
            return None;
        }
        self.skip_ws();
        self.parse_value(depth.saturating_add(1))?;
        self.skip_ws();
        match self.bump()? {
            b',' => Some(true),
            b'}' => Some(false),
            _ => None,
        }
    }

    fn parse_array(&mut self, depth: usize) -> Option<ParsedValue<'a>> {
        if depth > 127 {
            return None;
        }
        self.bump()?;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.bump()?;
            return Some(ParsedValue::Other);
        }
        while self.parse_array_item(depth)? {}
        Some(ParsedValue::Other)
    }

    fn parse_array_item(&mut self, depth: usize) -> Option<bool> {
        self.skip_ws();
        self.parse_value(depth.saturating_add(1))?;
        self.skip_ws();
        match self.bump()? {
            b',' => Some(true),
            b']' => Some(false),
            _ => None,
        }
    }

    fn parse_literal(&mut self, word: &[u8]) -> Option<()> {
        word.iter()
            .copied()
            .all(|expected| self.bump() == Some(expected))
            .then_some(())
    }

    fn skip_digits(&mut self) {
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn parse_fraction(&mut self) -> Option<()> {
        self.pos = self.pos.saturating_add(1);
        if !matches!(self.peek(), Some(b'0'..=b'9')) {
            return None;
        }
        self.skip_digits();
        Some(())
    }

    fn parse_exponent(&mut self) -> Option<()> {
        self.pos = self.pos.saturating_add(1);
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos = self.pos.saturating_add(1);
        }
        if !matches!(self.peek(), Some(b'0'..=b'9')) {
            return None;
        }
        self.skip_digits();
        Some(())
    }

    fn parse_number(&mut self) -> Option<ParsedValue<'a>> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos = self.pos.saturating_add(1);
        }
        match self.peek()? {
            b'0' => {
                self.pos = self.pos.saturating_add(1);
            }
            b'1'..=b'9' => self.skip_digits(),
            _ => return None,
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.parse_fraction()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.parse_exponent()?;
        }
        let token_bytes = self.bytes.get(start..self.pos)?;
        let text = from_utf8(token_bytes).ok()?;
        // Validate with serde_json: the two parsers disagree on overflow
        // boundaries, and the scan must match the fallback parser. Short
        // integers (under 10^15) convert with std parse instead.
        if integer
            && text.len() <= 15
            && let Ok(number) = text.parse::<f64>()
        {
            return Some(ParsedValue::Integer(text, number));
        }
        let number = serde_json::from_str::<f64>(text).ok()?;
        if !number.is_finite() {
            return None;
        }
        Some(if integer {
            ParsedValue::Integer(text, number)
        } else {
            ParsedValue::Number(number)
        })
    }
}

pub(super) const fn zero_state() -> ItemState {
    ItemState {
        memory: MemoryState {
            stability: 0.0,
            difficulty: 0.0,
        },
        interval: 0.0,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ReviewHistory {
    pub(super) memory: Option<MemoryState>,
    pub(super) elapsed_days: u32,
}

impl ReviewHistory {
    #[must_use]
    pub const fn new(memory: Option<MemoryState>, elapsed_days: u32) -> Self {
        Self {
            memory,
            elapsed_days,
        }
    }
}

pub struct ReviewModel<'a> {
    params: &'a FsrsParams,
    desired_retention: f32,
}

impl<'a> ReviewModel<'a> {
    #[must_use]
    pub const fn new(params: &'a FsrsParams, desired_retention: f32) -> Self {
        Self {
            params,
            desired_retention: clamp_desired_retention(desired_retention),
        }
    }

    fn retention_term(&self) -> f32 {
        self.desired_retention.powf(1.0 / self.params.neg_decay()) - 1.0
    }

    fn initial_step(&self, slot: RatingSlot) -> MemoryState {
        MemoryState {
            stability: self.params.weight(slot.index()).clamp(S_MIN, S_MAX),
            difficulty: self.params.init_difficulty(slot).clamp(D_MIN, D_MAX),
        }
    }

    fn forgetting_curve(&self, days: u32, stability: f32) -> f32 {
        let elapsed = f32_from_u32(days);
        (elapsed / stability * self.params.forgetting_factor() + 1.0)
            .powf(self.params.neg_decay())
    }

    #[must_use]
    pub fn next_states(
        &self,
        history: ReviewHistory,
        count: usize,
    ) -> [ItemState; 4] {
        let bounded = count.clamp(1, 4);
        self.branched_states(history, bounded)
            .unwrap_or_else(|| self.crate_states(history, bounded))
    }

    #[must_use]
    pub fn next_state(
        &self,
        history: ReviewHistory,
        slot: RatingSlot,
    ) -> ItemState {
        let memory = memory_after(history, self, slot);
        if memory.stability.is_finite() && memory.difficulty.is_finite() {
            ItemState {
                memory,
                interval: memory.stability / self.params.forgetting_factor()
                    * self.retention_term(),
            }
        } else {
            self.crate_states(history, 4)
                .get(slot.index())
                .cloned()
                .unwrap_or_else(zero_state)
        }
    }

    // Same operand order as the crate formulas, for bit-identical results. A
    // non-finite result falls back to the crate pass.
    fn branched_states(
        &self,
        history: ReviewHistory,
        count: usize,
    ) -> Option<[ItemState; 4]> {
        let mut states =
            [zero_state(), zero_state(), zero_state(), zero_state()];
        for (state, slot) in states
            .iter_mut()
            .zip(RatingSlot::ALL.iter().copied().take(count))
        {
            *state = self.branched_state(history, slot)?;
        }
        Some(states)
    }

    fn branched_state(
        &self,
        history: ReviewHistory,
        slot: RatingSlot,
    ) -> Option<ItemState> {
        let memory = memory_after(history, self, slot);
        if !memory.stability.is_finite() || !memory.difficulty.is_finite() {
            return None;
        }
        let interval = memory.stability / self.params.forgetting_factor()
            * self.retention_term();
        Some(ItemState { memory, interval })
    }

    fn crate_states(
        &self,
        history: ReviewHistory,
        count: usize,
    ) -> [ItemState; 4] {
        let states = self
            .params
            .model()
            .next_states(
                history.memory,
                self.desired_retention,
                history.elapsed_days,
            )
            .unwrap_or_else(|_| {
                let memory = history.memory.unwrap_or(MemoryState {
                    stability: S_MIN,
                    difficulty: D_MIN,
                });
                let state = ItemState {
                    memory,
                    interval: raw_interval_days_for_stability(
                        memory.stability,
                        self.desired_retention,
                        self.params.decay(),
                    ),
                };
                NextStates {
                    again: state.clone(),
                    hard: state.clone(),
                    good: state.clone(),
                    easy: state,
                }
            });
        let all = [states.again, states.hard, states.good, states.easy];
        let mut kept = [zero_state(), zero_state(), zero_state(), zero_state()];
        for (slot, state) in kept.iter_mut().zip(all).take(count) {
            *slot = state;
        }
        kept
    }

    #[must_use]
    pub fn initial_memory(&self, rating: Rating) -> MemoryState {
        self.initial_step(RatingSlot::from_rating(rating))
    }

    #[must_use]
    pub fn update_memory(
        &self,
        history: ReviewHistory,
        rating: Rating,
    ) -> MemoryState {
        memory_after(history, self, RatingSlot::from_rating(rating))
    }

    #[must_use]
    pub fn retention(&self, stability: f32, days: u32) -> f32 {
        if !stability.is_finite() || stability <= 0.0 {
            return 1.0;
        }
        let state = MemoryState {
            stability,
            difficulty: D_MIN,
        };
        let decay = positive_factor(self.params.decay(), DEFAULT_DECAY);
        current_retrievability(state, f32_from_u32(days), decay)
    }
}

fn memory_after(
    history: ReviewHistory,
    model: &ReviewModel<'_>,
    slot: RatingSlot,
) -> MemoryState {
    let Some(current) = history.memory else {
        return model.initial_step(slot);
    };
    let params = model.params;
    let elapsed = history.elapsed_days;
    let retrievability = if elapsed == 0 {
        0.0
    } else {
        let stability = current.stability.clamp(S_MIN, S_MAX);
        model.forgetting_curve(elapsed, stability)
    };
    let last_s = current.stability.clamp(S_MIN, S_MAX);
    let last_d = current.difficulty.clamp(D_MIN, D_MAX);
    let new_s = if elapsed == 0 {
        let sinc =
            params.short_term_exp(slot) * last_s.powf(-params.weight(19));
        last_s
            * if slot == RatingSlot::AGAIN {
                sinc
            } else {
                sinc.max(1.0)
            }
    } else if slot == RatingSlot::AGAIN {
        let new_s = params.weight(11)
            * last_d.powf(-params.weight(12))
            * ((last_s + 1.0).powf(params.weight(13)) - 1.0)
            * ((1.0 - retrievability) * params.weight(14)).exp();
        new_s.min(last_s / params.failure_min_exp())
    } else {
        let hard_penalty = if slot == RatingSlot::HARD {
            params.weight(15)
        } else {
            1.0
        };
        let easy_bonus = if slot == RatingSlot::EASY {
            params.weight(16)
        } else {
            1.0
        };
        last_s
            * (params.exp_w8()
                * (11.0 - last_d)
                * last_s.powf(-params.weight(9))
                * (((1.0 - retrievability) * params.weight(10)).exp() - 1.0)
                * hard_penalty
                * easy_bonus
                + 1.0)
    };
    let delta_d = -params.weight(6) * (slot.rating_value() - 3.0);
    let damped = last_d + (10.0 - last_d) * delta_d / 9.0;
    let new_d = (params.weight(7)
        * (params.init_difficulty(RatingSlot::EASY) - damped)
        + damped)
        .clamp(D_MIN, D_MAX);
    MemoryState {
        stability: new_s.clamp(S_MIN, S_MAX),
        difficulty: new_d,
    }
}

pub(super) fn retention_with_decay(
    stability: f32,
    decay: f32,
    secs: u32,
) -> f32 {
    if !stability.is_finite() || stability <= 0.0 {
        return 1.0;
    }
    let state = MemoryState {
        stability,
        difficulty: D_MIN,
    };
    let bounded_decay = positive_factor(decay, DEFAULT_DECAY);
    current_retrievability(state, f32_from_u32(secs) / 86_400.0, bounded_decay)
}

fn finite_f32(value: f64) -> Option<f32> {
    if value.is_finite() && f32_from_f64(value).is_finite() {
        Some(f32_from_f64(value))
    } else {
        None
    }
}

fn json_number(value: f32, decimals: usize) -> Value {
    // An f32 times this scale fits in 53 bits, so the f64 count is exact and dividing back rounds ties to even, like formatting.
    let scale = match decimals {
        2 => 100.0,
        3 => 1_000.0,
        _ => 10_000.0,
    };
    let units = (f64::from(value) * scale).round_ties_even();
    serde_json::Number::from_f64(units / scale)
        .map_or(Value::Null, Value::Number)
}

/// The text `json_number(value, decimals).to_string()` produces, built
/// straight from the integer unit count instead of a `serde_json`
/// Number round trip. The shortest decimal for a units/scale value is
/// the exact decimal with trailing zeros trimmed, keeping one
/// fractional digit. Anything outside the bounded range this is used
/// for (negative, non-finite, huge) keeps the serde path.
fn json_number_text(value: f32, decimals: usize) -> String {
    let (scale_f, scale, digits): (f64, i64, usize) = match decimals {
        2 => (100.0, 100, 2),
        3 => (1_000.0, 1_000, 3),
        _ => (10_000.0, 10_000, 4),
    };
    let units_f = (f64::from(value) * scale_f).round_ties_even();
    if value.is_sign_negative()
        || !value.is_finite()
        || units_f > 900_000_000_000_000.0
    {
        return json_number(value, decimals).to_string();
    }
    let Some(units) = i64_from_f64_integral(units_f) else {
        return json_number(value, decimals).to_string();
    };
    let whole = units.div_euclid(scale);
    let mut fraction =
        format!("{:0width$}", units.rem_euclid(scale), width = digits);
    while fraction.len() > 1 && fraction.ends_with('0') {
        fraction.pop();
    }
    format!("{whole}.{fraction}")
}

fn rounded(value: f32, factor: f32) -> f32 {
    (value * factor).round() / factor
}

#[derive(Clone, Copy)]
pub(super) struct MemoryWrite {
    pub(super) desired_retention: f32,
    pub(super) decay: f32,
    pub(super) now_secs: i64,
}

pub(super) fn write_decay(data: &str, decay: f32) -> String {
    let scanned = scan_object(data);
    FieldPatch::decay(decay).apply(data, scanned.as_ref())
}
