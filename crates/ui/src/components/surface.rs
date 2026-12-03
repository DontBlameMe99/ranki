//! Page surfaces: search shell, divider, anchored popup, and page title.

use crate::theme::Pad;
use crate::theme::Space;

use rune::{
    Color, Cursor, El, Icon, PointerButton, PointerEvent, col, el, row, text,
};

use crate::{
    icons,
    theme::{
        BUTTON_HEIGHT, Bordered, Palette, Rounding, TEXT_HEADING, TEXT_SECTION,
        alpha, text_style,
    },
};
/// The search bar shell: 44 pt, rounded, flat `surface0` fill. Add the
/// leading icon, the `text_input` and an optional trailing keycap.
#[must_use]
pub fn search_shell(colors: Palette, width: f32) -> El {
    row()
        .h(BUTTON_HEIGHT)
        .w(width)
        .max_w(460.0)
        .pad_x(Space::RELATED)
        .gap_by(Space::GROUP)
        .items_center()
        .rounded(Rounding::Control)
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
    header = header
        .child(super::icon(icon, 22.0, colors.mauve))
        .child(heading);
    header.children(trailing)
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
        .rim(colors.surface1)
        .fill(colors.mantle)
}

/// Page title in the shared heading role. Callers keep the element's key,
/// role, margins, and wrapper.
#[must_use]
pub fn page_title(label: impl Into<String>, ink: Color) -> El {
    text(label).font(TEXT_HEADING).color(ink)
}

/// The dim scrim behind a modal. Dismissal is the panel's: `El::modal` closes
/// it on Escape and on a press outside, so the scrim carries no handler.
#[must_use]
pub fn modal_scrim(key: impl Into<String>, colors: Palette) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(alpha(colors.crust, 0.7))
}

/// A modal's title row: the title, and the X that closes it. Every popup is
/// dismissed from this button, from Escape, and from a press on the background.
#[must_use]
pub fn modal_header<S: 'static>(
    colors: Palette,
    title: impl Into<String>,
    close: impl Fn(&mut S) + 'static,
) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap_by(Space::GROUP)
        .child(
            text(title)
                .grow(1.0)
                .min_w(0.0)
                .font(text_style(20.0, 700.0))
                .color(colors.text),
        )
        .child(
            super::icon_button(
                "modal-close",
                &icons::X,
                24.0,
                16.0,
                colors.subtext,
                colors.surface0,
            )
            .label("Close")
            .help("Close")
            .on_press(close),
        )
}

/// A transparent, window-sized press target that closes an anchored popup
/// when the press lands beside it. Mount it under the popup.
///
/// It swallows the press, so the popup's own trigger cannot reopen what the
/// press just closed. A popup that wants the press to reach what it hit, as a
/// text field's suggestions do, uses [`close_on_outside_press`].
#[must_use]
pub fn popup_backdrop<S: 'static>(
    key: impl Into<String>,
    close: impl Fn(&mut S) + 'static,
) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // It takes the press but is no control, so it keeps the arrow.
        .cursor(Cursor::Default)
        .on_background_press(close)
}

/// Closes an anchored popup when a press lands beside it and its anchor
/// `anchor` (window points), and lets that press reach what it hit, as a text
/// field's suggestions do. Pressing the field itself leaves the popup up.
#[must_use]
pub fn close_on_outside_press<S: 'static>(
    popup: El,
    anchor: [f32; 4],
    close: impl Fn(&mut S) + 'static,
) -> El {
    popup.on_any_press(
        move |state: &mut S,
              _button: PointerButton,
              press: PointerEvent,
              _tx| {
            let inside = press.x >= 0.0
                && press.y >= 0.0
                && press.x <= press.w
                && press.y <= press.h;
            let on_anchor = press.window_x >= anchor[0]
                && press.window_y >= anchor[1]
                && press.window_x <= anchor[0] + anchor[2]
                && press.window_y <= anchor[1] + anchor[3];
            if !inside && !on_anchor {
                close(state);
            }
        },
    )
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

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Runtime, col, el};

    use crate::{icons, theme};

    use super::card_header;
    use crate::theme::Pad;
    use crate::theme::Space;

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
}
