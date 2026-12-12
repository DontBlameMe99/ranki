//! Popups: the anchored surface, the backdrop that closes it, and the modal
//! dialog every screen opens.
//!
//! A modal is one shape: a sheet on the mantle, a title row with its close
//! button, one scrolling body, and an optional footer. No screen builds its own
//! layer or scrim, so dismissal, keys, padding, and the phone inset are the same
//! everywhere.

use std::sync::Arc;

use rune::{
    Cursor, El, Icon, Key, KeyEvent, PointerButton, PointerEvent, ScrollSpec,
    Tx, col, el, row, text,
};
use rune_kit::{self as kit, ScrollBar};

use crate::icons;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, MOBILE_NAV_HEIGHT, Palette, Rounding, Style, alpha, text_style,
};

use super::badge::icon_button;
use super::tone::Tone;

/// An anchored popup shell at `x, y`. Callers keep their own padding, radius,
/// shadow, gap, children, and handlers.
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
#[expect(
    clippy::too_many_arguments,
    reason = "a modal header is its style, title, close visibility, and handler"
)]
pub(crate) fn modal_header<S: 'static>(
    style: Style,
    title: impl Into<String>,
    show_close: bool,
    close: impl Fn(&mut S) + 'static,
) -> El {
    let colors = style.colors;
    let heading = title.into();
    let mut header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap_by(Space::GROUP)
        .child(
            text(heading.clone())
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(heading)
                .font(text_style(20.0, 700.0))
                .color(colors.text),
        );
    if show_close {
        header = header.child(
            icon_button::<S>(style, Tone::Ghost, &icons::X, "Close")
                .key("modal-close")
                .on_press(close),
        );
    }
    header
}

/// A centered modal layer with the scrim behind its panel.
#[must_use]
pub(crate) fn modal_layer(key: impl Into<String>, scrim: El, panel: El) -> El {
    col()
        .key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .child(scrim)
        .child(panel)
}

/// The keys a modal answers before the screen sees them.
type KeyPreview<S> = Box<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;
/// What closes a modal, and how it was built.
type Close<S> = Box<dyn Fn(&mut S)>;

/// The panel shape a modal opens in: a card dialog, or a phone width sheet
/// that spans the window edge to edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelForm {
    Card,
    Sheet,
}

/// A modal dialog: one sheet, one title row, one scrolling body, and an
/// optional footer.
///
/// The panel takes the sheet rounding, the section padding, and the phone's
/// bottom inset from the kit, so every dialog opens the same shape. The caller
/// supplies the body, the actions, and what closes it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "fit sizing and the close button are independent modal choices"
)]
pub struct Modal<S: 'static> {
    key: String,
    title: String,
    width: f32,
    height: f32,
    body: El,
    footer: Option<El>,
    error: Option<String>,
    preview: Option<KeyPreview<S>>,
    inset: Space,
    fit: bool,
    show_close: bool,
    form: PanelForm,
    close: Close<S>,
}

impl<S: 'static> Modal<S> {
    /// The dialog keyed `key`, titled `title`, sized `width` by `height`, and
    /// closed by `close`.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "a modal is its key, title, size, body, and close handler"
    )]
    pub fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        width: f32,
        height: f32,
        body: El,
        close: impl Fn(&mut S) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            width,
            height,
            body,
            footer: None,
            error: None,
            preview: None,
            inset: Space::NONE,
            fit: false,
            show_close: true,
            form: PanelForm::Card,
            close: Box::new(close),
        }
    }

    /// The actions along the bottom, right aligned by the caller.
    #[must_use]
    pub fn footer(mut self, footer: El) -> Self {
        self.footer = Some(footer);
        self
    }

    /// A message shown under the body, in the danger ink.
    #[must_use]
    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    /// Keys the dialog answers before the screen does.
    #[must_use]
    pub fn keys(
        mut self,
        preview: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static,
    ) -> Self {
        self.preview = Some(Box::new(preview));
        self
    }

    /// Space kept clear of the phone's bottom bar.
    #[must_use]
    pub const fn inset(mut self, inset: Space) -> Self {
        self.inset = inset;
        self
    }
    /// [`Self::inset`] with the phone's bottom bar, when the window is a phone's.
    #[must_use]
    pub fn inset_if_mobile(mut self, mobile: bool) -> Self {
        if mobile {
            self.inset = Space::nearest(MOBILE_NAV_HEIGHT);
        }
        self
    }

    /// Size the panel to its body, under the height it was given as a cap.
    /// A dialog whose content fits opens short instead of leaving dead space
    /// above its footer.
    #[must_use]
    pub const fn fit(mut self) -> Self {
        self.fit = true;
        self
    }

    /// Whether the title row shows its close button. A dialog the user must
    /// answer before anything else hides it and ignores its close handler.
    #[must_use]
    pub const fn close_button(mut self, shown: bool) -> Self {
        self.show_close = shown;
        self
    }

    /// Edge to edge form for a phone width sheet: the caller gives the
    /// panel the window width, and the panel drops its sheet rounding and
    /// narrows its side padding so the body can use the freed width. A
    /// desktop width keeps the card dialog shape.
    #[must_use]
    pub const fn sheet(mut self, sheet: bool) -> Self {
        self.form = if sheet {
            PanelForm::Sheet
        } else {
            PanelForm::Card
        };
        self
    }

    /// The layer, its scrim, and the panel.
    #[must_use]
    pub fn build(self, style: Style, kit_theme: &kit::Kit) -> El {
        let colors = style.colors;
        let close = Arc::new(self.close);
        let panel_key = format!("{}-modal", self.key);
        // A dialog sized to its body lets the body set the height. One with a
        // fixed height gives the body the room that is left.
        let mut scroll = col()
            .key(format!("{}-scroll", self.key))
            .w_full()
            .min_w(0.0)
            .min_h(0.0)
            .shrink()
            .gap_by(Space::BLOCK)
            .scroll(ScrollSpec::default());
        if !self.fit {
            scroll = scroll.grow(1.0);
        }
        scroll = scroll.child(self.body);
        let mut panel = col()
            .key(panel_key)
            .role("dialog")
            .label(self.title.clone())
            .w(self.width)
            .min_w(0.0)
            .gap_by(Space::GROUP)
            .fill(colors.mantle)
            .rim(colors.surface0)
            .modal(true, {
                let dismiss = Arc::clone(&close);
                move |state: &mut S| dismiss(state)
            })
            .child(modal_header::<S>(
                style,
                self.title,
                self.show_close,
                move |state: &mut S| {
                    close(state);
                },
            ))
            .child(ScrollBar::scroll_bar(scroll, kit_theme));
        panel = if self.form == PanelForm::Sheet {
            panel
                .pad_y(Space::RELATED)
                .pad_x(Space::RELATED)
                .gap_by(Space::INLINE)
        } else {
            panel.pad(Space::SECTION).rounded(Rounding::Sheet)
        };
        panel = if self.fit {
            panel.max_h(self.height)
        } else {
            panel.h(self.height)
        };
        if let Some(preview) = self.preview {
            panel = panel.on_key_preview(preview);
        }
        if let Some(error) = self.error {
            panel = panel.child(
                text(error).font(text_style(13.0, 400.0)).color(colors.red),
            );
        }
        if self.inset != Space::NONE {
            panel = panel.margin_b(self.inset);
        }
        if let Some(footer) = self.footer {
            panel = panel.child(footer);
        }
        modal_layer(
            format!("{}-layer", self.key),
            modal_scrim(format!("{}-backdrop", self.key), colors),
            panel,
        )
    }
}

/// The actions along a dialog's bottom edge.
#[must_use]
pub fn modal_actions(actions: Vec<El>) -> El {
    row()
        .w_full()
        .justify_end()
        .gap_by(Space::RELATED)
        .children(actions)
}

/// A dialog action built from a tone, an icon, a label, and a handler.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an action is its style, tone, glyph, key, label, and handler"
)]
pub fn action<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: impl Into<String>,
    label: impl Into<String>,
    handler: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    super::button::<S>(style, tone, glyph, label)
        .key(key)
        .on_press_tx(handler)
}

/// The keys a dialog answers itself: Escape runs `escape`, Enter runs `enter`,
/// and every other key continues to the screen.
#[must_use]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only dialog keys are consumed; every other key continues"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "a dialog key preview is its state, event, and two handlers"
)]
pub fn escape_enter<S: 'static>(
    state: &mut S,
    event: &KeyEvent,
    escape: impl FnOnce(&mut S),
    enter: impl FnOnce(&mut S),
) -> bool {
    match event.key {
        Key::Escape => {
            escape(state);
            true
        }
        Key::Enter => {
            enter(state);
            true
        }
        _ => false,
    }
}
