use crate::components::Tip;
use rune::tok::TextStyle;
use rune::{El, Link, LinkPaint, Span, Tx, text};

use crate::{
    app::State as AppState,
    build_info, components, icons,
    theme::{Palette, TEXT_LABEL},
};

use super::widgets::{SettingCopy, SettingsCardKind, SettingsView};

const COMMIT_FONT: TextStyle = TextStyle::new(13.0, 500.0).mono();

pub(super) fn about_card(colors: Palette, compact: bool) -> El {
    let view = SettingsView { colors, compact };
    let version = link_text(
        format!("v{}", build_info::VERSION),
        build_info::release(),
        colors,
    );
    let commit = build_info::commit().map_or_else(
        || {
            text(build_info::COMMIT)
                .font(COMMIT_FONT)
                .color(colors.text)
        },
        |url| {
            mono_link(build_info::COMMIT.to_owned(), url, colors)
                .tip("The commit this build was made from. Open its page.")
        },
    );
    let issues = link_text(
        address(build_info::ISSUES),
        build_info::ISSUES.to_owned(),
        colors,
    )
    .key("about-report-issue");
    let source = link_text(
        address(build_info::SOURCE),
        build_info::SOURCE.to_owned(),
        colors,
    )
    .key("about-source");
    view.card(
        SettingsCardKind::About,
        vec![
            components::CardHeader::new(colors, &icons::INFO, "About").build(),
            view.row(SettingCopy::Version, version),
            view.row(SettingCopy::Commit, commit),
            view.row(SettingCopy::ReportIssue, issues),
            view.row(SettingCopy::Source, source),
        ],
    )
}

pub(super) fn address(url: &str) -> String {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    path.split_once('/')
        .map_or(path, |(_, rest)| rest)
        .to_owned()
}

fn link_text(copy: String, url: String, colors: Palette) -> El {
    let len = copy.len();
    text(copy)
        .font(TEXT_LABEL)
        .color(colors.text)
        .decorations(vec![Span::new(0, len).underline(colors.text)])
        .link(Link::new(0..len, url.clone()).href(url).hover(
            LinkPaint::new().color(colors.mauve).underline(colors.mauve),
        ))
        .on_link(|_: &mut AppState, target: &str, tx: &mut Tx| {
            let _ = tx.open_url(target);
        })
        .wrap_anywhere()
        .shrink()
}

fn mono_link(copy: String, url: String, colors: Palette) -> El {
    let len = copy.len();
    text(copy)
        .font(COMMIT_FONT)
        .color(colors.text)
        .decorations(vec![Span::new(0, len).underline(colors.text)])
        .link(Link::new(0..len, url.clone()).href(url).hover(
            LinkPaint::new().color(colors.mauve).underline(colors.mauve),
        ))
        .on_link(|_: &mut AppState, target: &str, tx: &mut Tx| {
            let _ = tx.open_url(target);
        })
}
