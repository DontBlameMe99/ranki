//! Anki LaTeX parity: the same math draws the same everywhere.
//!
//! Anki typesets a note field with `MathJax` 3.2. `scripts/mathjax-oracle.mjs`
//! asks `MathJax` what it makes of `tests/parity/corpus.json` and records the
//! answer in `tests/parity/mathjax.json`, so these checks hold the app to
//! Anki's own typesetting without needing node or the network:
//!
//! * every symbol Anki draws renders in the card view,
//! * the plain text of a field shows the character Anki draws,
//! * the LaTeX Typst mode stores is LaTeX Anki draws,
//! * and editing a note in Typst mode never changes its math.
//!
//! Run `node scripts/mathjax-oracle.mjs` after editing the corpus.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "a broken fixture fails the check by panicking with its reason"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;

use latex_rust::{
    Color, Dim, MathFont, MathStyle, PngBackground, PngOptions,
    layout_with_em_size_pt, parse, render_png,
};
use ranki_math::{
    NEW_COMPUTER_MODERN_MATH_OTF, check_mathjax, for_renderer, macro_glyphs,
    mathjax_glyph, to_editor, to_storage,
};
use ranki_model::MathSyntax;
use serde_json::Value;

const CORPUS: &str = include_str!("parity/corpus.json");
const SHIPPED_GLYPHS: &str = include_str!("../src/glyphs.tsv");
const ORACLE: &str = include_str!("parity/mathjax.json");

/// Math bodies Anki cannot draw, with the reason its `MathJax` gives.
///
/// `MathJax` 3.2 leaves out some TeX symbols older notes still use. Ranki draws
/// them anyway, which is why a note can look right here and show red text in
/// Anki. The list is the whole difference, so a new entry is a decision.
const MATHJAX_CANNOT_DRAW: &[(&str, &str)] = &[
    (
        r"a \hspace*{2pt} b",
        "the starred form is not a dimension MathJax reads",
    ),
    (r"a \hfill b", "MathJax rejects a fill glue in a formula"),
    (r"a \medspace b", r"\medspace is not defined"),
    (r"a \thickspace b", r"\thickspace is not defined"),
    (r"\S \P \dag \ddag", r"\P, \dag and \ddag are not defined"),
    (
        r"\copyright \circledR \yen \pounds \cent",
        r"\copyright, \pounds and \cent are not defined",
    ),
    (r"\mathellipsis", r"\mathellipsis is not defined"),
    (r"\raisebox{1em}{x}", r"\raisebox is not defined"),
];

/// Math the Typst editor shows as LaTeX, one body per line.
///
/// See `tests/parity/typst-fallbacks.txt` for the list and its reasons.
const TYPST_FALLS_BACK: &str = include_str!("parity/typst-fallbacks.txt");

fn oracle() -> Value {
    serde_json::from_str(ORACLE).expect("tests/parity/mathjax.json is JSON")
}

fn corpus() -> Value {
    serde_json::from_str(CORPUS).expect("tests/parity/corpus.json is JSON")
}

fn object<'a>(
    value: &'a Value,
    key: &str,
) -> &'a serde_json::Map<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("the corpus has no {key}"))
}

/// Every math body the corpus lists.
fn corpus_bodies() -> BTreeSet<String> {
    let corpus = corpus();
    let mut bodies = BTreeSet::new();
    for group in object(&corpus, "groups").values() {
        let entries = group.as_array().expect("a corpus group is a list");
        for entry in entries {
            bodies.insert(
                entry
                    .as_str()
                    .expect("a corpus entry is a string")
                    .to_owned(),
            );
        }
    }
    bodies
}

/// Every body Anki is asked about, including the ones a Typst field stores.
fn covered_bodies() -> BTreeSet<String> {
    let mut bodies = corpus_bodies();
    for stored in goldens().values() {
        bodies.extend(span_bodies(stored));
    }
    bodies
}

/// The bodies Anki's `MathJax` typesets.
fn drawn_bodies() -> BTreeSet<String> {
    object(&oracle(), "expressions")
        .iter()
        .filter(|(_, verdict)| {
            verdict.get("ok").and_then(Value::as_bool) == Some(true)
        })
        .map(|(body, _)| body.clone())
        .collect()
}

/// The Typst source paired with the field Ranki stores for it.
fn goldens() -> BTreeMap<String, String> {
    let corpus = corpus();
    object(&corpus, "typst")
        .iter()
        .map(|(source, stored)| {
            let field = stored.as_str().expect("a golden stores a field");
            (source.clone(), field.to_owned())
        })
        .collect()
}

/// The character `MathJax` draws for every command it draws as one glyph.
fn mathjax_glyphs() -> BTreeMap<String, String> {
    let oracle = oracle();
    object(&oracle, "commands")
        .iter()
        .filter_map(|(name, glyph)| {
            Some((name.clone(), glyph.as_str()?.to_owned()))
        })
        .collect()
}

fn font() -> MathFont {
    MathFont::from_bytes(NEW_COMPUTER_MODERN_MATH_OTF)
        .expect("the shipped math font loads")
}

/// Why one expression would not draw, or `None` when it draws.
fn draw_failure(source: &str) -> Option<String> {
    let rewritten = for_renderer(source);
    let ast = match parse(&rewritten) {
        Ok(ast) => ast,
        Err(error) => return Some(format!("{source} -> {rewritten}: {error}")),
    };
    let em = Dim::parse("12.0");
    let boxed =
        match layout_with_em_size_pt(&ast, &font(), MathStyle::Text, &em) {
            Ok(boxed) => boxed,
            Err(error) => return Some(format!("{source}: {error}")),
        };
    if boxed.width.is_zero() {
        return Some(format!("{source}: draws nothing"));
    }
    let options = PngOptions {
        font_size_pt: em,
        dpi: Dim::from_i64(288),
        color: Color::rgb(u8::MAX, u8::MAX, u8::MAX),
        background: PngBackground::Transparent,
        display: false,
    };
    let png = render_png(&boxed, &font(), &options)
        .unwrap_or_else(|error| panic!("{source}: {error}"));
    png.is_empty()
        .then(|| format!("{source}: renders no pixels"))
}

/// Every span body in one stored field.
fn span_bodies(field: &str) -> Vec<String> {
    let mut bodies = Vec::new();
    let mut rest = field;
    while let Some(window) = next_span(rest) {
        bodies.push(window.body.to_owned());
        rest = window.rest;
    }
    bodies
}

struct Span<'a> {
    body: &'a str,
    rest: &'a str,
}

fn next_span(field: &str) -> Option<Span<'_>> {
    let inline = field.find("\\(");
    let display = field.find("\\[");
    let (at, open) = match (inline, display) {
        (Some(left), Some(right)) => {
            (left.min(right), if left <= right { "\\(" } else { "\\[" })
        }
        (Some(at), None) => (at, "\\("),
        (None, Some(at)) => (at, "\\["),
        (None, None) => return None,
    };
    let close = if open == "\\(" { "\\)" } else { "\\]" };
    let after = field.get(at.saturating_add(open.len())..)?;
    let end = after.find(close)?;
    Some(Span {
        body: after.get(..end)?,
        rest: after.get(end.saturating_add(close.len())..)?,
    })
}

/// The field saved from one editor text, or `None` when it does not save.
fn save(editor: &str) -> Option<String> {
    to_storage(MathSyntax::Typst, &[editor.to_owned()], &[])
        .ok()
        .and_then(|fields| fields.into_iter().next())
}

/// The editor text one stored field opens with.
fn open(stored: &str) -> String {
    let loaded = to_editor(MathSyntax::Typst, &[stored.to_owned()]);
    loaded
        .first()
        .map(|field| field.editor.clone())
        .unwrap_or_default()
}

fn inline(body: &str) -> String {
    format!("\\({body}\\)")
}

fn display(body: &str) -> String {
    format!("\\[{body}\\]")
}

#[test]
fn the_recording_covers_the_corpus() {
    let recorded: BTreeSet<String> =
        object(&oracle(), "expressions").keys().cloned().collect();
    let covered = covered_bodies();
    let missing: Vec<&String> = covered.difference(&recorded).collect();
    assert!(missing.is_empty(), "no verdict for {missing:?}");
    let stale: Vec<&String> = recorded.difference(&covered).collect();
    assert!(
        stale.is_empty(),
        "the recording holds unasked math {stale:?}"
    );
}

/// A macro draws through another command, so no map holds its glyph, and the
/// recording is the only place its character is written down.
#[test]
fn a_macro_draws_the_character_mathjax_draws() {
    let expressions = object(&oracle(), "expressions").clone();
    let mut differences = Vec::new();
    for (name, glyph) in macro_glyphs() {
        let body = format!("\\{name}");
        let Some(verdict) = expressions.get(&body) else {
            differences.push(format!("{name} has no recorded verdict"));
            continue;
        };
        let drawn = verdict.get("text").and_then(Value::as_str);
        if drawn != Some(glyph.to_string().as_str()) {
            differences.push(format!(
                "{name}: MathJax draws {drawn:?}, plain text {glyph:?}"
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "the macro table drifted:\n{}",
        differences.join("\n")
    );
}

#[test]
fn every_symbol_mathjax_draws_renders_here() {
    let mut failures = Vec::new();
    for name in mathjax_glyphs().keys() {
        if let Some(failure) = draw_failure(&format!("\\{name}")) {
            failures.push(failure);
        }
    }
    assert!(
        failures.is_empty(),
        "{} symbols do not draw:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn the_plain_text_table_matches_mathjax() {
    let mut differences = Vec::new();
    for (name, glyph) in mathjax_glyphs() {
        let found = mathjax_glyph(&name).map(String::from);
        if found.as_deref() != Some(glyph.as_str()) {
            differences.push(format!(
                "{name}: MathJax draws {glyph}, plain text {found:?}"
            ));
        }
    }
    // The table is a file, so a row the oracle does not know is drift too, and
    // nothing else reads the file itself.
    let recorded = mathjax_glyphs();
    for line in SHIPPED_GLYPHS.lines().filter(|line| !line.starts_with('#')) {
        let Some((name, glyph)) = line.split_once('\t') else {
            differences.push(format!("{line} is not a row"));
            continue;
        };
        let found = recorded.get(name).cloned();
        if found.as_deref() != Some(glyph) {
            differences
                .push(format!("{name}: table says {glyph}, MathJax {found:?}"));
        }
    }
    assert!(
        differences.is_empty(),
        "the plain text table drifted:\n{}",
        differences.join("\n")
    );
}

#[test]
fn every_expression_renders_here() {
    let mut failures = Vec::new();
    for body in covered_bodies() {
        if let Some(failure) = draw_failure(&body) {
            failures.push(failure);
        }
    }
    assert!(
        failures.is_empty(),
        "{} expressions do not draw:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn mathjax_rejects_exactly_the_pinned_math() {
    let pinned: BTreeSet<String> = MATHJAX_CANNOT_DRAW
        .iter()
        .map(|(body, _)| (*body).to_owned())
        .collect();
    let unrecorded: BTreeSet<String> =
        pinned.difference(&covered_bodies()).cloned().collect();
    assert!(
        unrecorded.is_empty(),
        "pinned math is not in the corpus: {unrecorded:?}"
    );
    let rejected: BTreeSet<String> = covered_bodies()
        .into_iter()
        .filter(|body| !drawn_bodies().contains(body))
        .collect();
    let unexpected: Vec<&String> = rejected.difference(&pinned).collect();
    assert!(
        unexpected.is_empty(),
        "MathJax cannot draw math the app writes: {unexpected:?}"
    );
    let stale: Vec<&String> = pinned.difference(&rejected).collect();
    assert!(stale.is_empty(), "MathJax now draws {stale:?}");
}

#[test]
fn the_anki_gate_accepts_the_math_mathjax_draws() {
    let mut refused = Vec::new();
    for body in drawn_bodies() {
        if let Err(error) = check_mathjax(&body) {
            refused.push(format!("{body}: {error}"));
        }
    }
    assert!(
        refused.is_empty(),
        "the gate refuses math Anki draws:\n{}",
        refused.join("\n")
    );
}

/// Why one golden does not store what Anki draws, or `None` when it does.
fn golden_failure(
    source: &str,
    stored: &str,
    drawn: &BTreeSet<String>,
) -> Option<String> {
    let fields =
        to_storage(MathSyntax::Typst, &[source.to_owned()], &[]).ok()?;
    if fields.as_slice() != [stored] {
        return Some(format!("{source} stores {fields:?}"));
    }
    for body in span_bodies(stored) {
        if let Err(error) = check_mathjax(&body) {
            return Some(format!("{source} stores math Anki refuses: {error}"));
        }
        if !drawn.contains(&body) {
            return Some(format!(
                "{source} stores math Anki cannot draw: {body}"
            ));
        }
    }
    None
}

#[test]
fn typst_goldens_store_the_latex_anki_draws() {
    let drawn = drawn_bodies();
    let mut failures = Vec::new();
    for (source, stored) in goldens() {
        if let Some(failure) = golden_failure(&source, &stored, &drawn) {
            failures.push(failure);
        }
    }
    assert!(
        failures.is_empty(),
        "a golden does not match:\n{}",
        failures.join("\n")
    );
}

/// Why one stored field does not settle after one save, or `None` when it does.
fn settling_failure(stored: &str) -> Option<String> {
    let editor = open(stored);
    if editor == stored {
        return None;
    }
    let Some(first) = save(&editor) else {
        return Some(format!("{stored}: {editor} does not save"));
    };
    let settled = open(&first);
    let Some(second) = save(&settled) else {
        return Some(format!("{stored}: {settled} does not save"));
    };
    (open(&second) != settled)
        .then(|| format!("{stored}: keeps moving around {settled}"))
}

#[test]
fn the_typst_editor_settles_after_one_save() {
    let mut moved = Vec::new();
    for body in covered_bodies() {
        let stored = [inline(&body), display(&body)];
        let failures =
            stored.iter().filter_map(|field| settling_failure(field));
        moved.extend(failures);
    }
    assert!(
        moved.is_empty(),
        "editing moves the math:\n{}",
        moved.join("\n")
    );
}

#[test]
fn the_typst_editor_keeps_the_pinned_math_as_latex() {
    let mut fell_back = BTreeSet::new();
    for body in covered_bodies() {
        if open(&inline(&body)) == inline(&body) {
            fell_back.insert(body);
        }
    }
    let pinned: BTreeSet<String> = TYPST_FALLS_BACK
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if env::var("PRINT_FALLBACKS").is_ok() {
        for body in &fell_back {
            println!("FB {body}");
        }
    }
    let extra: Vec<&String> = fell_back.difference(&pinned).collect();
    assert!(
        extra.is_empty(),
        "the editor gives up on math it could show: {extra:?}"
    );
    let stale: Vec<&String> = pinned.difference(&fell_back).collect();
    assert!(stale.is_empty(), "the editor now converts {stale:?}");
}
