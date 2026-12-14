use crate::components::Tip;
use rune::tok::TextStyle;
use rune::{Color, El, Link, LinkPaint, Span, Tx, text};

use crate::{
    app::State as AppState,
    build_info, components, icons,
    theme::{Palette, TEXT_LABEL},
};

use super::widgets::{card, setting_row};

const COMMIT_FONT: TextStyle = TextStyle::new(13.0, 500.0).mono();

pub(super) fn about_card(colors: Palette, compact: bool) -> El {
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
                .color(colors.text)
        },
        |url| {
            link(
                build_info::COMMIT.to_owned(),
                url,
                COMMIT_FONT,
                colors.text,
                colors,
            )
            .tip("The commit this build was made from. Open its page.")
        },
    );
    let issues = link(
        address(build_info::ISSUES),
        build_info::ISSUES.to_owned(),
        TEXT_LABEL,
        colors.text,
        colors,
    )
    .key("about-report-issue");
    let source = link(
        address(build_info::SOURCE),
        build_info::SOURCE.to_owned(),
        TEXT_LABEL,
        colors.text,
        colors,
    )
    .key("about-source");
    card(
        colors,
        "settings-about",
        "About",
        vec![
            components::card_header(colors, &icons::INFO, "About", None),
            setting_row(compact, "Version", None, version, colors),
            setting_row(compact, "Commit", None, commit, colors),
            setting_row(compact, "Report an issue", None, issues, colors),
            setting_row(compact, "Source", None, source, colors),
        ],
    )
}

pub(super) fn address(url: &str) -> String {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    path.split_once('/')
        .map_or(path, |(_, rest)| rest)
        .to_owned()
}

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
