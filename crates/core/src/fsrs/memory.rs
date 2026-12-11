//! FSRS memory state: stability and difficulty, and the `cards.data` JSON
//! that carries them.

use fsrs::ItemState;
use fsrs::MemoryState;
use fsrs::NextStates;
use fsrs::current_retrievability;
use ranki_model::Card;
use ranki_model::CardType;
use ranki_model::Rating;
use ranki_model::Timing;
use serde_json::Value;
use std::ops::Range;
use std::str::from_utf8;

use crate::shared::as_f32_u32;
use crate::shared::f32_from_f64;
use crate::shared::positive_factor;

use super::interval::clamp_desired_retention;
use super::interval::raw_interval_days_for_stability;
use super::params::D_MAX;
use super::params::D_MIN;
use super::params::DEFAULT_DECAY;
use super::params::DEFAULT_DESIRED_RETENTION;
use super::params::FsrsParams;
use super::params::S_MAX;
use super::params::S_MIN;

/// One top-level `cards.data` entry the scheduler reads or rewrites.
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

/// What a scan of one `cards.data` object found: the byte spans of the
/// known entries, the extracted `s`, `d` and `lrt` values (last
/// duplicate wins, like a JSON map), and where the object closes.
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

/// The clamped memory state a scan found, when both fields are usable.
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

    /// Records the new-queue position the first time a new card leaves it.
    ///
    /// The position is the card's due, unless the card sits in a filtered
    /// deck: there Anki gathered it with a negative due and kept its real
    /// position in `original_due`. Both are clamped at zero, and the
    /// position is kept afterwards.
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

    /// Stored desired retention stamp, when present and finite.
    pub(super) fn retention_stamp(&self) -> Option<f32> {
        self.scanned
            .as_ref()
            .and_then(|found| found.retention)
            .and_then(finite_f32)
    }

    /// Stored decay stamp, when present and finite.
    pub(super) fn decay_stamp(&self) -> Option<f32> {
        self.scanned
            .as_ref()
            .and_then(|found| found.decay)
            .and_then(finite_f32)
    }

    /// True when stored retention and decay already match a preset.
    /// Rescheduling rewrites both stamps, so a repeat pass at
    /// unchanged preset values finds this and leaves the card alone.
    /// Cards written before these stamps existed simply run once and
    /// gain them.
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
    #[expect(
        clippy::too_many_arguments,
        reason = "the card, the caller's stamp and the day boundary are the inputs"
    )]
    pub(super) fn elapsed_days(
        &self,
        card: &Card,
        last_review_secs: Option<i64>,
        timing: Timing,
    ) -> u32 {
        // The caller's explicit last review time wins over the stored stamp.
        let last = last_review_secs
            .or(self.last_review_secs)
            .unwrap_or(card.modified);
        timing.elapsed_days_since(last)
    }

    /// The persisted `cards.data` after `memory` is answered: known values
    /// rewritten in place, unknown entries kept byte for byte. An empty
    /// or unreadable original becomes a fresh object in sorted key
    /// order, the shape a map round trip produced.
    #[expect(
        clippy::excessive_nesting,
        reason = "the fresh-object fallback nests inside the scanned branch"
    )]
    pub(super) fn render(
        &self,
        memory: MemoryState,
        write: MemoryWrite,
    ) -> String {
        let stability = rounded(memory.stability, 10_000.0);
        let difficulty = rounded(memory.difficulty, 1_000.0);
        let retention =
            rounded(clamp_desired_retention(write.desired_retention), 100.0);
        let rounded_decay =
            rounded(positive_factor(write.decay, DEFAULT_DECAY), 1_000.0);
        let replacements: [(KnownKey, String); 5] = [
            (KnownKey::Stability, json_number(stability, 4).to_string()),
            (KnownKey::Difficulty, json_number(difficulty, 3).to_string()),
            (
                KnownKey::DesiredRetention,
                json_number(retention, 2).to_string(),
            ),
            (KnownKey::Decay, json_number(rounded_decay, 3).to_string()),
            (KnownKey::LastReview, write.now_secs.to_string()),
        ];
        if let Some(found) = &self.scanned {
            splice(self.raw, found, &replacements, self.position_insert)
        } else {
            let mut pairs: Vec<(KnownKey, String)> =
                replacements.into_iter().collect();
            if let Some(pos) = self.position_insert {
                pairs.push((KnownKey::Position, pos.to_string()));
            }
            fresh_object(&pairs, raw_wrap_text(self.raw))
        }
    }
}

/// Rewrites the spans of the replaced keys in `raw`, keeps everything
/// else byte for byte, and appends the missing keys before the closing
/// brace.
#[expect(
    clippy::too_many_arguments,
    reason = "one pass rewrites spans, then appends what is missing"
)]
fn splice(
    raw: &str,
    found: &Scanned,
    replacements: &[(KnownKey, String)],
    position_insert: Option<i64>,
) -> String {
    let mut out = String::with_capacity(raw.len().saturating_add(64));
    let mut cursor = 0_usize;
    let mut present: Vec<KnownKey> = Vec::new();
    for (key, span) in &found.spans {
        let Some(text) = replacements
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, text)| text)
        else {
            continue;
        };
        out.push_str(raw.get(cursor..span.start).unwrap_or_default());
        out.push_str(text);
        cursor = span.end;
        present.push(*key);
    }
    out.push_str(raw.get(cursor..found.close_brace).unwrap_or_default());
    let mut needs_comma = found.entries > 0;
    let append =
        |out: &mut String, key: KnownKey, text: &str, needs: &mut bool| {
            if *needs {
                out.push(',');
            }
            out.push('"');
            out.push_str(key.name());
            out.push_str("\":");
            out.push_str(text);
            *needs = true;
        };
    for (key, text) in replacements {
        if !present.contains(key) {
            append(&mut out, *key, text, &mut needs_comma);
        }
    }
    if let Some(pos) = position_insert
        && !found.has_position
    {
        append(
            &mut out,
            KnownKey::Position,
            &pos.to_string(),
            &mut needs_comma,
        );
    }
    out.push_str(raw.get(found.close_brace..).unwrap_or_default());
    out
}

/// A fresh object holding `pairs` in sorted key order. A wrapped
/// non-object payload rides first under `_rankiRaw`, where sorted
/// order puts it.
fn fresh_object(
    pairs: &[(KnownKey, String)],
    raw_wrap: Option<String>,
) -> String {
    const ORDER: [KnownKey; 6] = [
        KnownKey::Difficulty,
        KnownKey::Decay,
        KnownKey::DesiredRetention,
        KnownKey::LastReview,
        KnownKey::Position,
        KnownKey::Stability,
    ];
    let mut out = String::from("{");
    let mut needs_comma = false;
    if let Some(text) = raw_wrap {
        out.push_str("\"_rankiRaw\":");
        out.push_str(&text);
        needs_comma = true;
    }
    for wanted in ORDER {
        let Some((_, text)) = pairs.iter().find(|(key, _)| *key == wanted)
        else {
            continue;
        };
        if needs_comma {
            out.push(',');
        }
        out.push('"');
        out.push_str(wanted.name());
        out.push_str("\":");
        out.push_str(text);
        needs_comma = true;
    }
    out.push('}');
    out
}

/// The `_rankiRaw` payload for a stored value the scanner cannot read
/// as an object: the value itself when it parses as JSON, the raw
/// string when it does not. Empty data and (valid) objects get no
/// wrap. The wrapped form scans back as an ordinary object, so a
/// second write never wraps twice.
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

/// A strict JSON object scan over `cards.data`. Returns `None` for
/// anything that is not a well-formed object: the caller then reads no
/// memory state and rewrites from scratch, the same outcome a failed
/// map parse gave.
/// The `f64` a scanned number token stood for. Decimal tokens parse
/// through `serde_json` so the result is bit-identical to the map
/// parser this replaced; integer tokens convert exactly as before.
fn scanned_number(value: &ParsedValue<'_>) -> Option<f64> {
    match value {
        ParsedValue::Number(token) => serde_json::from_str::<f64>(token)
            .ok()
            .filter(|number| number.is_finite()),
        ParsedValue::Integer(text) => text.parse::<f64>().ok(),
        ParsedValue::Other => None,
    }
}

impl Scanned {
    /// Records one scanned entry. Unknown keys and keys that overflowed
    /// the decode buffer leave no trace beyond the entry count.
    #[expect(
        clippy::too_many_arguments,
        reason = "one entry records its key, value and span"
    )]
    fn record(
        &mut self,
        decoded: &DecodedKey,
        value: &ParsedValue<'_>,
        span: Range<usize>,
    ) {
        if !decoded.fits {
            return;
        }
        let Some(known) = KnownKey::from_name(decoded.as_slice()) else {
            return;
        };
        self.spans.push((known, span));
        match known {
            KnownKey::Stability => {
                self.stability = scanned_number(value);
            }
            KnownKey::Difficulty => {
                self.difficulty = scanned_number(value);
            }
            KnownKey::LastReview => {
                self.last_review = match value {
                    ParsedValue::Integer(text) => text.parse::<i64>().ok(),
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
        found.record(&key, &value, start..end);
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
    Number(&'a str),
    Integer(&'a str),
    Other,
}

/// A decoded object key that fit the small buffer. Longer keys are
/// discarded by the scanner; no known key is longer than five bytes.
struct DecodedKey {
    bytes: [u8; 8],
    len: usize,
    fits: bool,
}

impl DecodedKey {
    fn as_slice(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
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

    /// Parses a string at the cursor. Returns the decoded bytes while
    /// they fit the small buffer known keys need; longer keys come back
    /// as `None` (still consumed, never a known key).
    #[expect(
        clippy::excessive_nesting,
        reason = "string scanning branches on each byte kind"
    )]
    fn parse_string(&mut self) -> Option<DecodedKey> {
        if self.bump()? != b'"' {
            return None;
        }
        let mut decoded = [0_u8; 8];
        let mut len = 0_usize;
        let mut fits = true;
        loop {
            let byte = self.bump()?;
            match byte {
                b'"' => {
                    return Some(DecodedKey {
                        bytes: decoded,
                        len,
                        fits,
                    });
                }
                b'\\' => {
                    let escaped = self.bump()?;
                    let ch = match escaped {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{0008}',
                        b'f' => '\u{000C}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.parse_unicode_escape()?,
                        _ => return None,
                    };
                    let mut buf = [0_u8; 4];
                    let text = ch.encode_utf8(&mut buf);
                    for &part in text.as_bytes() {
                        if len < decoded.len() {
                            if let Some(slot) = decoded.get_mut(len) {
                                *slot = part;
                            }
                            len = len.saturating_add(1);
                        } else {
                            fits = false;
                        }
                    }
                }
                0x00..=0x1F => return None,
                _ => {
                    if len < decoded.len() {
                        if let Some(slot) = decoded.get_mut(len) {
                            *slot = byte;
                        }
                        len = len.saturating_add(1);
                    } else {
                        fits = false;
                    }
                }
            }
        }
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "surrogate pairs nest the second escape inside the first"
    )]
    fn parse_unicode_escape(&mut self) -> Option<char> {
        let first = self.parse_hex4()?;
        if (0xD800..0xDC00).contains(&first) {
            if self.bump()? != b'\\' || self.bump()? != b'u' {
                return None;
            }
            let second = self.parse_hex4()?;
            if !(0xDC00..0xE000).contains(&second) {
                return None;
            }
            // Both halves are range-checked above, so the wrapping
            // arithmetic never actually wraps.
            let combined = 0x1_0000_u32
                .wrapping_add(
                    u32::from(first).wrapping_sub(0xD800).wrapping_shl(10),
                )
                .wrapping_add(u32::from(second).wrapping_sub(0xDC00));
            char::from_u32(combined)
        } else if (0xDC00..0xE000).contains(&first) {
            None
        } else {
            char::from_u32(u32::from(first))
        }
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

    #[expect(
        clippy::excessive_nesting,
        reason = "recursive descent over nested JSON values"
    )]
    fn parse_value(&mut self, depth: usize) -> Option<ParsedValue<'a>> {
        // Only containers count against the limit (the root object is
        // depth 1, member values start at 2), matching the acceptance
        // boundary of the map parser this replaced. Scalars at the
        // deepest legal container still parse.
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(ParsedValue::Other)
            }
            b'{' => {
                if depth > 127 {
                    return None;
                }
                self.bump()?;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.bump()?;
                    return Some(ParsedValue::Other);
                }
                loop {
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
                        b',' => {}
                        b'}' => break,
                        _ => return None,
                    }
                }
                Some(ParsedValue::Other)
            }
            b'[' => {
                if depth > 127 {
                    return None;
                }
                self.bump()?;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.bump()?;
                    return Some(ParsedValue::Other);
                }
                loop {
                    self.skip_ws();
                    self.parse_value(depth.saturating_add(1))?;
                    self.skip_ws();
                    match self.bump()? {
                        b',' => {}
                        b']' => break,
                        _ => return None,
                    }
                }
                Some(ParsedValue::Other)
            }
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

    #[expect(
        clippy::excessive_nesting,
        reason = "each expected byte is checked inside the literal loop"
    )]
    fn parse_literal(&mut self, word: &[u8]) -> Option<()> {
        for &expected in word {
            if self.bump()? != expected {
                return None;
            }
        }
        Some(())
    }

    /// A JSON number token with the JSON grammar (no leading zeros, no
    /// bare fraction or exponent). Integer tokens also return their
    /// text so `lrt` can keep serde's integer-only reading.
    #[expect(
        clippy::excessive_nesting,
        reason = "the number grammar walks sign, digits, fraction and exponent"
    )]
    fn parse_number(&mut self) -> Option<ParsedValue<'a>> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos = self.pos.saturating_add(1);
        }
        match self.peek()? {
            b'0' => {
                self.pos = self.pos.saturating_add(1);
            }
            b'1'..=b'9' => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos = self.pos.saturating_add(1);
                }
            }
            _ => return None,
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.pos = self.pos.saturating_add(1);
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos = self.pos.saturating_add(1);
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.pos = self.pos.saturating_add(1);
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos = self.pos.saturating_add(1);
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos = self.pos.saturating_add(1);
            }
        }
        let token_bytes = self.bytes.get(start..self.pos)?;
        let text = from_utf8(token_bytes).ok()?;
        // Validate acceptance with serde_json, the parser the old map
        // path and the fallback wrap both use: the two parsers disagree
        // on overflow boundaries, and the scan must not reject (or
        // accept) objects the fallback treats the other way.
        let number = serde_json::from_str::<f64>(text).ok()?;
        if !number.is_finite() {
            return None;
        }
        Some(if integer {
            ParsedValue::Integer(text)
        } else {
            ParsedValue::Number(text)
        })
    }
}

/// Memory state and raw interval for each rating, from one model pass.
///
/// `current` is `None` for a card's first review. The crate computes all
/// four ratings through the same step, which evaluates every stability
/// branch and the forgetting curve per rating. The branched step below
/// reproduces the crate formulas with the same operand order, computes
/// retrievability once (it depends on stability, elapsed days and decay
/// only), and takes only the branch the rating selects. A non-finite
/// result falls back to the crate pass, whose results the hand-written
/// fallback then covers. The error arm cannot fire for the same reasons
/// the crate path documented: the model clamps stability and difficulty
/// into their ranges and only rejects non-finite state, which the
/// constructors and `read_memory` have already ruled out.
#[expect(
    clippy::too_many_arguments,
    reason = "a model pass needs the model, state, retention and elapsed days"
)]
pub(super) fn next_states(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
) -> [ItemState; 4] {
    next_states_upto(params, current, desired_retention, days, 4)
}

/// The first `count` rating states, in rating order. Slots past `count`
/// keep a zero state. Review scheduling needs the ratings up to the
/// answered one because each button minimum builds on the previous
/// interval, so `count` is the answered rating's position there.
#[expect(
    clippy::too_many_arguments,
    reason = "a model pass needs the model, state, retention and elapsed days"
)]
pub(super) fn next_states_upto(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
    count: usize,
) -> [ItemState; 4] {
    branched_states(params, current, desired_retention, days, count.clamp(1, 4))
        .unwrap_or_else(|| {
            crate_states(
                params,
                current,
                desired_retention,
                days,
                count.clamp(1, 4),
            )
        })
}

/// One rating's state and interval. A learning card's buttons do not
/// depend on each other, so grading one rating needs only its own slot.
#[expect(
    clippy::too_many_arguments,
    reason = "one step needs the model, state, retention, elapsed days and rating"
)]
pub(super) fn next_state_one(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
    rating_index: usize,
) -> ItemState {
    let retention = clamp_desired_retention(desired_retention);
    let retention_term = retention.powf(1.0 / params.neg_decay()) - 1.0;
    let memory = current.map_or_else(
        || initial_step(params, rating_index),
        |memory| {
            let retrievability = if days == 0 {
                0.0
            } else {
                let stability = memory.stability.clamp(S_MIN, S_MAX);
                forgetting_curve(params, days, stability)
            };
            stepped_memory(params, memory, days, rating_index, retrievability)
        },
    );
    if memory.stability.is_finite() && memory.difficulty.is_finite() {
        ItemState {
            memory,
            interval: memory.stability / params.forgetting_factor()
                * retention_term,
        }
    } else {
        crate_states(params, current, desired_retention, days, 4)
            .get(rating_index)
            .cloned()
            .unwrap_or_else(zero_state)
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

#[expect(
    clippy::too_many_arguments,
    reason = "a model pass needs the model, state, retention and elapsed days"
)]
fn branched_states(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
    count: usize,
) -> Option<[ItemState; 4]> {
    let retention = clamp_desired_retention(desired_retention);
    let retention_term = retention.powf(1.0 / params.neg_decay()) - 1.0;
    let retrievability = current.filter(|_| days != 0).map_or_else(
        || 0.0,
        |memory| {
            let stability = memory.stability.clamp(S_MIN, S_MAX);
            forgetting_curve(params, days, stability)
        },
    );
    let mut states = [zero_state(), zero_state(), zero_state(), zero_state()];
    for rating_index in 0..count {
        let memory = current.map_or_else(
            || initial_step(params, rating_index),
            |memory| {
                stepped_memory(
                    params,
                    memory,
                    days,
                    rating_index,
                    retrievability,
                )
            },
        );
        if !memory.stability.is_finite() || !memory.difficulty.is_finite() {
            return None;
        }
        let interval =
            memory.stability / params.forgetting_factor() * retention_term;
        if let Some(slot) = states.get_mut(rating_index) {
            *slot = ItemState { memory, interval };
        }
    }
    Some(states)
}

/// The crate model pass, kept as the fallback for non-finite branched
/// results. Slots past `count` keep a zero state.
#[expect(
    clippy::too_many_arguments,
    reason = "a model pass needs the model, state, retention and elapsed days"
)]
fn crate_states(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
    count: usize,
) -> [ItemState; 4] {
    let retention = clamp_desired_retention(desired_retention);
    let states = params
        .model()
        .next_states(current, retention, days)
        .unwrap_or_else(|_| {
            let memory = current.unwrap_or(MemoryState {
                stability: S_MIN,
                difficulty: D_MIN,
            });
            let state = ItemState {
                memory,
                interval: raw_interval_days_for_stability(
                    memory.stability,
                    retention,
                    params.decay(),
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

fn forgetting_curve(params: &FsrsParams, days: u32, stability: f32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the crate converts elapsed days with the same cast"
    )]
    let elapsed = days as f32;
    (elapsed / stability * params.forgetting_factor() + 1.0)
        .powf(params.neg_decay())
}

fn initial_step(params: &FsrsParams, rating_index: usize) -> MemoryState {
    MemoryState {
        stability: params.weight(rating_index).clamp(S_MIN, S_MAX),
        difficulty: params.init_difficulty(rating_index).clamp(D_MIN, D_MAX),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one step needs the model, state, elapsed days, rating and retrievability"
)]
fn stepped_memory(
    params: &FsrsParams,
    current: MemoryState,
    days: u32,
    rating_index: usize,
    retrievability: f32,
) -> MemoryState {
    let last_s = current.stability.clamp(S_MIN, S_MAX);
    let last_d = current.difficulty.clamp(D_MIN, D_MAX);
    let rating = match rating_index {
        0 => 1.0,
        1 => 2.0,
        2 => 3.0,
        _ => 4.0,
    };
    let new_s = if days == 0 {
        let sinc = params.short_term_exp(rating_index)
            * last_s.powf(-params.weight(19));
        last_s
            * if rating_index == 0 {
                sinc
            } else {
                sinc.max(1.0)
            }
    } else if rating_index == 0 {
        let new_s = params.weight(11)
            * last_d.powf(-params.weight(12))
            * ((last_s + 1.0).powf(params.weight(13)) - 1.0)
            * ((1.0 - retrievability) * params.weight(14)).exp();
        new_s.min(last_s / params.failure_min_exp())
    } else {
        let hard_penalty = if rating_index == 1 {
            params.weight(15)
        } else {
            1.0
        };
        let easy_bonus = if rating_index == 3 {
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
    let delta_d = -params.weight(6) * (rating - 3.0);
    let damped = last_d + (10.0 - last_d) * delta_d / 9.0;
    let new_d = (params.weight(7) * (params.init_difficulty(3) - damped)
        + damped)
        .clamp(D_MIN, D_MAX);
    MemoryState {
        stability: new_s.clamp(S_MIN, S_MAX),
        difficulty: new_d,
    }
}

const fn rating_index(rating: Rating) -> usize {
    match rating {
        Rating::Again => 0,
        Rating::Hard => 1,
        Rating::Good => 2,
        Rating::Easy => 3,
    }
}

/// Memory of a new card answered with `rating` on its first review.
pub(super) fn initial_memory(
    params: &FsrsParams,
    rating: Rating,
) -> MemoryState {
    next_state_one(
        params,
        None,
        DEFAULT_DESIRED_RETENTION,
        0,
        rating_index(rating),
    )
    .memory
}

/// Memory after a review `days` after the last one.
#[expect(
    clippy::too_many_arguments,
    reason = "the update takes the model, the current state, the days and the rating"
)]
pub(super) fn update_memory(
    params: &FsrsParams,
    current: MemoryState,
    days: u32,
    rating: Rating,
) -> MemoryState {
    next_state_one(
        params,
        Some(current),
        DEFAULT_DESIRED_RETENTION,
        days,
        rating_index(rating),
    )
    .memory
}

/// Probability a card with `stability` is still remembered `days` later.
///
/// The curve depends on stability and decay only, so the difficulty passed to
/// the crate's formula is a placeholder.
pub(super) fn retention(params: &FsrsParams, stability: f32, days: u32) -> f32 {
    if !stability.is_finite() || stability <= 0.0 {
        return 1.0;
    }
    let state = MemoryState {
        stability,
        difficulty: D_MIN,
    };
    let decay = positive_factor(params.decay(), DEFAULT_DECAY);
    current_retrievability(state, as_f32_u32(days), decay)
}

/// Probability a card with `stability` is still remembered after `secs`
/// at an explicit decay, as Anki stored-state queries compute it.
#[expect(
    clippy::cast_precision_loss,
    reason = "elapsed seconds stay far below f32 exact integer range"
)]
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
    current_retrievability(state, secs as f32 / 86_400.0, bounded_decay)
}

const fn finite_f32(value: f64) -> Option<f32> {
    if value.is_finite() {
        Some(f32_from_f64(value))
    } else {
        None
    }
}

fn json_number(value: f32, decimals: usize) -> Value {
    // `value` is already rounded to `decimals` places in f32. Recovering
    // the integer count of decimal units in f64 is exact (an f32 times
    // its scale fits in 53 bits), and dividing back gives the nearest
    // f64 to that decimal, the same number formatting then parsing
    // f64 to that decimal, the same number formatting then parsing
    // produces. Exact halfway values do occur (a dyadic stability
    // times the scale can land on .5), and formatting rounds those
    // ties to even, so this does too.
    let scale = match decimals {
        2 => 100.0,
        3 => 1_000.0,
        _ => 10_000.0,
    };
    let units = (f64::from(value) * scale).round_ties_even();
    serde_json::Number::from_f64(units / scale)
        .map_or(Value::Null, Value::Number)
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

/// Card data after a preview answer: the memory state stays untouched, and
/// Anki still records the decay it would schedule with.
pub(super) fn write_decay(data: &str, decay: f32) -> String {
    let rounded_decay = rounded(positive_factor(decay, DEFAULT_DECAY), 1_000.0);
    let replacements =
        [(KnownKey::Decay, json_number(rounded_decay, 3).to_string())];
    scan_object(data).map_or_else(
        || fresh_object(&replacements, raw_wrap_text(data)),
        |found| splice(data, &found, &replacements, None),
    )
}
