//! Screens: the scrolling page, its title row, its panels, and its empty
//! states.
//!
//! A page is one shell wherever it appears: the same edge padding, the same
//! gap between its blocks, and the same always-visible scroll bar. A title row
//! keeps its actions on screen and lets a long title give way.

use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::{self as kit, ScrollBar};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, Palette, Rounding, Style, TEXT_CAPTION, TEXT_HEADING,
    TEXT_SECTION, alpha, page_padding, text_style,
};

use crate::icons;

use super::badge::{icon, icon_button};
use super::look::page_scroll_bar;
use super::tone::Tone;

type Layout<S> = Box<dyn Fn(&mut S, [f32; 4], &mut Tx)>;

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
        ScrollBar::scroll_bar_styled(
            viewport,
            page_scroll_bar(kit_theme, self.style.colors),
        )
    }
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
            text(line)
                .font(text_style(12.0, 400.0))
                .color(colors.subtext)
                .min_w(0.0)
                .truncate(),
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
        .child(
            text(detail)
                .font(TEXT_CAPTION)
                .color(colors.subtext)
                .w_full()
                .max_w(420.0)
                .min_w(0.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .children(action)
}

/// The label and handler of a selection bar's action.
pub type SelectionAction<S> =
    (String, &'static Icon, Box<dyn Fn(&mut S, &mut Tx)>);

/// A bar above a list: what the selection holds, and the action it enables.
/// Its buttons key off `key`, so `tags-selection` gives
/// `tags-selection-delete` beside it.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the bar is its key, summary, action, and clear handler"
)]
pub fn selection_bar<S: 'static>(
    style: Style,
    key: &'static str,
    summary: String,
    action: Option<SelectionAction<S>>,
    on_clear: impl Fn(&mut S) + 'static,
) -> El {
    let colors = style.colors;
    let mut bar = row()
        .key(key)
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_by(Space::RELATED)
        .pad_l(Space::SECTION)
        .pad_r(Space::GROUP)
        .pad_y(Space::GROUP)
        .rounded(Rounding::Control)
        .fill(alpha(colors.mauve, 0.16))
        .rim(alpha(colors.mauve, 0.5))
        .child(
            text(summary)
                .font(text_style(14.0, 600.0))
                .color(colors.text)
                .grow(1.0)
                .min_w(96.0)
                .truncate(),
        );
    if let Some((label, glyph, on_action)) = action {
        bar = bar.child(
            super::button::<S>(style, Tone::Destructive, glyph, label)
                .key(format!("{key}-delete"))
                .on_press_tx(on_action),
        );
    }
    bar.child(
        icon_button::<S>(style, Tone::Ghost, &icons::X, "Clear selection")
            .key(format!("{key}-clear"))
            .on_press_tx(move |state: &mut S, _tx: &mut Tx| on_clear(state)),
    )
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Runtime, col, el};

    use crate::icons;
    use crate::theme;
    use crate::theme::Pad;
    use crate::theme::Space;

    use super::{card_header, page_header};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn header(_: &(), _cx: &mut Cx<()>) -> El {
        col()
            .key("card")
            .w(288.0)
            .pad(Space::units(7))
            .child(card_header(
                theme::mocha(),
                &icons::REFRESH_CW,
                "AnkiWeb sync",
                Some(
                    el().key("sign-out")
                        .w(93.0)
                        .h(44.0)
                        .child(rune::text("Sign out")),
                ),
            ))
    }

    fn by_key(rt: &Runtime<()>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .expect("element")
    }

    #[test]
    fn trailing_control_stays_inside_the_card_at_320() {
        let mut rt =
            Runtime::new((), header, (320.0, 568.0), Env::new(true, 1.0));
        rt.frame(0.0);

        let card = by_key(&rt, "card");
        let control = by_key(&rt, "sign-out");
        let title = rt
            .elements()
            .into_iter()
            .find(|element| element.role == "heading")
            .expect("title");
        assert!(
            control.rect[0] + control.rect[2]
                <= card.rect[0] + card.rect[2] - Space::units(7).px(),
            "the control stays inside the card: {}",
            control.rect[0] + control.rect[2]
        );
        assert!(title.rect[0] + title.rect[2] <= control.rect[0]);
        assert!(!title.truncate, "the title wraps instead of clipping");
        assert!(
            title.rect[3] <= 64.0,
            "the wrapped title stays inside the 64 pt header: {}",
            title.rect[3]
        );
        assert!(
            (title.rect[1] + title.rect[3] * 0.5
                - (control.rect[1] + control.rect[3] * 0.5))
                .abs()
                <= 4.0,
            "title and control share one header row"
        );
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn long_header(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::latte(), theme::Theme::Light);
        col()
            .key("page")
            .w(320.0)
            .pad_x(Space::BLOCK)
            .child(page_header(
                style,
                "A title long enough to fill the whole row on a phone",
                None,
                vec![
                    el().key("action")
                        .w(96.0)
                        .h(44.0)
                        .child(rune::text("New deck")),
                ],
            ))
    }

    /// A title with nowhere left to go wraps, and the action keeps its place
    /// on the row rather than being pushed past the page edge.
    #[test]
    fn a_long_title_never_pushes_the_action_off_the_page() {
        let mut rt =
            Runtime::new((), long_header, (320.0, 568.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let page = by_key(&rt, "page");
        let action = by_key(&rt, "action");
        assert!(
            action.rect[0] + action.rect[2]
                <= page.rect[0] + page.rect[2] - Space::BLOCK.px(),
            "the action stays inside the page: {}",
            action.rect[0] + action.rect[2]
        );
    }
}
