//! Stored `MathJax` LaTeX rewritten for the in-app renderer.
//!
//! Anki's `MathJax` understands more TeX than the renderer Ranki typesets with.
//! A command the renderer does not parse is replaced here with an equivalent it
//! does, so a note that Anki draws also draws in Ranki instead of falling back
//! to its source text.

use crate::matrix::parenthesized;

/// How one LaTeX command is rewritten.
enum Rule {
    /// Copy this TeX in place of the command.
    Text(&'static str),
    /// Drop the command and keep its arguments.
    Unwrap,
    /// Drop the command and the next `n` brace groups.
    DropGroups(usize),
    /// Drop the command and an optional `[...]` label.
    DropLabel,
    /// Emit a positive `\hspace` from the next measure, dropping it otherwise.
    Space,
    /// Wrap one argument in parentheses, with `mod` when the command has it.
    Modulo(bool),
    /// Wrap the next argument in a delimited pair.
    Braced(&'static str, &'static str),
    /// Keep the command when the next token is a delimiter the renderer can
    /// size, and drop it otherwise.
    Sizing(&'static str),
    /// Keep an arrow and drop its optional label and its group.
    Arrow(&'static str),
    /// A `\begin` or `\end` whose environment has another name.
    Environment(&'static str),
    /// Copy the delimited argument of `\verb` as literal text.
    Verbatim,
    /// Negate the relation that follows, as `MathJax` draws it.
    Negate,
}

/// Every command the renderer needs spelled differently.
const RULES: &[(&str, Rule)] = &[
    // Spacing. The renderer draws `\ `, `\,`, `\:` and `\;`, and cannot draw
    // the negative spaces at all.
    ("space", Rule::Text("\\ ")),
    ("nobreakspace", Rule::Text("\\ ")),
    ("thinspace", Rule::Text("\\,")),
    ("enspace", Rule::Text("\\hspace{0.500em}")),
    ("enskip", Rule::Text("\\hspace{0.500em}")),
    ("medspace", Rule::Text("\\:")),
    ("thickspace", Rule::Text("\\;")),
    ("negthinspace", Rule::Text("")),
    ("negmedspace", Rule::Text("")),
    ("negthickspace", Rule::Text("")),
    ("hfill", Rule::Text("")),
    ("hspace", Rule::Space),
    ("hskip", Rule::Space),
    ("kern", Rule::Space),
    ("mkern", Rule::Space),
    ("mspace", Rule::Space),
    // Modular arithmetic.
    ("bmod", Rule::Text("\\operatorname{mod}")),
    ("mod", Rule::Text("\\operatorname{mod}")),
    ("pmod", Rule::Modulo(true)),
    ("pod", Rule::Modulo(false)),
    // Relations and operators spelled differently.
    ("hom", Rule::Text("\\operatorname{hom}")),
    ("And", Rule::Text("\\&")),
    ("verb", Rule::Verbatim),
    // `\middle` sizes a delimiter inside a pair the renderer already drew.
    ("middle", Rule::Unwrap),
    // A delimiter the renderer only knows as a character cannot be sized, so
    // the sizing command goes and the character stays.
    ("left", Rule::Sizing("left")),
    ("right", Rule::Sizing("right")),
    ("big", Rule::Sizing("big")),
    ("Big", Rule::Sizing("Big")),
    ("bigg", Rule::Sizing("bigg")),
    ("Bigg", Rule::Sizing("Bigg")),
    ("bigl", Rule::Sizing("bigl")),
    ("bigr", Rule::Sizing("bigr")),
    ("Bigl", Rule::Sizing("Bigl")),
    ("Bigr", Rule::Sizing("Bigr")),
    ("biggl", Rule::Sizing("biggl")),
    ("biggr", Rule::Sizing("biggr")),
    ("Biggl", Rule::Sizing("Biggl")),
    ("Biggr", Rule::Sizing("Biggr")),
    ("smallsetminus", Rule::Text("\\setminus")),
    // `MathJax` negates a relation by drawing another character, and the
    // renderer draws its own command for most of them.
    ("not", Rule::Negate),
    ("nin", Rule::Text("\\notin")),
    ("nequiv", Rule::Text("\u{2262}")),
    ("nleqq", Rule::Text("\\nleq")),
    ("ngeqq", Rule::Text("\\ngeq")),
    ("nsubseteqq", Rule::Text("\\nsubseteq")),
    ("nsupseteqq", Rule::Text("\\nsupseteq")),
    ("npreceq", Rule::Text("\u{22E0}")),
    ("nsucceq", Rule::Text("\u{22E1}")),
    ("napprox", Rule::Text("\u{2249}")),
    ("thicksim", Rule::Text("\\sim")),
    ("thickapprox", Rule::Text("\\approx")),
    ("varpropto", Rule::Text("\\propto")),
    ("supsetneq", Rule::Text("\u{228B}")),
    // The stricter relations have no command in the renderer, and its font
    // carries every one of their glyphs.
    ("lneq", Rule::Text("\u{2A87}")),
    ("gneq", Rule::Text("\u{2A88}")),
    ("lneqq", Rule::Text("\u{2268}")),
    ("gneqq", Rule::Text("\u{2269}")),
    ("lnsim", Rule::Text("\u{22E6}")),
    ("gnsim", Rule::Text("\u{22E7}")),
    ("lnapprox", Rule::Text("\u{2A89}")),
    ("gnapprox", Rule::Text("\u{2A8A}")),
    ("precneqq", Rule::Text("\u{2AB5}")),
    ("succneqq", Rule::Text("\u{2AB6}")),
    ("precnsim", Rule::Text("\u{22E8}")),
    ("succnsim", Rule::Text("\u{22E9}")),
    ("precnapprox", Rule::Text("\u{2AB9}")),
    ("succnapprox", Rule::Text("\u{2ABA}")),
    // Delimiters.
    ("lbrace", Rule::Text("\\{")),
    ("textbraceleft", Rule::Text("\\{")),
    ("rbrace", Rule::Text("\\}")),
    ("textbraceright", Rule::Text("\\}")),
    ("lbrack", Rule::Text("[")),
    ("rbrack", Rule::Text("]")),
    ("lparen", Rule::Text("(")),
    ("rparen", Rule::Text(")")),
    ("lang", Rule::Text("\\langle")),
    ("rang", Rule::Text("\\rangle")),
    ("ulcorner", Rule::Text("\u{231C}")),
    ("urcorner", Rule::Text("\u{231D}")),
    ("llcorner", Rule::Text("\u{231E}")),
    ("lrcorner", Rule::Text("\u{231F}")),
    // A set written as `\set{...}` is a macro over a braced argument, and the
    // renderer only knows the delimiters.
    ("set", Rule::Braced("\\left\\{", "\\right\\}")),
    ("Set", Rule::Braced("\\left\\{", "\\right\\}")),
    // Symbols and text-mode characters.
    ("copyright", Rule::Text("\u{00A9}")),
    ("circledR", Rule::Text("\u{00AE}")),
    ("yen", Rule::Text("\u{00A5}")),
    ("pounds", Rule::Text("\u{00A3}")),
    ("cent", Rule::Text("\u{00A2}")),
    ("dollar", Rule::Text("\\text{\\$}")),
    ("degree", Rule::Text("\u{00B0}")),
    ("textdegree", Rule::Text("\u{00B0}")),
    ("textpm", Rule::Text("\\pm")),
    ("textbar", Rule::Text("|")),
    ("textbackslash", Rule::Text("\\text{\\textbackslash}")),
    ("textasciitilde", Rule::Text("\\text{\\textasciitilde}")),
    ("mathellipsis", Rule::Text("\\ldots")),
    ("vcentcolon", Rule::Text(":")),
    ("smallint", Rule::Text("\\int")),
    ("intop", Rule::Text("\\int")),
    ("TeX", Rule::Text("\\text{TeX}")),
    ("LaTeX", Rule::Text("\\text{LaTeX}")),
    // Font styles with a near neighbor in the renderer.
    ("textnormal", Rule::Text("\\text")),
    ("textup", Rule::Text("\\text")),
    ("textsl", Rule::Text("\\text")),
    ("textsc", Rule::Text("\\text")),
    ("bm", Rule::Text("\\boldsymbol")),
    ("mathbfit", Rule::Text("\\boldsymbol")),
    ("mathbbm", Rule::Text("\\mathbb")),
    ("mathbold", Rule::Text("\\mathbf")),
    ("mathnormal", Rule::Text("")),
    ("operatornamewithlimits", Rule::Text("\\operatorname")),
    // Accents.
    ("widecheck", Rule::Text("\\check")),
    ("utilde", Rule::Text("\\tilde")),
    ("overparen", Rule::Text("\\overbrace")),
    ("underparen", Rule::Text("\\underbrace")),
    // Fractions and binomials.
    ("nicefrac", Rule::Text("\\frac")),
    ("sfrac", Rule::Text("\\frac")),
    // Class and box wrappers around content the renderer draws itself.
    ("mathop", Rule::Unwrap),
    ("mathbin", Rule::Unwrap),
    ("mathrel", Rule::Unwrap),
    ("mathord", Rule::Unwrap),
    ("mathopen", Rule::Unwrap),
    ("mathclose", Rule::Unwrap),
    ("mathpunct", Rule::Unwrap),
    ("mathinner", Rule::Unwrap),
    ("mathstrut", Rule::Unwrap),
    ("mathllap", Rule::Unwrap),
    ("mathrlap", Rule::Unwrap),
    ("mathclap", Rule::Unwrap),
    ("llap", Rule::Unwrap),
    ("rlap", Rule::Unwrap),
    ("clap", Rule::Unwrap),
    ("smash", Rule::DropLabel),
    ("raisebox", Rule::DropGroups(1)),
    // Extended arrows keep the arrow and lose their label.
    ("xleftrightarrow", Rule::Arrow("\\leftrightarrow")),
    ("xLeftarrow", Rule::Arrow("\\Leftarrow")),
    ("xLeftrightarrow", Rule::Arrow("\\Leftrightarrow")),
    ("xRightarrow", Rule::Arrow("\\Rightarrow")),
    ("xmapsto", Rule::Arrow("\\mapsto")),
    ("xhookleftarrow", Rule::Arrow("\\hookleftarrow")),
    ("xrightharpoonup", Rule::Arrow("\\rightharpoonup")),
    ("xrightharpoondown", Rule::Arrow("\\rightharpoondown")),
    ("xleftharpoonup", Rule::Arrow("\\leftharpoonup")),
    ("xleftharpoondown", Rule::Arrow("\\leftharpoondown")),
    // Environments the renderer draws under another name.
    ("begin", Rule::Environment("begin")),
    ("end", Rule::Environment("end")),
];

/// Rewrites stored LaTeX into the subset the in-app renderer parses.
#[must_use]
pub fn for_renderer(latex: &str) -> String {
    let rewritten = parenthesized(latex);
    let mut output = String::with_capacity(rewritten.len());
    let mut cursor = 0usize;
    while let Some(start) = next_command(&rewritten, cursor) {
        output.push_str(rewritten.get(cursor..start).unwrap_or_default());
        cursor = command(&rewritten, start, &mut output);
    }
    output.push_str(rewritten.get(cursor..).unwrap_or_default());
    output
}

/// Index of the next backslash at or after `cursor`.
fn next_command(latex: &str, cursor: usize) -> Option<usize> {
    let offset = latex.get(cursor..)?.find('\\')?;
    Some(cursor.saturating_add(offset))
}

/// Rewrites the command starting at `start`, returning the index after it.
fn command(latex: &str, start: usize, output: &mut String) -> usize {
    let Some(after) = latex.get(start.saturating_add(1)..) else {
        output.push('\\');
        return latex.len();
    };
    let letters = after.chars().take_while(char::is_ascii_alphabetic).count();
    if letters == 0 {
        return symbol(after, start, output);
    }
    let name = after.get(..letters).unwrap_or_default();
    let cursor = start.saturating_add(1).saturating_add(letters);
    let Some(rule) = rule(name) else {
        // A command the renderer has no name for still has the character
        // `MathJax` draws, and the font carries every one of them.
        if let Some(glyph) = glyph(name) {
            output.push(glyph);
            return cursor;
        }
        output.push('\\');
        output.push_str(name);
        // `\operatorname*` draws upright like the plain form.
        return if name == "operatorname" {
            skip_star(latex, cursor)
        } else {
            cursor
        };
    };
    let (text, next) = apply(rule, latex, cursor);
    output.push_str(&text);
    next
}

/// Copies one control symbol, dropping the negative thin space.
fn symbol(after: &str, start: usize, output: &mut String) -> usize {
    let Some(symbol) = after.chars().next() else {
        output.push('\\');
        return start.saturating_add(1);
    };
    let next = start.saturating_add(1).saturating_add(symbol.len_utf8());
    if symbol == '!' {
        return next;
    }
    output.push('\\');
    output.push(symbol);
    next
}

/// The rule for one control word.
fn rule(name: &str) -> Option<&'static Rule> {
    RULES
        .iter()
        .find(|(command, _)| *command == name)
        .map(|(_, rule)| rule)
}

/// The character to draw for a command the renderer has no rule for.
///
/// Every entry is a `MathJax` symbol the renderer's parser does not know, so
/// the note would otherwise fall back to its source text. `tests/parity.rs`
/// fails when a symbol `MathJax` draws cannot be drawn at all.
fn glyph(name: &str) -> Option<char> {
    GLYPH_COMMANDS
        .contains(&name)
        .then(|| crate::mathjax_glyph(name))
        .flatten()
}

/// Commands drawn as the character `MathJax` draws for them.
const GLYPH_COMMANDS: &[&str] = &[
    "Arrowvert",
    "arrowvert",
    "bracevert",
    "lgroup",
    "lmoustache",
    "rgroup",
    "rmoustache",
    "cdotp",
    "celsius",
    "cp",
    "cross",
    "crossproduct",
    "divsymbol",
    "Doteq",
    "dotproduct",
    "doublecap",
    "doublecup",
    "gggtr",
    "gradientnabla",
    "gt",
    "gvertneqq",
    "iiiint",
    "imaginary",
    "ldotp",
    "llless",
    "lt",
    "lvertneqq",
    "micro",
    "ngeqslant",
    "nleqslant",
    "notChar",
    "ohm",
    "perthousand",
    "real",
    "upalpha",
    "upbeta",
    "upchi",
    "updelta",
    "Updelta",
    "upepsilon",
    "upeta",
    "upgamma",
    "Upgamma",
    "upiota",
    "upkappa",
    "uplambda",
    "Uplambda",
    "uplus",
    "upmu",
    "upnu",
    "upomega",
    "Upomega",
    "upomicron",
    "upphi",
    "Upphi",
    "uppi",
    "Uppi",
    "uppsi",
    "Upsi",
    "Uppsi",
    "uprho",
    "upsigma",
    "Upsigma",
    "uptau",
    "uptheta",
    "Uptheta",
    "upupsilon",
    "Upupsilon",
    "upvarepsilon",
    "upvarphi",
    "upvarpi",
    "upvarrho",
    "upvarsigma",
    "upvartheta",
    "upxi",
    "Upxi",
    "upzeta",
    "varDelta",
    "varGamma",
    "varLambda",
    "varOmega",
    "varPhi",
    "varPi",
    "varPsi",
    "varSigma",
    "varsubsetneqq",
    "varsupsetneqq",
    "varTheta",
    "varUpsilon",
    "varXi",
    "vdot",
];

/// The text one rule stands for, and the index after its arguments.
fn apply(rule: &Rule, latex: &str, cursor: usize) -> (String, usize) {
    match rule {
        Rule::Text(text) => {
            // A control space already separates the next token, and the space
            // that ended the command would add a second gap.
            let next = if text.ends_with(' ') {
                skip_one_space(latex, cursor)
            } else {
                cursor
            };
            ((*text).to_owned(), next)
        }
        Rule::Unwrap => (String::new(), skip_star(latex, cursor)),
        Rule::DropGroups(count) => {
            let mut next = cursor;
            for _ in 0..*count {
                next = skip_measures(latex, skip_group(latex, next));
            }
            (String::new(), next)
        }
        Rule::DropLabel => {
            (String::new(), skip_star(latex, skip_bracket(latex, cursor)))
        }
        Rule::Space => spacing(latex, cursor),
        Rule::Modulo(named) => modulo(latex, cursor, *named),
        Rule::Arrow(arrow) => {
            // The label also separated the arrow from the next token, and a
            // control word would otherwise run into it.
            (
                format!("{arrow} "),
                skip_group(latex, skip_bracket(latex, cursor)),
            )
        }
        Rule::Braced(open, close) => {
            let Some((argument, next)) = argument(latex, cursor) else {
                return (format!("{open}{close}"), cursor);
            };
            (format!("{open}{}{close}", for_renderer(&argument)), next)
        }
        Rule::Sizing(name) => sizing(latex, cursor, name),
        Rule::Environment(open) => environment(latex, cursor, open),
        Rule::Verbatim => verbatim(latex, cursor),
        Rule::Negate => negation(latex, cursor),
    }
}

/// `\left` or `\right` in front of one delimiter.
fn sizing(latex: &str, cursor: usize, name: &str) -> (String, usize) {
    if sizes_delimiter(latex, cursor) {
        return (format!("\\{name}"), cursor);
    }
    (String::new(), cursor)
}

/// Whether the renderer can size the delimiter at `cursor`.
///
/// The delimiters it sizes are its own control sequences and the ASCII and
/// control-symbol characters. Everything else it draws through the character
/// `MathJax` uses, and a character cannot follow `\left`.
fn sizes_delimiter(latex: &str, cursor: usize) -> bool {
    let start = skip_spaces(latex, cursor);
    let Some(rest) = latex.get(start..) else {
        return true;
    };
    let Some(after) = rest.strip_prefix('\\') else {
        return true;
    };
    let name: String = after
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    if name.is_empty() {
        return true;
    }
    match rule(&name) {
        Some(Rule::Text(text)) => text.starts_with('\\') || text.is_ascii(),
        Some(_) => true,
        None => glyph(&name).is_none(),
    }
}

/// `\not` in front of the relation at `cursor`, as the token that draws it.
///
/// `MathJax` replaces a relation with the negated character it names, and
/// strikes through anything else. The renderer's own strike is centered on the
/// relation's advance width rather than on its ink, so it lands left of the
/// symbol and runs past its height.
fn negation(latex: &str, cursor: usize) -> (String, usize) {
    let Some((relation, next)) = drawn_char_at(latex, cursor) else {
        return (String::from("\\not"), cursor);
    };
    let Some(text) = negated(relation) else {
        return (String::from("\\not"), cursor);
    };
    // A control word needs the space to end it: the relation it replaced ended
    // the token, so `a\not=b` would otherwise become `a\neqb`, and a rewrite
    // that drops a command, such as `\!`, would expose the letter just the same.
    if text.starts_with('\\') {
        return (format!("{text} "), skip_one_space(latex, next));
    }
    (text.to_owned(), next)
}

/// The character the token at `cursor` draws, and the index after that token.
fn drawn_char_at(latex: &str, cursor: usize) -> Option<(char, usize)> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?;
    let length = token_length(rest);
    let token = rest.get(..length)?;
    let next = start.saturating_add(length);
    let Some(name) = token.strip_prefix('\\') else {
        return Some((token.chars().next()?, next));
    };
    if !name
        .chars()
        .all(|character| character.is_ascii_alphabetic())
    {
        return None;
    }
    Some((crate::mathjax_glyph(name)?, next))
}

/// The TeX that draws one relation once `\not` negates it.
///
/// A renderer command keeps the spacing a relation is drawn with, so a command
/// is always preferred. Where the renderer has none, the character draws the
/// right symbol but loses the thick spaces on either side of it: the card reads
/// tighter than Anki's, which is the cost of drawing the symbol whole instead
/// of striking through the relation.
fn negated(relation: char) -> Option<&'static str> {
    NEGATED
        .iter()
        .find(|(drawn, _)| *drawn == relation)
        .map(|(_, text)| *text)
}

/// The relations `MathJax` swaps for a negated character.
const NEGATED: &[(char, &str)] = &[
    ('\u{003C}', "\\nless"),
    ('\u{003D}', "\\neq"),
    ('\u{003E}', "\\ngtr"),
    ('\u{2190}', "\\nleftarrow"),
    ('\u{2192}', "\\nrightarrow"),
    ('\u{2194}', "\\nleftrightarrow"),
    ('\u{21D0}', "\\nLeftarrow"),
    ('\u{21D2}', "\\nRightarrow"),
    ('\u{21D4}', "\\nLeftrightarrow"),
    ('\u{2203}', "\\nexists"),
    ('\u{2208}', "\\notin"),
    ('\u{220B}', "\u{220C}"),
    ('\u{2223}', "\\nmid"),
    ('\u{2225}', "\\nparallel"),
    ('\u{223C}', "\\nsim"),
    ('\u{2243}', "\u{2244}"),
    ('\u{2245}', "\\ncong"),
    ('\u{2248}', "\u{2249}"),
    ('\u{224D}', "\u{226D}"),
    ('\u{2261}', "\u{2262}"),
    ('\u{2264}', "\\nleq"),
    ('\u{2265}', "\\ngeq"),
    ('\u{2272}', "\u{2274}"),
    ('\u{2273}', "\u{2275}"),
    ('\u{2276}', "\u{2278}"),
    ('\u{2277}', "\u{2279}"),
    ('\u{227A}', "\\nprec"),
    ('\u{227B}', "\\nsucc"),
    ('\u{227C}', "\u{22E0}"),
    ('\u{227D}', "\u{22E1}"),
    ('\u{2282}', "\u{2284}"),
    ('\u{2283}', "\u{2285}"),
    ('\u{2286}', "\\nsubseteq"),
    ('\u{2287}', "\\nsupseteq"),
    ('\u{2291}', "\u{22E2}"),
    ('\u{2292}', "\u{22E3}"),
    ('\u{22A2}', "\\nvdash"),
    ('\u{22A8}', "\\nvDash"),
    ('\u{22A9}', "\\nVdash"),
    ('\u{22AB}', "\\nVDash"),
    ('\u{22B2}', "\\ntriangleleft"),
    ('\u{22B3}', "\\ntriangleright"),
    ('\u{22B4}', "\\ntrianglelefteq"),
    ('\u{22B5}', "\\ntrianglerighteq"),
];

/// The renderer name for one environment.
fn environment_name(name: &str) -> &str {
    match name {
        "rcases" | "drcases" => "cases",
        "smallmatrix" | "subarray" => "matrix",
        "eqnarray" | "alignat" => "align",
        other => other,
    }
}

/// How many arguments in front of an environment the renderer must not see.
///
/// `alignat` counts its columns and `subarray` names its one alignment, and
/// neither count nor name belongs to the environment the renderer is given.
fn environment_arguments(name: &str) -> usize {
    usize::from(matches!(name, "alignat" | "subarray"))
}

/// `\begin{...}` or `\end{...}` with the environment the renderer knows.
fn environment(latex: &str, cursor: usize, open: &str) -> (String, usize) {
    let start = skip_spaces(latex, cursor);
    let unreadable = (format!("\\{open}"), cursor);
    let Some(source) = latex.get(start..) else {
        return unreadable;
    };
    let Some(rest) = source.strip_prefix('{') else {
        return unreadable;
    };
    let Some(end) = rest.find('}') else {
        return unreadable;
    };
    let name = rest.get(..end).unwrap_or_default();
    let text = format!("\\{open}{{{}}}", environment_name(name));
    let mut next = start.saturating_add(end).saturating_add(2);
    for _ in 0..environment_arguments(name) {
        next = skip_group(latex, skip_spaces(latex, next));
    }
    (text, next)
}

/// `\verb|text|` as upright text, which is how `MathJax` draws it.
fn verbatim(latex: &str, cursor: usize) -> (String, usize) {
    let start = skip_star(latex, cursor);
    let Some(source) = latex.get(start..) else {
        return (String::from("\\verb"), cursor);
    };
    let Some(delimiter) = source.chars().next() else {
        return (String::from("\\verb"), cursor);
    };
    let after = start.saturating_add(delimiter.len_utf8());
    let Some(rest) = latex.get(after..) else {
        return (String::from("\\verb"), cursor);
    };
    let Some(end) = rest.find(delimiter) else {
        return (String::from("\\verb"), cursor);
    };
    let content = rest.get(..end).unwrap_or_default();
    let mut text = String::from("\\text{");
    for character in content.chars() {
        match character {
            '\\' => text.push_str("\\textbackslash "),
            '{' => text.push_str("\\{"),
            '}' => text.push_str("\\}"),
            '#' => text.push_str("\\#"),
            '%' => text.push_str("\\%"),
            '&' => text.push_str("\\&"),
            '$' => text.push_str("\\$"),
            '_' => text.push_str("\\_"),
            other => text.push(other),
        }
    }
    text.push('}');
    (
        text,
        after
            .saturating_add(end)
            .saturating_add(delimiter.len_utf8()),
    )
}

/// The next space command as `\hspace`, with `mu` folded into `em`.
///
/// A measure the renderer cannot express is dropped, and so is a rubber
/// length's `plus`/`minus` tail: the space is lost, the formula still draws.
fn spacing(latex: &str, cursor: usize) -> (String, usize) {
    let start = skip_spaces(latex, skip_star(latex, cursor));
    let Some((measure, next)) = measure(latex, start) else {
        return (String::new(), start);
    };
    let end = skip_stretch(latex, next);
    let Some((value, unit)) = split_measure(&measure) else {
        return (String::new(), end);
    };
    let space = if unit == "mu" {
        format!("\\hspace{{{:.3}em}}", value / 18.0)
    } else {
        format!("\\hspace{{{value}{unit}}}")
    };
    (space, end)
}

/// Index after a rubber length's `plus`/`minus` stretch, if it has one.
fn skip_stretch(latex: &str, cursor: usize) -> usize {
    let start = skip_spaces(latex, cursor);
    let Some(rest) = latex.get(start..) else {
        return cursor;
    };
    let stretch = ["plus", "minus"]
        .into_iter()
        .find(|name| rest.starts_with(name));
    let Some(name) = stretch else {
        return cursor;
    };
    let after = start.saturating_add(name.len());
    let Some((_, end)) = measure(latex, skip_spaces(latex, after)) else {
        return cursor;
    };
    end
}

/// The raw measure after `start`, braced or bare.
fn measure(latex: &str, start: usize) -> Option<(String, usize)> {
    let rest = latex.get(start..)?;
    if let Some(braced) = rest.strip_prefix('{') {
        let end = braced.find('}')?;
        return Some((
            braced.get(..end)?.to_owned(),
            start.saturating_add(end).saturating_add(2),
        ));
    }
    let length = rest
        .chars()
        .take_while(|character| {
            character.is_ascii_digit()
                || matches!(character, '.' | '-' | '+')
                || character.is_ascii_alphabetic()
        })
        .count();
    let measure = rest.get(..length)?;
    if measure.is_empty() {
        return None;
    }
    Some((measure.to_owned(), start.saturating_add(length)))
}

/// One measure split into its number and its unit.
fn split_measure(measure: &str) -> Option<(f64, &str)> {
    let trimmed = measure.trim();
    let unit_at =
        trimmed.find(|character: char| character.is_ascii_alphabetic())?;
    let value = trimmed.get(..unit_at)?.trim().parse::<f64>().ok()?;
    Some((value, trimmed.get(unit_at..)?.trim()))
}

/// `\pmod{...}` and `\pod{...}` as a parenthesized argument.
fn modulo(latex: &str, cursor: usize, named: bool) -> (String, usize) {
    let Some((argument, next)) = argument(latex, cursor) else {
        let name = if named { "\\pmod" } else { "\\pod" };
        return (name.to_owned(), cursor);
    };
    let operator = if named { "\\operatorname{mod}\\ " } else { "" };
    (format!("\\ ({operator}{})", for_renderer(&argument)), next)
}

/// The braced group or the single token at `cursor`, as TeX reads one argument.
fn argument(latex: &str, cursor: usize) -> Option<(String, usize)> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?;
    if rest.starts_with('{') {
        let end = skip_group(latex, start);
        let close = end.saturating_sub(1);
        if latex.get(close..end) != Some("}") {
            return None;
        }
        let inner = latex.get(start.saturating_add(1)..close);
        return Some((inner.unwrap_or_default().to_owned(), end));
    }
    let length = token_length(rest);
    if length == 0 {
        return None;
    }
    Some((
        rest.get(..length).unwrap_or_default().to_owned(),
        start.saturating_add(length),
    ))
}

/// Byte length of the control word or single character at the start of `rest`.
fn token_length(rest: &str) -> usize {
    let Some(after) = rest.strip_prefix('\\') else {
        return rest.chars().next().map_or(0, char::len_utf8);
    };
    let letters: usize = after
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .map(char::len_utf8)
        .sum();
    match after.chars().next() {
        Some(symbol) if letters == 0 => {
            1_usize.saturating_add(symbol.len_utf8())
        }
        Some(_) => letters.saturating_add(1),
        None => 1,
    }
}

/// Index after any optional `[...]` measures that follow a dropped group.
fn skip_measures(latex: &str, cursor: usize) -> usize {
    let mut next = cursor;
    loop {
        let after = skip_bracket(latex, next);
        if after == next {
            return next;
        }
        next = after;
    }
}

/// Index after an optional `*`, which some commands carry.
fn skip_star(latex: &str, cursor: usize) -> usize {
    if latex
        .get(cursor..)
        .is_some_and(|rest| rest.starts_with('*'))
    {
        return cursor.saturating_add(1);
    }
    cursor
}

/// Index after one optional `[...]` argument.
fn skip_bracket(latex: &str, cursor: usize) -> usize {
    let start = skip_spaces(latex, cursor);
    let Some(source) = latex.get(start..) else {
        return cursor;
    };
    let Some(rest) = source.strip_prefix('[') else {
        return start;
    };
    let Some(end) = rest.find(']') else {
        return cursor;
    };
    start.saturating_add(end).saturating_add(2)
}

/// Index after one braced group, or `cursor` when no group starts there.
#[expect(
    clippy::excessive_nesting,
    reason = "a brace scanner reads by nesting"
)]
fn skip_group(latex: &str, cursor: usize) -> usize {
    let start = skip_spaces(latex, cursor);
    let Some(source) = latex.get(start..) else {
        return cursor;
    };
    if !source.starts_with('{') {
        return start;
    }
    let mut depth = 0usize;
    let mut index = start;
    while let Some(rest) = latex.get(index..) {
        let Some(character) = rest.chars().next() else {
            break;
        };
        if character == '\\' {
            let escaped = rest.chars().nth(1).map_or(0, char::len_utf8);
            index = index
                .saturating_add(character.len_utf8())
                .saturating_add(escaped);
            continue;
        }
        if character == '{' {
            depth = depth.saturating_add(1);
        } else if character == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return index.saturating_add(1);
            }
        }
        index = index.saturating_add(character.len_utf8());
    }
    latex.len()
}

/// Index after one space, when the input has one at `cursor`.
fn skip_one_space(latex: &str, cursor: usize) -> usize {
    match latex.get(cursor..).and_then(|rest| rest.chars().next()) {
        Some(' ') => cursor.saturating_add(1),
        _ => cursor,
    }
}

/// Index of the first character that is not whitespace.
fn skip_spaces(latex: &str, cursor: usize) -> usize {
    let Some(rest) = latex.get(cursor..) else {
        return cursor;
    };
    let spaces = rest
        .chars()
        .take_while(|character| character.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>();
    cursor.saturating_add(spaces)
}

#[cfg(test)]
mod tests {
    use latex_rust::{
        Color, Dim, MathFont, MathStyle, PngBackground, PngOptions,
        layout_with_em_size_pt, parse, render_png,
    };

    use super::for_renderer;

    /// Anki `MathJax` source and the TeX the renderer is given for it.
    const REWRITTEN: &[(&str, &str)] = &[
        (r"a\space b", r"a\ b"),
        (r"a\nobreakspace b", r"a\ b"),
        (r"a\thinspace b", r"a\, b"),
        (r"a\medspace b", r"a\: b"),
        (r"a\thickspace b", r"a\; b"),
        (r"a\enspace b", r"a\hspace{0.500em} b"),
        (r"a\negthinspace b", "a b"),
        (r"a\hfill b", "a b"),
        (r"a\kern{18mu}b", r"a\hspace{1.000em}b"),
        (r"a\mkern-3mu b", r"a\hspace{-0.167em} b"),
        (r"a\hspace*{2pt}b", r"a\hspace{2pt}b"),
        (r"a\mspace{18mu}b", r"a\hspace{1.000em}b"),
        (r"x\!y", "xy"),
        (r"3\bmod 4", r"3\operatorname{mod} 4"),
        (r"3\mod 4", r"3\operatorname{mod} 4"),
        (r"3\pmod{4}", r"3\ (\operatorname{mod}\ 4)"),
        (r"3\pod{4}", r"3\ (4)"),
        (r"x\pmod 5", r"x\ (\operatorname{mod}\ 5)"),
        (r"a\And b", r"a\& b"),
        (r"a\smallsetminus b", r"a\setminus b"),
        (r"a\nin b", r"a\notin b"),
        (r"a\nequiv b", "a\u{2262} b"),
        (r"a\nleqq b", r"a\nleq b"),
        (r"a\npreceq b", "a\u{22E0} b"),
        (r"a\not\subseteq b", r"a\nsubseteq b"),
        (r"a\not\subset b", "a\u{2284} b"),
        (r"a\not=b", r"a\neq b"),
        (r"a\not= b", r"a\neq b"),
        (r"a\not<b", r"a\nless b"),
        (r"a\not>b", r"a\ngtr b"),
        (r"a\not\Vdash b", r"a\nVdash b"),
        (r"a\not\exists b", r"a\nexists b"),
        (r"a\not⊫b", r"a\nVDash b"),
        (r"a\not⊂b", "a\u{2284}b"),
        (r"a\not=\!b", r"a\neq b"),
        (r"a\not\subseteq\!b", r"a\nsubseteq b"),
        (r"a\not\epsilon b", r"a\not\epsilon b"),
        (r"a\lneq b", "a\u{2A87} b"),
        (r"a\lnsim b", "a\u{22E6} b"),
        (r"a\supsetneq b", "a\u{228B} b"),
        (r"a\lbrace b\rbrace", r"a\{ b\}"),
        (r"\left\lbrace x\right\rbrace", r"\left\{ x\right\}"),
        (r"a\lang b\rang", r"a\langle b\rangle"),
        (r"a\set{1, 2} b", r"a\left\{1, 2\right\} b"),
        (r"\left\lgroup x \right\rgroup", "\u{27EE} x \u{27EF}"),
        (r"\bigl\lgroup x \bigr\rgroup", "\u{27EE} x \u{27EF}"),
        (r"\left\ulcorner x \right\urcorner", "\u{231C} x \u{231D}"),
        (r"\left. x \middle| y \right.", r"\left. x | y \right."),
        (r"a\Set{x \mid x > 0} b", r"a\left\{x \mid x > 0\right\} b"),
        (r"\set{\frac{a}{b}}", r"\left\{\frac{a}{b}\right\}"),
        (r"\set", r"\left\{\right\}"),
        (r"a\ulcorner b", "a\u{231C} b"),
        (r"a\textdegree b", "a\u{00B0} b"),
        (r"a\degree b", "a\u{00B0} b"),
        (r"a\dollar b", r"a\text{\$} b"),
        (r"a\textbackslash b", r"a\text{\textbackslash} b"),
        (
            r"\text{a\textbackslash b}",
            r"\text{a\text{\textbackslash} b}",
        ),
        (r"a\mathellipsis b", r"a\ldots b"),
        (r"a\smallint b", r"a\int b"),
        (r"\TeX", r"\text{TeX}"),
        (r"a\textnormal{b}", r"a\text{b}"),
        (r"a\textsc{b}", r"a\text{b}"),
        (r"a\bm{b}", r"a\boldsymbol{b}"),
        (r"a\mathbbm{1}", r"a\mathbb{1}"),
        (r"a\mathnormal{b}", "a{b}"),
        (r"a\widecheck{b}", r"a\check{b}"),
        (r"a\overparen{b}", r"a\overbrace{b}"),
        (r"a\nicefrac{b}{c}", r"a\frac{b}{c}"),
        (r"a\mathop{b}", "a{b}"),
        (r"a\mathbin{b}", "a{b}"),
        (r"\operatorname*{argmax}", r"\operatorname{argmax}"),
        (r"\operatornamewithlimits{argmax}", r"\operatorname{argmax}"),
        (r"a\mathstrut b", "a b"),
        (r"a\smash[b]{x}b", "a{x}b"),
        (r"a\raisebox{1em}{x}b", "a{x}b"),
        (r"a\raisebox{1em}[0pt][0pt]{x}b", "a{x}b"),
        (r"a\pmod{m^{2}}", r"a\ (\operatorname{mod}\ m^{2})"),
        (r"a\pod{\frac{p}{q}}", r"a\ (\frac{p}{q})"),
        (r"a\kern 2pt b", r"a\hspace{2pt} b"),
        (r"a\hskip 1em b", r"a\hspace{1em} b"),
        (r"a\hskip 2em plus 1fil b", r"a\hspace{2em} b"),
        (r"a\pmod{x \And y}", r"a\ (\operatorname{mod}\ x \& y)"),
        (r"a\pod{\lneq}", "a\\ (\u{2A87})"),
        (r"a\hspace{-1em}b", r"a\hspace{-1em}b"),
        (r"a\hspace{0.5\textwidth}b", "ab"),
        (r"a\xRightarrow[b]{}c", r"a\Rightarrow c"),
        (r"a\xleftrightarrow{}c", r"a\leftrightarrow c"),
        (r"a\xmapsto{}c", r"a\mapsto c"),
        (r"\begin{rcases}a\end{rcases}", r"\begin{cases}a\end{cases}"),
        (r"\begin{aligned", r"\begin{aligned"),
        (r"3\pmod", r"3\pmod"),
        (r"3\pod", r"3\pod"),
        (
            r"\begin{smallmatrix}a\end{smallmatrix}",
            r"\begin{pmatrix}a\end{pmatrix}",
        ),
        (
            r"\begin{matrix}a\end{matrix}",
            r"\begin{pmatrix}a\end{pmatrix}",
        ),
        (
            r"\begin{eqnarray}a\end{eqnarray}",
            r"\begin{align}a\end{align}",
        ),
    ];

    /// TeX the renderer already draws, which must pass through untouched.
    const UNCHANGED: &[&str] = &[
        r"x^2",
        r"\frac{a}{b}",
        r"\sqrt[n]{x}",
        r"\sum_{i=1}^n i",
        r"\mathbb{R}",
        r"\text{if } x > 0",
        r"\left(\frac{a}{b}\right)",
        r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
        r"\left(\begin{matrix}a\end{matrix}\right)",
        r"\left\{\begin{matrix}a\end{matrix}\right\}",
        r"\begin{Bmatrix}a\end{Bmatrix}",
        r"\lvert x\rvert",
        r"a\cdot b",
        r"a\odot b",
        r"\begin{aligned}a&=b\\c&=d\end{aligned}",
    ];

    /// Every command Anki renders that the renderer used to reject.
    const ANKI_CORPUS: &[&str] = &[
        r"a\space b",
        r"a\nobreakspace b",
        r"a\thinspace b",
        r"a\medspace b",
        r"a\thickspace b",
        r"a\enspace b",
        r"a\enskip b",
        r"a\negthinspace b",
        r"a\negmedspace b",
        r"a\negthickspace b",
        r"a\hspace{1em}b",
        r"a\hspace*{1em}b",
        r"a\hskip{1em}b",
        r"a\kern{1em}b",
        r"a\kern 2pt b",
        r"a\hspace{-1em}b",
        r"a\hspace{0.5\textwidth}b",
        r"a\mkern{18mu}b",
        r"a\mkern-3mu b",
        r"a\mspace{18mu}b",
        r"a\hfill b",
        r"x\!y",
        r"3\bmod 4",
        r"3\mod 4",
        r"3\pmod{4}",
        r"3\pod{4}",
        r"x\pmod 5",
        r"a\And b",
        r"a\smallsetminus b",
        r"a\nin b",
        r"a\not\subseteq b",
        r"a\not\subset b",
        r"a\not=b",
        r"a\not\Vdash b",
        r"a\not\exists b",
        r"a\not⊫b",
        r"a\not=\!b",
        r"a\not\equiv b",
        r"a\not\prec b",
        r"a\not\leftarrow b",
        r"a\nequiv b",
        r"a\nleqq b",
        r"a\ngeqq b",
        r"a\nsubseteqq b",
        r"a\nsupseteqq b",
        r"a\npreceq b",
        r"a\nsucceq b",
        r"a\napprox b",
        r"a\thicksim b",
        r"a\thickapprox b",
        r"a\varpropto b",
        r"a\supsetneq b",
        r"a\lneq b",
        r"a\gneq b",
        r"a\lneqq b",
        r"a\gneqq b",
        r"a\lnsim b",
        r"a\gnsim b",
        r"a\lnapprox b",
        r"a\gnapprox b",
        r"a\precneqq b",
        r"a\succneqq b",
        r"a\precnsim b",
        r"a\succnsim b",
        r"a\precnapprox b",
        r"a\succnapprox b",
        r"a\lbrace b\rbrace c",
        r"a\lbrack b\rbrack c",
        r"a\lparen b\rparen c",
        r"a\lang b\rang c",
        r"\set{1, 2, 3}",
        r"\left\lgroup x \right\rgroup",
        r"\left\ulcorner x \right\urcorner",
        r"\left\lmoustache x \right\rmoustache",
        r"\left. x \middle| y \right.",
        r"\Set{x \mid x > 0}",
        r"\left\lbrace x\right\rbrace",
        r"a\ulcorner b\urcorner c",
        r"a\llcorner b\lrcorner c",
        r"a\copyright b",
        r"a\circledR b",
        r"a\yen b",
        r"a\pounds b",
        r"a\cent b",
        r"a\dollar b",
        r"a\degree b",
        r"a\textdegree b",
        r"a\textpm b",
        r"a\textbar b",
        r"a\textbraceleft b",
        r"a\textbackslash b",
        r"a\textasciitilde b",
        r"\text{a\textbackslash b}",
        r"\text{a\textasciitilde b}",
        r"a\mathellipsis b",
        r"a\vcentcolon b",
        r"a\smallint b",
        r"a\intop_0^1 b",
        r"\TeX",
        r"\LaTeX",
        r"a\textnormal{b}",
        r"a\textup{b}",
        r"a\textsl{b}",
        r"a\textsc{b}",
        r"a\bm{b}",
        r"a\mathbfit{b}",
        r"a\mathbbm{1}",
        r"a\mathbold{b}",
        r"a\mathnormal{b}",
        r"\operatornamewithlimits{argmax}",
        r"\operatorname*{argmax}_x",
        r"a\widecheck{b}",
        r"a\utilde{b}",
        r"a\overparen{b}",
        r"a\underparen{b}",
        r"a\nicefrac{b}{c}",
        r"a\sfrac{b}{c}",
        r"a\mathop{b}",
        r"a\mathbin{+}b",
        r"a\mathrel{=}b",
        r"a\mathord{b}",
        r"a\mathopen{(}b",
        r"a\mathclose{)}b",
        r"a\mathpunct{,}b",
        r"a\mathinner{b}",
        r"a\mathstrut b",
        r"a\mathllap{b}",
        r"a\mathrlap{b}",
        r"a\mathclap{b}",
        r"a\llap{b}",
        r"a\rlap{b}",
        r"a\clap{b}",
        r"a\smash{x}b",
        r"a\smash[b]{x}b",
        r"a\raisebox{1em}{x}b",
        r"a\raisebox{1em}[0pt][0pt]{x}b",
        r"a\pmod{m^{2}}",
        r"a\pod{\frac{p}{q}}",
        r"a\pmod m",
        r"a\textasciitilde b",
        r"\text{a\textbackslash b}",
        r"\text{a\textasciitilde b}",
        r"a\kern 2pt b",
        r"a\hspace{-1em}b",
        r"a\hspace{0.5\textwidth}b",
        r"a\hskip 1em b",
        r"a\hskip 2em plus 1fil b",
        r"a\pmod{x \And y}",
        r"a\pod{\lneq}",
        r"\mathop{\rm lcm}(a, b)",
        r"a\xleftrightarrow[b]{}c",
        r"a\xLeftarrow[b]{}c",
        r"a\xLeftrightarrow[b]{}c",
        r"a\xRightarrow[b]{}c",
        r"a\xmapsto[b]{}c",
        r"a\xhookleftarrow[b]{}c",
        r"a\xrightharpoonup[b]{}c",
        r"a\xrightharpoondown[b]{}c",
        r"a\xleftharpoonup[b]{}c",
        r"a\xleftharpoondown[b]{}c",
        r"\begin{rcases}a&x>0\end{rcases}",
        r"\begin{drcases}a&x>0\end{drcases}",
        r"\begin{smallmatrix}a&b\end{smallmatrix}",
        r"\begin{eqnarray}a&=&b\end{eqnarray}",
    ];

    #[test]
    fn anki_commands_are_rewritten_for_the_renderer() {
        for (source, expected) in REWRITTEN {
            assert_eq!(&for_renderer(source), expected, "{source}");
        }
    }

    #[test]
    fn renderable_math_is_left_alone() {
        for source in UNCHANGED {
            assert_eq!(&for_renderer(source), source, "{source}");
        }
    }

    #[test]
    fn every_anki_command_now_renders() {
        let renderer = Renderer {
            font: MathFont::stix_two_math().expect("math font"),
            em: Dim::parse("12.0"),
        };
        for source in ANKI_CORPUS {
            renderer.check(source);
        }
    }

    /// The card view's typesetter, held to one size.
    struct Renderer {
        font: MathFont,
        em: Dim,
    }

    impl Renderer {
        fn check(&self, source: &str) {
            let latex = for_renderer(source);
            let failure = self.try_render(&latex).err();
            assert!(failure.is_none(), "{source}: {latex}: {failure:?}");
        }

        fn try_render(&self, latex: &str) -> Result<(), String> {
            let ast = parse(latex).map_err(|error| error.to_string())?;
            let boxed = layout_with_em_size_pt(
                &ast,
                &self.font,
                MathStyle::Text,
                &self.em,
            )
            .map_err(|error| error.to_string())?;
            assert!(boxed.width > Dim::zero(), "{latex}: no width");
            let options = PngOptions {
                font_size_pt: self.em.clone(),
                dpi: Dim::from_i64(288),
                color: Color::rgb(u8::MAX, u8::MAX, u8::MAX),
                background: PngBackground::Transparent,
                display: false,
            };
            let png = render_png(&boxed, &self.font, &options)
                .map_err(|error| error.to_string())?;
            assert!(!png.is_empty(), "{latex}: no pixels");
            Ok(())
        }
    }

    // Every row of the negation table, under every spelling of its
    // relation, separator, and suffix (91678a00).
    fn negation_spellings(relation: char) -> Vec<String> {
        use crate::glyphs::commands;
        use crate::glyphs::mathjax_glyph;

        let mut spellings = vec![relation.to_string()];
        spellings.extend(
            commands()
                .filter(|name| mathjax_glyph(name) == Some(relation))
                .map(|name| format!("\\{name}")),
        );
        spellings
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one negation case needs its row, spelling, separator, and suffix"
    )]
    fn check_negation(
        relation: char,
        expected: &str,
        spelling: &str,
        sep: &str,
        suffix: &str,
    ) {
        let source = format!("a\\not{sep}{spelling}{suffix}");
        // A control word always gains its terminating space. An input space
        // is consumed and then re-added, so only a non-space suffix changes.
        // A trailing `\!` is spacing the rewrite drops.
        let tail = suffix.strip_prefix("\\!").unwrap_or(suffix);
        let gap = if expected.starts_with('\\') && !tail.starts_with(' ') {
            " "
        } else {
            ""
        };
        let want = format!("a{expected}{gap}{tail}");
        assert_eq!(
            &for_renderer(&source),
            &want,
            "{source} (relation {relation:?})"
        );
    }

    fn check_negation_spellings(
        relation: char,
        expected: &str,
        spellings: &[String],
    ) {
        for spelling in spellings {
            apply_negation_combos(relation, expected, spelling);
        }
    }

    fn apply_negation_combos(relation: char, expected: &str, spelling: &str) {
        const COMBOS: [(&str, &str); 6] = [
            ("", " b"),
            ("", "+b"),
            ("", "\\!b"),
            (" ", " b"),
            (" ", "+b"),
            (" ", "\\!b"),
        ];
        for (sep, suffix) in COMBOS {
            check_negation(relation, expected, spelling, sep, suffix);
        }
    }

    #[test]
    fn every_negated_relation_draws_as_its_table_entry() {
        for (relation, expected) in super::NEGATED {
            check_negation_spellings(
                *relation,
                expected,
                &negation_spellings(*relation),
            );
        }
        // Hand-spelled aliases never emit a struck relation.
        for alias in [
            "nequiv",
            "nleqq",
            "ngeqq",
            "nsubseteqq",
            "nsupseteqq",
            "npreceq",
            "nsucceq",
            "napprox",
        ] {
            let out = for_renderer(&format!("a\\{alias} b"));
            assert!(!out.contains("\\not"), "{alias}: {out}");
        }
        // An unmapped relation keeps its source.
        assert_eq!(for_renderer(r"a\not\epsilon b"), r"a\not\epsilon b");
        // A few table entries pinned independently of the table itself.
        assert_eq!(for_renderer(r"a\not\mid b"), r"a\nmid b");
        assert_eq!(for_renderer(r"a\not\parallel b"), r"a\nparallel b");
        assert_eq!(for_renderer(r"a\not\cong b"), r"a\ncong b");
    }

    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;

    // Composed fragments still render, and rewriting settles in one pass
    // (781b3243 draw the Anki math the card view showed as source).
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn composed_fragments_render_and_rewriting_settles(
            start in select(vec![
                "x", "1", r"\alpha", r"\frac{a}{b}", r"\sqrt{x}", "x^{2}",
                r"\set{1, 2}", r"\pmod{m}",
            ]),
            steps in vec(
                (
                    0u32..3,
                    select(vec![
                        "y", "2", r"\beta", r"\frac{c}{d}", r"\sqrt{y}",
                    ]),
                    select(vec![" ", "", "+"]),
                ),
                0..3,
            ),
        ) {
            let mut source = start.to_owned();
            for (action, atom, sep) in &steps {
                // A letter right after a control word joins its name, so
                // `\alpha` followed by `y` needs the space TeX uses to end
                // the command. That spelling is malformed input, not a
                // fragment the rewrite must rescue.
                let trailing_word = source
                    .trim_end_matches(|character: char| character.is_ascii_alphabetic());
                let ends_in_control_word = trailing_word.len() < source.len()
                    && trailing_word.ends_with('\\');
                let separator = if sep.is_empty() && ends_in_control_word && atom.starts_with(|character: char| character.is_ascii_alphabetic()) {
                    " "
                } else {
                    *sep
                };
                source = match action {
                    0 => format!("{source}{separator}{atom}"),
                    1 => format!("\\frac{{{source}}}{{{atom}}}"),
                    _ => format!("\\pmod{{{source}}}"),
                };
            }
            let renderer = Renderer {
                font: MathFont::stix_two_math().expect("math font"),
                em: Dim::parse("12.0"),
            };
            let latex = for_renderer(&source);
            let failure = renderer.try_render(&latex).err();
            prop_assert!(failure.is_none(), "{source}: {latex}: {failure:?}");
            prop_assert_eq!(for_renderer(&latex), latex, "{}", source);
        }

        /// Rewriting is total: no input string makes it panic (the fallback
        /// keeps the source instead of failing the card).
        #[test]
        fn for_renderer_never_panics_on_arbitrary_text(
            chars in vec(
                select(vec![
                    'a', '\\', '{', '}', '(', ')', '^', '_', '$', ' ', '1', '¢',
                ]),
                0..60,
            )
        ) {
            let text: String = chars.iter().collect();
            let _ = for_renderer(&text);
            let _ = for_renderer(&for_renderer(&text));
        }
    }
}
