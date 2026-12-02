//! The About card: the release version, its commit, and where to find the
//! source or report a problem.

use rune::tok::TextStyle;
use rune::{El, Tx, row, text};

use crate::{
    app::State as AppState,
    build_info, components, icons,
    theme::{Palette, SPACE_RELATED, Style, TEXT_LABEL, muted_ink},
};

use super::widgets::{card, ghost_button, setting_row};

/// The card under every other settings card.
pub(super) fn about_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let style = Style::new(colors, state.theme());
    let version = text(format!("v{}", build_info::VERSION))
        .font(TEXT_LABEL)
        .color(colors.text);
    let commit = text(build_info::COMMIT)
        .font(TextStyle::new(13.0, 500.0).mono())
        .color(muted_ink(colors));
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

/// The two ways out of the app: the issue tracker and the source.
fn links(style: Style) -> El {
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .gaps(SPACE_RELATED, SPACE_RELATED)
        .flex_wrap()
        .items_center()
        .py(14.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .border_layout()
        .child(ghost_button(
            "about-report-issue",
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
            "Source",
            style,
            None,
            None,
            |_: &mut AppState, tx: &mut Tx| {
                let _ = tx.open_url(build_info::SOURCE);
            },
        ))
}
