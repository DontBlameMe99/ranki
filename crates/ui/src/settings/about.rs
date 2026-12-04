//! The About card: the release version, its commit, and where to find the
//! source or report a problem.

use rune::tok::TextStyle;
use rune::{Color, El, Link, LinkPaint, Span, Tx, row, text};

use crate::{
    app::State as AppState,
    build_info, components, icons,
    theme::{Bordered, Edge, Palette, Style, TEXT_LABEL, muted_ink},
};

use super::widgets::{card, ghost_button, setting_row};
use crate::theme::Pad;
use crate::theme::Space;

/// The monospace face the commit is shown in.
const COMMIT_FONT: TextStyle = TextStyle::new(13.0, 500.0).mono();

/// The card under every other settings card.
pub(super) fn about_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let style = Style::new(colors, state.theme());
    let version = link(
        format!("v{}", build_info::VERSION),
        build_info::release(),
        TEXT_LABEL,
        colors.text,
        colors,
    );
    let commit = build_info::commit().map_or_else(
        || {
            text(build_info::COMMIT)
                .font(COMMIT_FONT)
                .color(muted_ink(colors))
        },
        |url| {
            link(
                build_info::COMMIT.to_owned(),
                url,
                COMMIT_FONT,
                muted_ink(colors),
                colors,
            )
        },
    );
    card(
        colors,
        "settings-about",
        "About",
        vec![
            components::card_header(colors, &icons::INFO, "About", None),
            setting_row(compact, "Version", None, version, colors),
            setting_row(compact, "Commit", None, commit, colors),
            links(style),
        ],
    )
}

/// A settings value that opens `url` when pressed, underlined like a link and
/// tinted mauve under the pointer.
#[expect(
    clippy::too_many_arguments,
    reason = "a link is its words, target, face, ink, and palette"
)]
fn link(
    copy: String,
    url: String,
    font: TextStyle,
    ink: Color,
    colors: Palette,
) -> El {
    let len = copy.len();
    text(copy)
        .font(font)
        .color(ink)
        .decorations(vec![Span::new(0, len).underline(ink)])
        .link(Link::new(0..len, url.clone()).href(url).hover(
            LinkPaint::new().color(colors.mauve).underline(colors.mauve),
        ))
        .on_link(|_: &mut AppState, target: &str, tx: &mut Tx| {
            let _ = tx.open_url(target);
        })
}

/// The two ways out of the app: the issue tracker and the source.
fn links(style: Style) -> El {
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .gap_by(Space::RELATED)
        .flex_wrap()
        .items_center()
        .pad_y(Space::BLOCK)
        .rim_on(Edge::Top, colors.surface0)
        .border_layout()
        .child(ghost_button(
            "about-report-issue",
            &icons::INFO,
            "Report an issue",
            style,
            None,
            None,
            |_: &mut AppState, tx: &mut Tx| {
                let _ = tx.open_url(build_info::ISSUES);
            },
        ))
        .child(ghost_button(
            "about-source",
            &icons::BOOK,
            "Source",
            style,
            None,
            None,
            |_: &mut AppState, tx: &mut Tx| {
                let _ = tx.open_url(build_info::SOURCE);
            },
        ))
}
