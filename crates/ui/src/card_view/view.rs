//! Drawing one prepared card body with Rune elements.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use rune::color::srgb_encode;
use rune::text::Span;
use rune::{
    Color, Cx, El, Link, LinkPaint, TextStyle, Tx, col, rich, row, text,
};

use crate::card_view::{
    content::{
        CardBlock, CodeSpan, MathKind, Side, TextRun, TextSpan, TextSpanKind,
        TokenKind,
    },
    markup::blocks::card_blocks,
    math,
    media::media_column,
    metrics::{image_height, occlusion_image_height},
    occlusion::occlusion_media,
    render::Rendered,
    runs::{prepare_blocks, split_lines},
    typing::{self, Token, Typing},
};
use crate::{
    app::State as AppState,
    theme::{Bordered, Palette, Rounding},
};

/// Draws one prepared card body. `stage_height` is the room the reviewer gives
/// the card, and `reveal` draws occlusion masks as revealed. Every line gets
/// the stage's inner width, so wide math shrinks instead of being clipped at
/// the sides.
#[must_use]
pub fn view(
    state: &AppState,
    rendered: &Rendered,
    stage_height: f32,
    reveal: bool,
    _cx: &mut Cx<AppState>,
) -> El {
    let colors = state.colors();
    let size = if rendered.text_size > 0.0 {
        rendered.text_size
    } else if rendered.side == Side::Question {
        48.0
    } else {
        32.0
    };
    let height = image_height(300.0);
    let stage_width = (crate::theme::stage_width(state.width)
        - 2.0 * crate::theme::STAGE_PADDING.px())
    .max(0.0);
    let media_width = (state.width
        - 2.0 * (crate::theme::PAGE_X.px() + crate::theme::STAGE_PADDING.px()))
    .clamp(0.0, 520.0);
    let answer = rendered.side == Side::Answer;
    let night = srgb_encode(colors.base.r) <= 0.5;
    let base = rendered.css.card_color(night).unwrap_or(if answer {
        colors.mauve
    } else {
        colors.text
    });
    let mut body = col().w_full().gap_by(Space::GROUP).color(base);
    body = match rendered.css.align {
        rune::Align::Start => body.items_start(),
        rune::Align::End => body.items_end(),
        rune::Align::Center => body.items_center(),
    };
    if let Some(image) = &rendered.occlusion
        && !rendered.masks.is_empty()
    {
        body = body.child(occlusion_media(
            state,
            rendered,
            image,
            colors,
            occlusion_image_height(stage_height),
            stage_width,
            reveal,
        ));
    }
    let rest = rendered
        .media
        .iter()
        .filter(|media| Some(*media) != rendered.occlusion.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    if !rest.is_empty() {
        body =
            body.child(media_column(state, &rest, colors, height, media_width));
    }
    for part in body_parts(
        state,
        rendered,
        base,
        TextStyle::new(size, 400.0),
        stage_width,
    ) {
        body = body.child(part);
    }
    body
}

/// One element per drawn line or code block of a prepared body, without media.
///
/// Each expression shrinks as a whole when it would pass `max_width`, so it
/// stays inside the surface the body is drawn on. A code block keeps its own
/// width.
#[must_use]
pub fn body_parts(
    state: &AppState,
    rendered: &Rendered,
    base: Color,
    style: TextStyle,
    max_width: f32,
) -> Vec<El> {
    let mut parts = Vec::new();
    let night = srgb_encode(state.colors().base.r) <= 0.5;
    let cloze_color = rendered.css.cloze_color(night);
    let base = rendered.css.card_color(night).unwrap_or(base);
    let align = rendered.css.align;
    if rendered.blocks.is_empty() {
        for line in text_lines(rendered) {
            if !draws(&line, |run| {
                (&run.text, &run.source, run.background, run.link.as_deref())
            }) {
                continue;
            }
            parts.push(runs_line(
                state,
                &line,
                &rendered.math,
                base,
                style,
                max_width,
                align,
                cloze_color,
            ));
        }
        return parts;
    }
    let colors = state.colors();
    for content in &rendered.blocks {
        match content {
            CardBlock::Text(lines) => {
                for line in lines {
                    if !draws(&line.spans, |span| {
                        (
                            &span.text,
                            &span.source,
                            span.background,
                            span.link.as_deref(),
                        )
                    }) {
                        continue;
                    }
                    parts.push(spans_line(
                        state,
                        &line.spans,
                        &rendered.math,
                        base,
                        style,
                        max_width,
                        align,
                        cloze_color,
                    ));
                }
            }
            CardBlock::Code { language, lines } => parts.push(code_block(
                language.as_deref(),
                lines,
                colors,
                style.size,
            )),
        }
    }
    parts
}

/// Whether a line of a prepared body draws any ink, given its pieces.
///
/// Template markup and blank lines leave lines that hold only whitespace. HTML
/// collapses them, and the stage measures the body without them, so drawing
/// them would add a row the reviewer can scroll into for nothing. A background
/// or a link still inks the line, so those keep it.
fn draws<T>(
    pieces: &[T],
    parts: impl Fn(&T) -> (&str, &str, Option<Color>, Option<&str>),
) -> bool {
    pieces.iter().any(|part| {
        let (written, source, background, link) = parts(part);
        !written.trim().is_empty()
            || !source.trim().is_empty()
            || background.is_some()
            || link.is_some()
    })
}

/// The box Anki draws where a `{{type:Field}}` filter was, holding `content`.
///
/// The reviewer fills it with a text field; the add-card preview shows an
/// empty one so authors see the card's shape. Its focus line is drawn just
/// inside the box, like the other text fields, so the stage's width does not
/// clip it at the sides.
#[must_use]
pub fn typing_box(state: &AppState, width: f32, content: El) -> El {
    let colors = state.colors();
    col()
        .key("typeans-box")
        .w(width)
        .h(56.0)
        .fill(colors.mantle)
        .rounded(Rounding::Control)
        .rim(colors.surface1)
        .border_layout()
        .focus_within_ring(1.0, -1.0, colors.mauve)
        .center_y()
        .child(content)
}

/// Anki's comparison of a typed answer with the expected one: what was typed,
/// then the expected answer, each character marked as matched or not.
#[must_use]
pub fn typing_comparison(
    state: &AppState,
    typing: &Typing,
    typed: &str,
    width: f32,
) -> El {
    let colors = state.colors();
    let style = TextStyle::new(20.0, 400.0).mono();
    let compared = typing::compare(typing, typed);
    let mut block = col()
        .key("typeans-comparison")
        .w(width)
        .items_center()
        .gap_by(Space::INLINE);
    if let Some(typed) = &compared.typed {
        block = block
            .child(tokens_line(typed, "typeans-typed", style, colors))
            .child(
                text("\u{2193}")
                    .font(TextStyle::new(16.0, 400.0))
                    .color(colors.overlay),
            );
    }
    if compared.typed.is_some() {
        block = block.tip(
            "Your answer first, then the expected answer. Green matches. Red is wrong. Grey was missing.",
        );
    }
    block.child(tokens_line(
        &compared.expected,
        "typeans-expected",
        style,
        colors,
    ))
}

fn tokens_line(
    tokens: &[Token],
    key: &str,
    style: TextStyle,
    colors: Palette,
) -> El {
    let mut content = String::new();
    let mut ranges = Vec::new();
    for token in tokens {
        let start = content.len();
        content.push_str(&token.text);
        let end = content.len();
        if start == end {
            continue;
        }
        ranges.push(
            Span::new(start, end).color(typing_color(token.kind, colors)),
        );
    }
    rich(content, ranges)
        .key(key)
        .font(style)
        .color(colors.text)
        .wrap_anywhere()
        .w_full()
        .align(rune::Align::Center)
}

fn typing_color(kind: typing::TokenKind, colors: Palette) -> Color {
    match kind {
        typing::TokenKind::Plain => colors.text,
        typing::TokenKind::Good => colors.green,
        typing::TokenKind::Bad => colors.red,
        typing::TokenKind::Missed => colors.overlay,
    }
}

fn text_lines(card: &Rendered) -> Vec<Vec<TextRun>> {
    if card.runs.is_empty() {
        return card
            .text
            .lines()
            .map(|line| {
                vec![TextRun {
                    text: line.to_owned(),
                    ..Default::default()
                }]
            })
            .collect();
    }
    split_lines(&card.runs)
}

fn runs_line(
    state: &AppState,
    runs: &[TextRun],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
    align: rune::Align,
    cloze_color: Option<Color>,
) -> El {
    let colors = state.colors();
    let styled = runs
        .iter()
        .map(|run| {
            let link = run.link.as_deref();
            SpanStyle {
                text: run.text.as_str(),
                color: if run.cloze_active {
                    cloze_color.unwrap_or_else(|| {
                        span_color(run.foreground, link, base, colors)
                    })
                } else {
                    span_color(run.foreground, link, base, colors)
                },
                background: run.background,
                source: run.source.as_str(),
                kind: run.kind,
                math: run.math,
                code: run.code,
                bold: run.bold,
                italic: run.italic,
                underline: run.underline,
                strikethrough: run.strikethrough,
                link,
            }
        })
        .collect::<Vec<_>>();
    styled_line(state, &styled, prepared, base, style, max_width, align)
}

fn spans_line(
    state: &AppState,
    spans: &[TextSpan],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
    align: rune::Align,
    cloze_color: Option<Color>,
) -> El {
    let colors = state.colors();
    let styled = spans
        .iter()
        .map(|span| {
            let link = span.link.as_deref();
            SpanStyle {
                text: span.text.as_str(),
                color: if span.cloze_active {
                    cloze_color.unwrap_or_else(|| {
                        span_color(span.foreground, link, base, colors)
                    })
                } else {
                    span_color(span.foreground, link, base, colors)
                },
                background: span.background,
                source: span.source.as_str(),
                kind: span.math_kind,
                math: span.math,
                code: span.kind == TextSpanKind::Code,
                bold: span.bold,
                italic: span.italic,
                underline: span.underline,
                strikethrough: span.strikethrough,
                link,
            }
        })
        .collect::<Vec<_>>();
    styled_line(state, &styled, prepared, base, style, max_width, align)
}

/// Draws one note field with the same markup and math pipeline as a card body,
/// keeping every expression inside `max_width`.
#[must_use]
pub fn field_view(
    state: &AppState,
    source: &str,
    key: String,
    style: TextStyle,
    base: Color,
    max_width: f32,
) -> El {
    let mut preparer = math::MathPreparer::default();
    let mut blocks = card_blocks(source);
    prepare_blocks(&mut blocks, Some(&mut preparer));
    let typeset = preparer.finish();
    let colors = state.colors();
    let mut body = col().w_full();
    let mut text_key = Some(key.clone());
    let mut math_index = 0usize;

    for block in blocks {
        match block {
            CardBlock::Text(lines) => {
                for line in lines {
                    let has_math = line
                        .spans
                        .iter()
                        .any(|span| span.math && !span.source.is_empty());
                    let mut line_el = row().w_full().flex_wrap().items_start();
                    let mut content = String::new();
                    let mut ranges = Vec::new();
                    let mut anchors = Vec::new();
                    let mut strikes: Vec<(usize, usize, Option<Color>)> =
                        Vec::new();
                    for span in line.spans {
                        let link = span.link.as_deref();
                        let styled = SpanStyle {
                            text: span.text.as_str(),
                            color: span_color(
                                span.foreground,
                                link,
                                base,
                                colors,
                            ),
                            background: span.background,
                            source: span.source.as_str(),
                            kind: span.math_kind,
                            math: span.math,
                            code: span.kind == TextSpanKind::Code,
                            bold: span.bold,
                            italic: span.italic,
                            underline: span.underline,
                            strikethrough: span.strikethrough,
                            link,
                        };
                        if styled.math && !styled.source.is_empty() {
                            if !content.is_empty() {
                                line_el = line_el.child(field_text(
                                    &content,
                                    &ranges,
                                    &anchors,
                                    &strikes,
                                    style,
                                    base,
                                    has_math,
                                    colors,
                                    &mut text_key,
                                ));
                                content.clear();
                                ranges.clear();
                                anchors.clear();
                                strikes.clear();
                            }
                            line_el = line_el.child(
                                math::fitted_element(
                                    state.images.as_ref(),
                                    &typeset,
                                    styled.source,
                                    styled.kind,
                                    styled.color,
                                    style,
                                    max_width,
                                )
                                .key(format!("{key}-math-{math_index}")),
                            );
                            math_index = math_index.saturating_add(1);
                        } else {
                            push_span_range(
                                &mut content,
                                &mut ranges,
                                &mut anchors,
                                &mut strikes,
                                &styled,
                            );
                        }
                    }
                    if !content.is_empty() {
                        line_el = line_el.child(field_text(
                            &content,
                            &ranges,
                            &anchors,
                            &strikes,
                            style,
                            base,
                            has_math,
                            colors,
                            &mut text_key,
                        ));
                    }
                    body = body.child(line_el);
                }
            }
            CardBlock::Code { language, lines } => {
                body = body.child(code_block(
                    language.as_deref(),
                    &lines,
                    colors,
                    style.size,
                ));
            }
        }
    }
    if let Some(key) = text_key {
        body = body.key(key);
    }
    body
}

/// One run of a field's text. A word with no break of its own, such as a deck
/// path, is split so the line stays inside the box that holds the field.
#[expect(
    clippy::too_many_arguments,
    reason = "one run's text, face, palette, and place"
)]
fn field_text(
    content: &str,
    ranges: &[Span],
    links: &[Link],
    strikes: &[(usize, usize, Option<Color>)],
    style: TextStyle,
    base: Color,
    inline_math: bool,
    colors: Palette,
    key: &mut Option<String>,
) -> El {
    let mut el = rich(content.to_owned(), ranges.to_vec())
        .strikes(strikes.iter().copied())
        .font(style)
        .color(base)
        .wrap_anywhere();
    el = if inline_math {
        el.shrink()
    } else {
        el.w_full()
    };
    if let Some(value) = key.take() {
        el = el.key(value);
    }
    linked(el, links, colors)
}

struct SpanStyle<'a> {
    text: &'a str,
    color: Color,
    background: Option<Color>,
    source: &'a str,
    kind: MathKind,
    math: bool,
    code: bool,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    link: Option<&'a str>,
}

/// The ink a span draws in: its own, the link color inside an anchor, or the
/// body's.
fn span_color(
    foreground: Option<Color>,
    link: Option<&str>,
    base: Color,
    colors: Palette,
) -> Color {
    let fallback = if link.is_some() { colors.blue } else { base };
    foreground.unwrap_or(fallback)
}

/// Makes each link pressable, opening its address in the system's browser.
fn linked(mut el: El, links: &[Link], colors: Palette) -> El {
    if links.is_empty() {
        return el;
    }
    let hover = LinkPaint::new().color(colors.mauve).underline(colors.mauve);
    for link in links {
        el = el.link(link.clone().hover(hover));
    }
    el.on_link(|_: &mut AppState, target: &str, tx: &mut Tx| {
        let _ = tx.open_url(target);
    })
}

/// Builds one centered line, grouping plain spans into one rich text element.
fn styled_line(
    state: &AppState,
    spans: &[SpanStyle<'_>],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
    align: rune::Align,
) -> El {
    let colors = state.colors();
    if !spans
        .iter()
        .any(|span| span.math && !span.source.is_empty())
    {
        let (content, ranges, links, strikes) = plain_ranges(spans);
        if content.is_empty() {
            return row().w_full();
        }
        return linked(
            rich(content, ranges)
                .strikes(strikes)
                .font(style)
                .color(base)
                .wrap_anywhere()
                .w_full()
                .align(align),
            &links,
            colors,
        );
    }
    let mut line = row().w_full().flex_wrap().gap_by(Space::NONE).items_start();
    line = match align {
        rune::Align::Start => line.justify_start(),
        rune::Align::End => line.justify_end(),
        rune::Align::Center => line.justify_center(),
    };
    let mut content = String::new();
    let mut ranges: Vec<Span> = Vec::new();
    let mut links = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    for span in spans {
        if span.math && !span.source.is_empty() {
            if !content.is_empty() {
                line = line.child(rich_text(
                    &content, &ranges, &links, &strikes, style, base, colors,
                    align,
                ));
                content.clear();
                ranges.clear();
                links.clear();
                strikes.clear();
            }
            line = line.child(math::fitted_element(
                state.images.as_ref(),
                prepared,
                span.source,
                span.kind,
                span.color,
                style,
                max_width,
            ));
            continue;
        }
        push_span_range(
            &mut content,
            &mut ranges,
            &mut links,
            &mut strikes,
            span,
        );
    }
    if !content.is_empty() {
        line = line.child(rich_text(
            &content, &ranges, &links, &strikes, style, base, colors, align,
        ));
    }

    line
}

fn push_span_range(
    content: &mut String,
    ranges: &mut Vec<Span>,
    links: &mut Vec<Link>,
    strikes: &mut Vec<(usize, usize, Option<Color>)>,
    span: &SpanStyle<'_>,
) {
    let start = content.len();
    content.push_str(span.text);
    let end = content.len();
    if start == end {
        return;
    }
    let mut range = Span::new(start, end).color(span.color);
    if span.code {
        range = range.mono();
    }
    if span.bold {
        range = range.bold();
    }
    if span.italic {
        range = range.italic();
    }
    if span.underline {
        range = range.underline(span.color);
    }
    if span.strikethrough {
        strikes.push((start, end, Some(span.color)));
    }
    if span.math {
        range = range.italic();
    }
    if let Some(background) = span.background {
        range = range.bg(background, 2.0);
    }
    if let Some(href) = span.link {
        range = range.underline(span.color);
        links.push(Link::new(start..end, href).href(href));
    }
    ranges.push(range);
}

fn plain_ranges(
    spans: &[SpanStyle<'_>],
) -> (
    String,
    Vec<Span>,
    Vec<Link>,
    Vec<(usize, usize, Option<Color>)>,
) {
    let mut content = String::new();
    let mut ranges = Vec::new();
    let mut links = Vec::new();
    let mut strikes = Vec::new();
    for span in spans {
        push_span_range(
            &mut content,
            &mut ranges,
            &mut links,
            &mut strikes,
            span,
        );
    }
    (content, ranges, links, strikes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one rich run's text, face, links, and place"
)]
fn rich_text(
    content: &str,
    ranges: &[Span],
    links: &[Link],
    strikes: &[(usize, usize, Option<Color>)],
    style: TextStyle,
    base: Color,
    colors: Palette,
    align: rune::Align,
) -> El {
    linked(
        rich(content.to_owned(), ranges.to_vec())
            .strikes(strikes.iter().copied())
            .font(style)
            .color(base)
            .wrap_anywhere()
            .shrink()
            .align(align),
        links,
        colors,
    )
}

fn code_block(
    language: Option<&str>,
    lines: &[Vec<CodeSpan>],
    colors: Palette,
    size: f32,
) -> El {
    let code_size = (size * 0.68).clamp(13.0, 24.0);
    let background = if srgb_encode(colors.base.r) > 0.5 {
        colors.mantle
    } else {
        colors.crust
    };
    let font = TextStyle::new(code_size, 400.0).mono();
    let mut block = col()
        .w_full()
        .gap_by(Space::INLINE)
        .pad(Space::GROUP)
        .rounded(Rounding::Control)
        .fill(background)
        .rim(colors.surface1);
    if let Some(language) = language.filter(|value| !value.is_empty()) {
        block = block.child(
            text(language.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(colors.overlay),
        );
    }
    for line in lines {
        let mut content = String::new();
        let mut ranges = Vec::new();
        for span in line {
            let start = content.len();
            content.push_str(&span.text);
            let end = content.len();
            if start != end {
                ranges.push(
                    Span::new(start, end).color(token_color(span.kind, colors)),
                );
            }
        }
        if content.is_empty() {
            content.push(' ');
        }
        block = block.child(rich(content, ranges).font(font).nowrap());
    }
    block
}

fn token_color(kind: TokenKind, colors: Palette) -> Color {
    match kind {
        TokenKind::Plain => colors.text,
        TokenKind::Comment => colors.overlay,
        TokenKind::Keyword => colors.mauve,
        TokenKind::Type => colors.blue,
        TokenKind::Function => colors.teal,
        TokenKind::String => colors.green,
        TokenKind::Number => colors.peach,
        TokenKind::Operator => colors.red,
        TokenKind::Punctuation => colors.subtext,
    }
}
