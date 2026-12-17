use crate::components::Tip;
use crate::theme::{
    Bordered, PAGE_X, Pad, Palette, Rounding, STAGE_PADDING, Space, stage_width,
};
use rune::color::srgb_encode;
use rune::text::Span;
use rune::{
    Align, Color, El, Link, LinkPaint, TextStyle, Tx, col, rich, row, text,
};

use crate::app::State as AppState;
use crate::card_view::{
    content::{
        CardBlock, CardLine, CodeSpan, MathKind, Side, TextEffects, TextRun,
        TextSpan, TextSpanKind, TokenKind,
    },
    markup::blocks::card_blocks,
    math,
    media::MediaView,
    metrics::{image_height, occlusion_image_height},
    occlusion::OcclusionView,
    render::Rendered,
    runs::{prepare_blocks, split_lines},
    typing::{self, Token, Typing},
};

pub struct StageView<'a> {
    state: &'a AppState,
    rendered: &'a Rendered,
    stage_height: f32,
    reveal: bool,
}

impl<'a> StageView<'a> {
    #[must_use]
    pub const fn new(state: &'a AppState, rendered: &'a Rendered) -> Self {
        Self {
            state,
            rendered,
            stage_height: 0.0,
            reveal: false,
        }
    }

    #[must_use]
    pub const fn stage(mut self, stage_height: f32, reveal: bool) -> Self {
        self.stage_height = stage_height;
        self.reveal = reveal;
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.state.colors();
        let size = stage_font_size(self.rendered);
        let column_width =
            (stage_width(self.state.width) - 2.0 * STAGE_PADDING.px()).max(0.0);
        let base = stage_base(self.rendered, colors);
        let align = self.rendered.css.align;
        let mut body = aligned_col(base, align);
        body = self.media(body, colors);
        let parts = BodyView::new(self.state, self.rendered)
            .font(TextStyle::new(size, 400.0))
            .width(column_width)
            .parts();
        for part in parts {
            body = body.child(part);
        }
        body
    }

    fn media(&self, mut body: El, colors: Palette) -> El {
        let rendered = self.rendered;
        let column_width =
            (stage_width(self.state.width) - 2.0 * STAGE_PADDING.px()).max(0.0);
        if let Some(image) = &rendered.occlusion
            && !rendered.masks.is_empty()
        {
            body = body.child(
                OcclusionView::new(self.state, rendered, colors)
                    .media(image)
                    .size(
                        occlusion_image_height(self.stage_height),
                        column_width,
                    )
                    .reveal(self.reveal)
                    .build(),
            );
        }
        let rest = rendered
            .media
            .iter()
            .filter(|media| Some(*media) != rendered.occlusion.as_ref())
            .cloned()
            .collect::<Vec<_>>();
        if rest.is_empty() {
            return body;
        }
        body.child(
            MediaView::new(self.state, colors)
                .size(image_height(300.0), media_width(self.state.width))
                .column(&rest),
        )
    }
}

fn stage_font_size(rendered: &Rendered) -> f32 {
    if rendered.text_size > 0.0 {
        rendered.text_size
    } else if rendered.side == Side::Question {
        48.0
    } else {
        32.0
    }
}

fn stage_base(rendered: &Rendered, colors: Palette) -> Color {
    let answer = rendered.side == Side::Answer;
    let night = srgb_encode(colors.base.r) <= 0.5;
    rendered.css.card_color(night).unwrap_or(if answer {
        colors.mauve
    } else {
        colors.text
    })
}

fn media_width(viewport: f32) -> f32 {
    (viewport - 2.0 * (PAGE_X.px() + STAGE_PADDING.px())).clamp(0.0, 520.0)
}

fn aligned_col(base: Color, align: Align) -> El {
    let body = col().w_full().gap_by(Space::GROUP).color(base);
    match align {
        Align::Start => body.items_start(),
        Align::End => body.items_end(),
        Align::Center => body.items_center(),
    }
}

pub struct BodyView<'a> {
    state: &'a AppState,
    rendered: &'a Rendered,
    colors: Palette,
    base: Color,
    cloze_color: Option<Color>,
    align: Align,
    style: TextStyle,
    width: f32,
}

impl<'a> BodyView<'a> {
    #[must_use]
    pub fn new(state: &'a AppState, rendered: &'a Rendered) -> Self {
        let colors = state.colors();
        let night = srgb_encode(colors.base.r) <= 0.5;
        let fallback = if rendered.side == Side::Answer {
            colors.mauve
        } else {
            colors.text
        };
        Self {
            state,
            rendered,
            colors,
            base: rendered.css.card_color(night).unwrap_or(fallback),
            cloze_color: rendered.css.cloze_color(night),
            align: rendered.css.align,
            style: TextStyle::new(32.0, 400.0),
            width: 0.0,
        }
    }

    #[must_use]
    pub const fn font(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    #[must_use]
    pub fn parts(&self) -> Vec<El> {
        if self.rendered.blocks.is_empty() {
            return self.plain_parts();
        }
        self.block_parts()
    }

    fn plain_parts(&self) -> Vec<El> {
        text_lines(self.rendered)
            .into_iter()
            .filter(|line| line.iter().any(draws_run))
            .map(|line| self.runs_line(&line))
            .collect()
    }

    fn block_parts(&self) -> Vec<El> {
        let mut parts = Vec::new();
        for content in &self.rendered.blocks {
            self.block(content, &mut parts);
        }
        parts
    }

    fn block(&self, content: &CardBlock, parts: &mut Vec<El>) {
        match content {
            CardBlock::Text(lines) => self.text_block(lines, parts),
            CardBlock::Code { language, lines } => {
                parts.push(
                    CodeBlockView::new(lines, self.colors)
                        .language(language.as_deref())
                        .size(self.style.size)
                        .build(),
                );
            }
        }
    }

    fn text_block(&self, lines: &[CardLine], parts: &mut Vec<El>) {
        parts.extend(
            lines
                .iter()
                .filter(|line| line.spans.iter().any(draws_span))
                .map(|line| self.spans_line(&line.spans)),
        );
    }

    fn runs_line(&self, runs: &[TextRun]) -> El {
        let palette = self.span_colors();
        let styled = runs
            .iter()
            .map(|run| style_run(run, palette, self.cloze_color))
            .collect::<Vec<_>>();
        self.styled_line(&styled)
    }

    const fn span_colors(&self) -> SpanColors {
        SpanColors {
            base: self.base,
            colors: self.colors,
        }
    }

    fn spans_line(&self, spans: &[TextSpan]) -> El {
        let palette = self.span_colors();
        let styled = spans
            .iter()
            .map(|span| style_text_span(span, palette, self.cloze_color))
            .collect::<Vec<_>>();
        self.styled_line(&styled)
    }

    fn styled_line(&self, spans: &[SpanStyle<'_>]) -> El {
        if !spans.iter().any(has_math_source) {
            return self.plain_line(spans);
        }
        self.math_line(spans)
    }

    fn plain_line(&self, spans: &[SpanStyle<'_>]) -> El {
        let rich = RichContent::from_spans(spans);
        if rich.is_empty() {
            return row().w_full();
        }
        rich.aligned(self, RichWidth::Full)
    }

    fn math_line(&self, spans: &[SpanStyle<'_>]) -> El {
        let mut builder = StyledLine::new(self, aligned_row(self.align));
        for span in spans {
            builder = builder.push(span);
        }
        builder.finish()
    }
}

fn aligned_row(align: Align) -> El {
    let line = row().w_full().flex_wrap().gap_by(Space::NONE).items_start();
    match align {
        Align::Start => line.justify_start(),
        Align::End => line.justify_end(),
        Align::Center => line.justify_center(),
    }
}

struct StyledLine<'v, 'a> {
    view: &'v BodyView<'a>,
    line: El,
    rich: RichContent,
}

impl<'v, 'a> StyledLine<'v, 'a> {
    const fn new(view: &'v BodyView<'a>, line: El) -> Self {
        Self {
            view,
            line,
            rich: RichContent::new(),
        }
    }

    fn push(mut self, span: &SpanStyle<'_>) -> Self {
        if has_math_source(span) {
            self = self.flush();
            self.line = self.line.child(math_element(self.view, span));
            return self;
        }
        self.rich.push(span);
        self
    }

    fn flush(mut self) -> Self {
        if self.rich.is_empty() {
            return self;
        }
        self.line = self
            .line
            .child(self.rich.aligned(self.view, RichWidth::Shrink));
        self.rich.clear();
        self
    }

    fn finish(mut self) -> El {
        self = self.flush();
        self.line
    }
}

fn math_element(view: &BodyView<'_>, span: &SpanStyle<'_>) -> El {
    math::MathView::new(
        view.state.images.as_ref(),
        &view.rendered.math,
        span.source,
    )
    .kind(span.kind)
    .color(span.color)
    .font(view.style)
    .width(view.width)
    .scale(view.state.scale)
    .build()
}

const fn has_math_source(span: &SpanStyle<'_>) -> bool {
    span.is_math() && !span.source.is_empty()
}

fn draws_run(run: &TextRun) -> bool {
    !run.text.trim().is_empty()
        || !run.source.trim().is_empty()
        || run.background.is_some()
        || run.link.is_some()
}

fn draws_span(span: &TextSpan) -> bool {
    !span.text.trim().is_empty()
        || !span.source.trim().is_empty()
        || span.background.is_some()
        || span.link.is_some()
}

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

pub struct TypingComparison<'a> {
    state: &'a AppState,
    typing: &'a Typing,
    typed: &'a str,
    width: f32,
}

impl<'a> TypingComparison<'a> {
    #[must_use]
    pub const fn new(
        state: &'a AppState,
        typing: &'a Typing,
        width: f32,
    ) -> Self {
        Self {
            state,
            typing,
            typed: "",
            width,
        }
    }

    #[must_use]
    pub const fn typed(mut self, typed: &'a str) -> Self {
        self.typed = typed;
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.state.colors();

        let compared = typing::compare(self.typing, self.typed);
        let mut block = col()
            .key("typeans-comparison")
            .w(self.width)
            .items_center()
            .gap_by(Space::INLINE);
        if let Some(typed) = &compared.typed {
            block =
                block.child(self.tokens_line(typed, "typeans-typed")).child(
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
        block.child(self.tokens_line(&compared.expected, "typeans-expected"))
    }

    fn tokens_line(&self, tokens: &[Token], key: &str) -> El {
        let colors = self.state.colors();
        let mut line = TokenLine::new(colors);
        for token in tokens {
            line.push(token);
        }
        let TokenLine {
            content, ranges, ..
        } = line;
        rich(content, ranges)
            .key(key)
            .font(TextStyle::new(20.0, 400.0).mono())
            .color(colors.text)
            .wrap_anywhere()
            .w_full()
            .align(Align::Center)
    }
}

const fn typing_color(kind: typing::TokenKind, colors: Palette) -> Color {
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

pub struct FieldView<'a> {
    state: &'a AppState,
    source: &'a str,
    style: TextStyle,
    base: Option<Color>,
    key: Option<String>,
    width: f32,
}

impl<'a> FieldView<'a> {
    #[must_use]
    pub const fn new(
        state: &'a AppState,
        source: &'a str,
        style: TextStyle,
    ) -> Self {
        Self {
            state,
            source,
            style,
            base: None,
            key: None,
            width: f32::INFINITY,
        }
    }

    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    #[must_use]
    pub const fn base(mut self, base: Color) -> Self {
        self.base = Some(base);
        self
    }

    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    #[must_use]
    pub fn build(mut self) -> El {
        let mut preparer = math::MathPreparer::default();
        let mut blocks = card_blocks(self.source);
        prepare_blocks(&mut blocks, Some(&mut preparer));
        let typeset = preparer.finish();
        let mut body = col().w_full();
        for block in &blocks {
            body = body.children(self.block(block, &typeset));
        }
        if let Some(key) = self.key.take() {
            body = body.key(key);
        }
        body
    }

    fn colors(&self) -> Palette {
        self.state.colors()
    }

    fn resolved_base(&self) -> Color {
        self.base.unwrap_or_else(|| self.colors().text)
    }

    fn block(
        &mut self,
        block: &CardBlock,
        typeset: &math::PreparedMath,
    ) -> Vec<El> {
        match block {
            CardBlock::Text(lines) => self.text_block(lines, typeset),
            CardBlock::Code { language, lines } => vec![
                CodeBlockView::new(lines, self.colors())
                    .language(language.as_deref())
                    .size(self.style.size)
                    .build(),
            ],
        }
    }

    fn text_block(
        &mut self,
        lines: &[CardLine],
        typeset: &math::PreparedMath,
    ) -> Vec<El> {
        lines
            .iter()
            .map(|line| self.text_line(&line.spans, typeset))
            .collect()
    }

    fn text_line(
        &mut self,
        spans: &[TextSpan],
        typeset: &math::PreparedMath,
    ) -> El {
        let colors = self.colors();
        let base = self.resolved_base();
        let has_math = spans
            .iter()
            .any(|span| span.is_math() && !span.source.is_empty());
        let palette = SpanColors { base, colors };
        let mut builder = FieldLine {
            state: self.state,
            typeset,
            style: self.style,
            base,
            colors,
            key: &mut self.key,
            width: self.width,
            inline_math: has_math,
            line: row().w_full().flex_wrap().items_start(),
            rich: RichContent::new(),
        };
        for span in spans {
            let styled = style_span(span, palette);
            builder = builder.push(&styled);
        }
        builder.finish()
    }
}

struct FieldLine<'a, 'k> {
    state: &'a AppState,
    typeset: &'a math::PreparedMath,
    style: TextStyle,
    base: Color,
    colors: Palette,
    key: &'k mut Option<String>,
    width: f32,
    inline_math: bool,
    line: El,
    rich: RichContent,
}

impl FieldLine<'_, '_> {
    fn push(mut self, span: &SpanStyle<'_>) -> Self {
        if has_math_source(span) {
            self = self.flush();
            self.line = self.line.child(
                math::MathView::new(
                    self.state.images.as_ref(),
                    self.typeset,
                    span.source,
                )
                .kind(span.kind)
                .color(span.color)
                .font(self.style)
                .width(self.width)
                .scale(self.state.scale)
                .build(),
            );
            return self;
        }
        self.rich.push(span);
        self
    }

    fn flush(mut self) -> Self {
        if self.rich.is_empty() {
            return self;
        }
        let width = if self.inline_math {
            RichWidth::Shrink
        } else {
            RichWidth::Full
        };
        let mut element = self.rich.field_element(&self, width);
        if let Some(key) = self.key.take() {
            element = element.key(key);
        }
        self.line = self.line.child(element);
        self.rich.clear();
        self
    }

    fn finish(mut self) -> El {
        self = self.flush();
        self.line
    }
}

trait TextRender {
    fn style(&self) -> TextStyle;
    fn base(&self) -> Color;
    fn colors(&self) -> Palette;
    fn align(&self) -> Align;
}

impl TextRender for BodyView<'_> {
    fn style(&self) -> TextStyle {
        self.style
    }

    fn base(&self) -> Color {
        self.base
    }

    fn colors(&self) -> Palette {
        self.colors
    }

    fn align(&self) -> Align {
        self.align
    }
}

impl TextRender for FieldLine<'_, '_> {
    fn style(&self) -> TextStyle {
        self.style
    }

    fn base(&self) -> Color {
        self.base
    }

    fn colors(&self) -> Palette {
        self.colors
    }

    fn align(&self) -> Align {
        Align::Start
    }
}

#[derive(Clone, Copy)]
enum RichWidth {
    Full,
    Shrink,
}

struct SpanStyle<'a> {
    text: &'a str,
    color: Color,
    background: Option<Color>,
    source: &'a str,
    kind: MathKind,
    effects: TextEffects,
    link: Option<&'a str>,
}

impl SpanStyle<'_> {
    const fn is_math(&self) -> bool {
        !matches!(self.kind, MathKind::Text)
    }
}

fn style_run(
    run: &TextRun,
    palette: SpanColors,
    cloze_color: Option<Color>,
) -> SpanStyle<'_> {
    let link = run.link.as_deref();
    let fallback = palette.color(run.foreground, link);
    let color = if run.effects.cloze {
        cloze_color.unwrap_or(fallback)
    } else {
        fallback
    };
    SpanStyle {
        text: &run.text,
        color,
        background: run.background,
        source: &run.source,
        kind: run.kind,
        effects: run.effects,
        link,
    }
}

fn style_text_span(
    span: &TextSpan,
    palette: SpanColors,
    cloze_color: Option<Color>,
) -> SpanStyle<'_> {
    let link = span.link.as_deref();
    let fallback = palette.color(span.foreground, link);
    let color = if span.effects.cloze {
        cloze_color.unwrap_or(fallback)
    } else {
        fallback
    };
    let effects = TextEffects {
        code: span.kind == TextSpanKind::Code || span.effects.code,
        ..span.effects
    };
    SpanStyle {
        text: &span.text,
        color,
        background: span.background,
        source: &span.source,
        kind: span.math_kind,
        effects,
        link,
    }
}

struct TokenLine {
    content: String,
    ranges: Vec<Span>,
    colors: Palette,
}

impl TokenLine {
    const fn new(colors: Palette) -> Self {
        Self {
            content: String::new(),
            ranges: Vec::new(),
            colors,
        }
    }

    fn push(&mut self, token: &Token) {
        let start = self.content.len();
        self.content.push_str(&token.text);
        let end = self.content.len();
        if start == end {
            return;
        }
        self.ranges.push(
            Span::new(start, end).color(typing_color(token.kind, self.colors)),
        );
    }
}

fn style_span(span: &TextSpan, palette: SpanColors) -> SpanStyle<'_> {
    let link = span.link.as_deref();
    let color = palette.color(span.foreground, link);
    let effects = TextEffects {
        code: span.kind == TextSpanKind::Code || span.effects.code,
        ..span.effects
    };
    SpanStyle {
        text: &span.text,
        color,
        background: span.background,
        source: &span.source,
        kind: span.math_kind,
        effects,
        link,
    }
}

#[derive(Clone, Copy)]
struct SpanColors {
    base: Color,
    colors: Palette,
}

impl SpanColors {
    fn color(self, foreground: Option<Color>, link: Option<&str>) -> Color {
        let fallback = if link.is_some() {
            self.colors.blue
        } else {
            self.base
        };
        foreground.unwrap_or(fallback)
    }
}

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

struct Strike {
    start: usize,
    end: usize,
    color: Option<Color>,
}

struct RichContent {
    content: String,
    ranges: Vec<Span>,
    links: Vec<Link>,
    strikes: Vec<Strike>,
}

impl RichContent {
    const fn new() -> Self {
        Self {
            content: String::new(),
            ranges: Vec::new(),
            links: Vec::new(),
            strikes: Vec::new(),
        }
    }

    fn from_spans(spans: &[SpanStyle<'_>]) -> Self {
        let mut rich = Self::new();
        for span in spans {
            rich.push(span);
        }
        rich
    }

    const fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    fn clear(&mut self) {
        self.content.clear();
        self.ranges.clear();
        self.links.clear();
        self.strikes.clear();
    }

    fn push(&mut self, span: &SpanStyle<'_>) {
        let start = self.content.len();
        self.content.push_str(span.text);
        let end = self.content.len();
        if start == end {
            return;
        }
        let mut range = Span::new(start, end).color(span.color);
        if span.effects.code {
            range = range.mono();
        }
        if span.effects.bold {
            range = range.bold();
        }
        if span.effects.italic {
            range = range.italic();
        }
        if span.effects.underline {
            range = range.underline(span.color);
        }
        if span.effects.strikethrough {
            self.strikes.push(Strike {
                start,
                end,
                color: Some(span.color),
            });
        }
        if span.is_math() {
            range = range.italic();
        }
        if let Some(background) = span.background {
            range = range.bg(background, 2.0);
        }
        if let Some(href) = span.link {
            range = range.underline(span.color);
            self.links.push(Link::new(start..end, href).href(href));
        }
        self.ranges.push(range);
    }

    fn aligned(&self, ctx: &impl TextRender, width: RichWidth) -> El {
        let base = rich(self.content.clone(), self.ranges.clone())
            .strikes(
                self.strikes
                    .iter()
                    .map(|strike| (strike.start, strike.end, strike.color)),
            )
            .font(ctx.style())
            .color(ctx.base())
            .wrap_anywhere()
            .align(ctx.align());
        let sized = match width {
            RichWidth::Full => base.w_full(),
            RichWidth::Shrink => base.shrink(),
        };
        linked(sized, &self.links, ctx.colors())
    }

    fn field_element(&self, ctx: &impl TextRender, width: RichWidth) -> El {
        let base = rich(self.content.clone(), self.ranges.clone())
            .strikes(
                self.strikes
                    .iter()
                    .map(|strike| (strike.start, strike.end, strike.color)),
            )
            .font(ctx.style())
            .color(ctx.base())
            .wrap_anywhere();
        let sized = match width {
            RichWidth::Full => base.w_full(),
            RichWidth::Shrink => base.shrink(),
        };
        linked(sized, &self.links, ctx.colors())
    }
}

struct CodeBlockView<'a> {
    lines: &'a [Vec<CodeSpan>],
    colors: Palette,
    language: Option<&'a str>,
    size: f32,
}

impl<'a> CodeBlockView<'a> {
    const fn new(lines: &'a [Vec<CodeSpan>], colors: Palette) -> Self {
        Self {
            lines,
            colors,
            language: None,
            size: 16.0,
        }
    }

    const fn language(mut self, language: Option<&'a str>) -> Self {
        self.language = language;
        self
    }

    const fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    fn build(self) -> El {
        let colors = self.colors;
        let code_size = (self.size * 0.68).clamp(13.0, 24.0);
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
        if let Some(declared) = self.language.filter(|value| !value.is_empty())
        {
            block = block.child(
                text(declared.to_owned())
                    .font(TextStyle::new(10.0, 400.0))
                    .color(colors.overlay),
            );
        }
        for line in self.lines {
            block = block.child(code_line(line, font, colors));
        }
        block
    }
}

fn code_line(line: &[CodeSpan], font: TextStyle, colors: Palette) -> El {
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
    rich(content, ranges).font(font).nowrap()
}

const fn token_color(kind: TokenKind, colors: Palette) -> Color {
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
