use std::sync::Arc;

use rune::{
    Cursor, El, Key, KeyEvent, PointerButton, PointerEvent, ScrollSpec, Tx,
    col, el, row, text,
};
use rune_kit::{self as kit, ScrollBar};

use crate::icons;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, MOBILE_NAV_HEIGHT, Palette, Style, alpha, text_style,
};

use super::badge::icon_button;
use super::tone::Tone;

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

#[must_use]
pub fn popup_backdrop<S: 'static>(
    key: impl Into<String>,
    close: impl Fn(&mut S) + 'static,
) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(Cursor::Default)
        .on_background_press(close)
}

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

#[must_use]
pub fn modal_scrim(key: impl Into<String>, colors: Palette) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(alpha(colors.crust, 0.7))
}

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

type KeyPreview<S> = Box<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;
type Close<S> = Box<dyn Fn(&mut S)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelForm {
    Card,
    Sheet,
}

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

    #[must_use]
    pub fn footer(mut self, footer: El) -> Self {
        self.footer = Some(footer);
        self
    }

    #[must_use]
    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    #[must_use]
    pub fn keys(
        mut self,
        preview: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static,
    ) -> Self {
        self.preview = Some(Box::new(preview));
        self
    }

    #[must_use]
    pub const fn inset(mut self, inset: Space) -> Self {
        self.inset = inset;
        self
    }
    #[must_use]
    pub fn inset_if_mobile(mut self, mobile: bool) -> Self {
        if mobile {
            self.inset = Space::nearest(MOBILE_NAV_HEIGHT);
        }
        self
    }

    #[must_use]
    pub const fn fit(mut self) -> Self {
        self.fit = true;
        self
    }

    #[must_use]
    pub const fn close_button(mut self, shown: bool) -> Self {
        self.show_close = shown;
        self
    }

    #[must_use]
    pub const fn sheet(mut self, sheet: bool) -> Self {
        self.form = if sheet {
            PanelForm::Sheet
        } else {
            PanelForm::Card
        };
        self
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a modal build is its style, kit theme, and output layer"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "the dialog assembly is one linear sequence, as in the deck picker"
    )]
    pub fn build(
        self,
        style: Style,
        kit_theme: &kit::Kit,
        layer: &mut Vec<El>,
    ) {
        let colors = style.colors;
        let dismiss = Arc::new(self.close);
        let sheet = self.form == PanelForm::Sheet;
        let layer_margin = if sheet { 0.0 } else { 16.0 };
        let wrapped = modal_scroll(&self.key, self.fit, self.body, kit_theme);
        let key_preview = self.preview;
        let scroll = match key_preview {
            Some(hook) => wrapped.on_key_preview(hook),
            None => wrapped,
        };
        let error_line = self.error.map(|words| {
            text(words).font(text_style(13.0, 400.0)).color(colors.red)
        });
        let mut tail = Vec::new();
        if let Some(line) = error_line {
            tail.push(line);
        }
        if let Some(foot) = self.footer {
            tail.push(foot);
        }
        let on_close = {
            let again = Arc::clone(&dismiss);
            move |state: &mut S| again(state)
        };
        let sheet_close = {
            let again = Arc::clone(&dismiss);
            move |state: &mut S| again(state)
        };
        let mut dialog = kit::Dialog::new(self.key.clone(), self.title.clone())
            .open(true)
            .preserve_focus_on_body_press(false)
            .width(self.width)
            .layer_margin(layer_margin)
            .on_close(on_close);
        dialog = if self.fit {
            dialog.fit()
        } else {
            dialog.height(self.height)
        };
        let header = modal_header::<S>(
            style,
            self.title.clone(),
            self.show_close,
            sheet_close,
        );
        let mut sheet_children = vec![header, scroll.clone()];
        sheet_children.extend(tail.iter().cloned());
        let sheet_body = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pad(Space::RELATED)
            .gap_by(Space::INLINE)
            .children(sheet_children);
        let mut card_items = vec![scroll];
        if !tail.is_empty() {
            let tailwrap = col()
                .gap_by(Space::GROUP)
                .children(tail)
                .margin_t(Space::SECTION);
            card_items.push(tailwrap);
        }
        let card_body =
            col().w_full().grow(1.0).min_h(0.0).children(card_items);
        dialog = if sheet {
            dialog.header(false).child(sheet_body)
        } else {
            dialog
                .close_button(self.show_close)
                .body_padded(true)
                .child(card_body)
        };
        let mut built = Vec::new();
        dialog.build(kit_theme, &mut built);
        let bottom_pad = if self.inset == Space::NONE {
            0.0
        } else {
            layer_margin + self.inset.px()
        };
        let adjusted = match (built.pop(), bottom_pad) {
            (Some(c), pad) if pad > 0.0 => Some(c.pb(pad)),
            (only, _) => only,
        };
        if let Some(container) = adjusted {
            built.push(container);
        }
        layer.extend(built);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a modal scroll viewport is its key, fit, body, and kit theme"
)]
fn modal_scroll(key: &str, fit: bool, body: El, kit_theme: &kit::Kit) -> El {
    let mut viewport = col()
        .key(format!("{key}-scroll"))
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .shrink()
        .gap_by(Space::BLOCK)
        .scroll(ScrollSpec::default());
    if !fit {
        viewport = viewport.grow(1.0);
    }
    ScrollBar::scroll_bar(viewport.child(body), kit_theme)
}

#[must_use]
pub fn modal_actions(actions: Vec<El>) -> El {
    row()
        .w_full()
        .justify_end()
        .gap_by(Space::RELATED)
        .children(actions)
}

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
