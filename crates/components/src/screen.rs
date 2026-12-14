use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::{self as kit, ScrollBar};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, Palette, Rounding, Style, TEXT_CAPTION, TEXT_HEADING,
    TEXT_SECTION, alpha, page_padding, text_style,
};

use super::badge::icon;
use super::look::{page_scroll_bar, panel_scroll_bar};

type Layout<S> = Box<dyn Fn(&mut S, [f32; 4], &mut Tx)>;

pub struct Page<S: 'static> {
    style: Style,
    key: String,
    compact: bool,
    on_layout: Option<Layout<S>>,
    children: Vec<El>,
}

impl<S: 'static> Page<S> {
    #[must_use]
    pub fn new(style: Style, key: impl Into<String>, compact: bool) -> Self {
        Self {
            style,
            key: key.into(),
            compact,
            on_layout: None,
            children: Vec::new(),
        }
    }

    #[must_use]
    pub fn on_layout(
        mut self,
        run: impl Fn(&mut S, [f32; 4], &mut Tx) + 'static,
    ) -> Self {
        self.on_layout = Some(Box::new(run));
        self
    }

    #[must_use]
    pub fn child(mut self, element: El) -> Self {
        self.children.push(element);
        self
    }

    #[must_use]
    pub fn build(self, kit_theme: &kit::Kit) -> El {
        let colors = self.style.colors;
        let (px, pt, pb) = page_padding(self.compact);
        // Bottom padding sits on the content: a scroll viewport sizes to its last child and never shows its own bottom padding.
        let mut viewport = col()
            .key(self.key)
            .w_full()
            .h_full()
            .min_h(0.0)
            .fill(colors.mantle)
            .scroll(rune::ScrollSpec::default())
            .child(
                col()
                    .w_full()
                    .gap_by(Space::SECTION)
                    .pad_x(px)
                    .pad_t(pt)
                    .pad_b(pb)
                    .children(self.children),
            );
        if let Some(run) = self.on_layout {
            viewport = viewport.on_layout_tx(run);
        }
        ScrollBar::scroll_bar_styled(
            viewport,
            page_scroll_bar(kit_theme, self.style.colors),
        )
    }
}

#[must_use]
pub fn panel_frame(style: Style, body: El) -> El {
    body.rounded(Rounding::Panel)
        .fill(style.colors.base)
        .rim(style.colors.surface0)
        .clipped(Rounding::Panel)
}

#[must_use]
pub fn scrolling_panel(kit: &kit::Kit, style: Style, viewport: El) -> El {
    panel_frame(
        style,
        viewport.scroll_bar_styled(panel_scroll_bar(kit, style.colors)),
    )
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a title row is its style, title, subtitle, and actions"
)]
pub fn page_header(
    style: Style,
    title: impl Into<String>,
    subtitle: Option<String>,
    actions: Vec<El>,
) -> El {
    let colors = style.colors;
    let mut heading = col().min_w(0.0).grow(1.0).gap_by(Space::INLINE).child(
        text(title)
            .role("heading")
            .level(1)
            .font(TEXT_HEADING)
            .color(colors.text)
            .min_w(0.0)
            .wrap(),
    );
    if let Some(line) = subtitle {
        heading = heading.child(
            text(line.clone())
                .font(text_style(12.0, 400.0))
                .color(colors.subtext)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(line),
        );
    }
    row()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_by(Space::BLOCK)
        .child(heading)
        .children(actions)
}

#[must_use]
pub fn page_title(label: impl Into<String>, ink: Color) -> El {
    text(label).font(TEXT_HEADING).color(ink)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a header pairs an icon and title with an optional trailing control"
)]
pub fn card_header(
    colors: Palette,
    glyph: &'static Icon,
    title: impl Into<String>,
    trailing: Option<El>,
) -> El {
    let has_trailing = trailing.is_some();
    let mut header = row().min_h(64.0).gap_by(Space::RELATED).items_center();
    if has_trailing {
        header = header.w_full().min_w(0.0);
    }
    let mut heading = text(title)
        .role("heading")
        .level(2)
        .font(TEXT_SECTION)
        .color(colors.text);
    if has_trailing {
        heading = heading.w(0.0).grow(1.0).min_w(0.0).wrap();
    }
    header = header.child(icon(glyph, 22.0, colors.mauve)).child(heading);
    header.children(trailing)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an empty state is its style, key, glyph, title, detail, and action"
)]
pub fn empty_state(
    style: Style,
    key: impl Into<String>,
    glyph: &'static Icon,
    title: impl Into<String>,
    detail: impl Into<String>,
    action: Option<El>,
) -> El {
    let colors = style.colors;
    let caption = detail.into();
    col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_center()
        .gap_by(Space::RELATED)
        .pad(Space::SECTION)
        .rounded(Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .child(
            row()
                .size(36.0, 36.0)
                .items_center()
                .justify_center()
                .rounded(Rounding::Control)
                .fill(alpha(colors.mauve, 0.16))
                .child(icon(glyph, 18.0, colors.mauve)),
        )
        .child(
            text(title)
                .font(text_style(20.0, 700.0))
                .color(colors.text)
                .w_full()
                .min_w(0.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .children((!caption.is_empty()).then(|| {
            text(caption)
                .font(TEXT_CAPTION)
                .color(colors.subtext)
                .w_full()
                .max_w(420.0)
                .min_w(0.0)
                .wrap()
                .align(rune::Align::Center)
        }))
        .children(action)
}
