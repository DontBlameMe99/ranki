//! Page surfaces: search shell, divider, anchored popup, and page title.

use rune::{Color, El, Icon, col, el, row, text};

use crate::theme::{
    BUTTON_HEIGHT, Palette, SPACE_GROUP, SPACE_RELATED, TEXT_HEADING,
    TEXT_SECTION, alpha,
};
/// The search bar shell: 44 pt, rounded, flat `surface0` fill. Add the
/// leading icon, the `text_input` and an optional trailing keycap.
#[must_use]
pub fn search_shell(colors: Palette, width: f32) -> El {
    row()
        .h(BUTTON_HEIGHT)
        .w(width)
        .max_w(460.0)
        .px(SPACE_RELATED)
        .gap(SPACE_GROUP)
        .items_center()
        .radius(12.0)
        .fill(colors.surface0)
}

/// A one point divider that fills its row.
#[must_use]
pub fn divider(color: Color) -> El {
    el().w_full().h(1.0).fill(color)
}

/// A card title with an optional control pushed to the right edge.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a header pairs an icon and title with an optional trailing control"
)]
pub fn card_header(
    colors: Palette,
    icon: &'static Icon,
    title: impl Into<String>,
    trailing: Option<El>,
) -> El {
    let header = row()
        .min_h(64.0)
        .gap(12.0)
        .items_center()
        .child(super::icon(icon, 22.0, colors.mauve))
        .child(
            text(title)
                .role("heading")
                .level(2)
                .font(TEXT_SECTION)
                .color(colors.text),
        );
    header.children(
        trailing
            .into_iter()
            .flat_map(|control| [el().grow(1.0), control]),
    )
}

/// Shared shell for a popup anchored at `x, y`. Callers keep their own
/// padding, radius, shadow, gap, children, and handlers.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "popup shell needs colors, key, and anchor geometry"
)]
pub fn popup(
    colors: Palette,
    key: impl Into<String>,
    x: f32,
    y: f32,
    width: f32,
) -> El {
    col()
        .key(key)
        .absolute(x, y)
        .w(width)
        .border(1.0, colors.surface1)
        .fill(colors.mantle)
}

/// Page title in the shared heading role. Callers keep the element's key,
/// role, margins, and wrapper.
#[must_use]
pub fn page_title(label: impl Into<String>, ink: Color) -> El {
    text(label).font(TEXT_HEADING).color(ink)
}

/// The dim scrim behind a modal. Callers add their own dismiss handler.
#[must_use]
pub fn modal_scrim(key: impl Into<String>, colors: Palette) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(alpha(colors.crust, 0.7))
}

/// A centered modal layer with the scrim behind its panel.
#[must_use]
pub fn modal_layer(key: impl Into<String>, scrim: El, panel: El) -> El {
    col()
        .key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .child(scrim)
        .child(panel)
}
