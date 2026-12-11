//! Screens: the scrolling page, its title row, its panels, and its empty
//! states.
//!
//! A page is one shell wherever it appears: the same edge padding, the same
//! gap between its blocks, and the same always-visible scroll bar. A title row
//! keeps its actions on screen and lets a long title give way.

use rune::{Color, El, Icon, ScrollPos, Tx, col, row, text};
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
type ScrollWatch = Box<dyn Fn(ScrollPos) + 'static>;

/// A scrolling page: its viewport, its edge padding, and its scroll bar.
///
/// The padding sits on the content rather than the viewport, because a scroll
/// viewport sizes its scrollable height to its last child and its own bottom
/// padding would never show at the end of the scroll.
pub struct Page<S: 'static> {
    style: Style,
    key: String,
    compact: bool,
    on_layout: Option<Layout<S>>,
    scroll_offset: Option<ScrollWatch>,
    children: Vec<El>,
}

impl<S: 'static> Page<S> {
    /// The page keyed `key`, on the padding for a `compact` window.
    #[must_use]
    pub fn new(style: Style, key: impl Into<String>, compact: bool) -> Self {
        Self {
            style,
            key: key.into(),
            compact,
            on_layout: None,
            scroll_offset: None,
            children: Vec::new(),
        }
    }

    /// Runs after the page is laid out, with its rect, so a screen can load
    /// what the viewport will show.
    #[must_use]
    pub fn on_layout(
        mut self,
        run: impl Fn(&mut S, [f32; 4], &mut Tx) + 'static,
    ) -> Self {
        self.on_layout = Some(Box::new(run));
        self
    }

    /// Hears where the page is scrolled to, before the frame draws. The
    /// handler holds no state: it moves `Live` values, so a pull past the top
    /// edge can follow the finger without rebuilding the page.
    #[must_use]
    pub fn on_scroll_offset(
        mut self,
        run: impl Fn(ScrollPos) + 'static,
    ) -> Self {
        self.scroll_offset = Some(Box::new(run));
        self
    }

    /// One block of the page, in order.
    #[must_use]
    pub fn child(mut self, element: El) -> Self {
        self.children.push(element);
        self
    }

    /// The viewport, its scroll bar, and every block.
    #[must_use]
    pub fn build(self, kit_theme: &kit::Kit) -> El {
        let colors = self.style.colors;
        let (px, pt, pb) = page_padding(self.compact);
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
        if let Some(run) = self.scroll_offset {
            viewport = viewport.on_scroll_offset(run);
        }
        ScrollBar::scroll_bar_styled(
            viewport,
            page_scroll_bar(kit_theme, self.style.colors),
        )
    }
}

/// A panel's frame: its fill, its one point rim, and the rounding that clips
/// what it holds.
#[must_use]
pub fn panel_frame(style: Style, body: El) -> El {
    body.rounded(Rounding::Panel)
        .fill(style.colors.base)
        .rim(style.colors.surface0)
        .clipped(Rounding::Panel)
}

/// A panel that scrolls behind its bar. The frame draws on the outside, so the
/// panel's rounding shapes the bar's ends and its rim keeps its point to itself.
#[must_use]
pub fn scrolling_panel(kit: &kit::Kit, style: Style, viewport: El) -> El {
    panel_frame(
        style,
        viewport.scroll_bar_styled(panel_scroll_bar(kit, style.colors)),
    )
}

/// A page's title row: the title, an optional line under it, and the actions
/// that sit at the row's end. A long title wraps, and the actions keep their
/// place instead of being pushed off the row.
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

/// A page title in the shared heading role. Callers keep the element's key,
/// role, margins, and wrapper.
#[must_use]
pub fn page_title(label: impl Into<String>, ink: Color) -> El {
    text(label).font(TEXT_HEADING).color(ink)
}

/// A card title with an optional control pushed to the right edge.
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

/// What an empty or filtered list says: one tinted mark, a title, a line of
/// what to do, and the one action that fills the list. Every list that can be
/// empty draws this, so an empty screen reads the same wherever it appears.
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
