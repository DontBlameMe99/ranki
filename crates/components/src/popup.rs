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

use super::badge::IconButton;
use super::tone::Tone;

const DEFAULT_WIDTH: f32 = 480.0;
const DEFAULT_HEIGHT: f32 = 368.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPlacement {
    x: f32,
    y: f32,
    width: f32,
}

impl PopupPlacement {
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32) -> Self {
        Self { x, y, width }
    }
}

#[must_use]
pub fn popup(
    colors: Palette,
    key: impl Into<String>,
    placement: PopupPlacement,
) -> El {
    col()
        .key(key)
        .absolute(placement.x, placement.y)
        .w(placement.width)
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

fn modal_header(
    style: Style,
    title: impl Into<String>,
    close_control: Option<El>,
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
    if let Some(control) = close_control {
        header = header.child(control);
    }
    header
}

fn modal_close<S: 'static>(
    style: Style,
    handler: impl Fn(&mut S) + Clone + 'static,
) -> El {
    IconButton::new(style, Tone::Ghost, &icons::X)
        .build::<S>("Close")
        .key("modal-close")
        .on_press(handler)
}

type KeyPreview<S> = Box<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;
type Close<S> = Arc<dyn Fn(&mut S)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelForm {
    Card,
    Sheet,
}

impl PanelForm {
    const fn layer_margin(self) -> f32 {
        match self {
            Self::Card => 16.0,
            Self::Sheet => 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PanelHeight {
    Fixed(f32),
    Fit,
}

impl PanelHeight {
    fn viewport(self, key: &str, body: El) -> El {
        let mut viewport = col()
            .key(format!("{key}-scroll"))
            .w_full()
            .min_w(0.0)
            .min_h(0.0)
            .shrink()
            .gap_by(Space::BLOCK)
            .scroll(ScrollSpec::default());
        if matches!(self, Self::Fixed(_)) {
            viewport = viewport.grow(1.0);
        }
        viewport.child(body)
    }
}

pub struct Modal<S: 'static> {
    key: String,
    title: String,
    description: Option<String>,
    width: f32,
    height: PanelHeight,
    body: El,
    footer: Option<El>,
    error: Option<String>,
    preview: Option<KeyPreview<S>>,
    inset: Space,
    show_close: bool,
    form: PanelForm,
    close: Close<S>,
}

impl<S: 'static> Modal<S> {
    #[must_use]
    pub fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        close: impl Fn(&mut S) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            description: None,
            width: DEFAULT_WIDTH,
            height: PanelHeight::Fixed(DEFAULT_HEIGHT),
            body: col(),
            footer: None,
            error: None,
            preview: None,
            inset: Space::NONE,
            show_close: true,
            form: PanelForm::Card,
            close: Arc::new(close),
        }
    }

    #[must_use]
    pub const fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = PanelHeight::Fixed(height);
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn body(mut self, body: El) -> Self {
        self.body = body;
        self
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
        self.height = PanelHeight::Fit;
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

    #[must_use]
    pub fn build(self, style: Style, kit_theme: &kit::Kit) -> Vec<El> {
        let colors = style.colors;
        let Self {
            key,
            title,
            description,
            width,
            height,
            body,
            footer,
            error,
            preview,
            inset,
            show_close,
            form,
            close,
        } = self;
        let layer_margin = form.layer_margin();
        let viewport = height.viewport(&key, body);
        let previewed = match preview {
            Some(hook) => viewport.on_key_preview(hook),
            None => viewport,
        };
        let scrolled = ScrollBar::scroll_bar(previewed, kit_theme);
        let tail = modal_tail(error, footer, colors);
        let dismiss = close_handler(close);
        let mut dialog = kit::Dialog::new(key, title.clone())
            .open(true)
            .preserve_focus_on_body_press(false)
            .width(width)
            .layer_margin(layer_margin);
        if let Some(subtitle) = description {
            dialog = dialog.description(subtitle);
        }
        dialog = match height {
            PanelHeight::Fit => dialog.fit(),
            PanelHeight::Fixed(panel_height) => dialog.height(panel_height),
        };
        dialog = match form {
            PanelForm::Sheet => {
                let close =
                    show_close.then(|| modal_close(style, dismiss.clone()));
                let header = modal_header(style, title, close);
                dialog
                    .on_close(dismiss)
                    .header(false)
                    .child(sheet_body(header, scrolled, tail))
            }
            PanelForm::Card => dialog
                .on_close(dismiss)
                .close_button(show_close)
                .body_padded(true)
                .child(card_body(scrolled, tail)),
        };
        let mut built = Vec::new();
        dialog.build(kit_theme, &mut built);
        pad_layer_bottom(built, inset, layer_margin)
    }
}

#[must_use]
pub fn pad_layer_bottom(
    mut built: Vec<El>,
    inset: Space,
    layer_margin: f32,
) -> Vec<El> {
    let Some(container) = built.pop() else {
        return built;
    };
    let padding = if inset == Space::NONE {
        0.0
    } else {
        layer_margin + inset.px()
    };
    let padded = if padding > 0.0 {
        container.pb(padding)
    } else {
        container
    };
    built.push(padded);
    built
}

fn close_handler<S: 'static>(
    handler: Close<S>,
) -> impl Fn(&mut S) + Clone + 'static {
    move |state: &mut S| handler(state)
}

fn modal_tail(
    error: Option<String>,
    footer: Option<El>,
    colors: Palette,
) -> Vec<El> {
    let mut tail = Vec::new();
    if let Some(words) = error {
        tail.push(text(words).font(text_style(13.0, 400.0)).color(colors.red));
    }
    if let Some(foot) = footer {
        tail.push(foot);
    }
    tail
}

fn sheet_body(header: El, scroll: El, tail: Vec<El>) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .pad(Space::RELATED)
        .gap_by(Space::INLINE)
        .child(header)
        .child(scroll)
        .children(tail)
}

fn card_body(scroll: El, tail: Vec<El>) -> El {
    let mut items = vec![scroll];
    if !tail.is_empty() {
        items.push(
            col()
                .gap_by(Space::GROUP)
                .children(tail)
                .margin_t(Space::SECTION),
        );
    }
    col().w_full().grow(1.0).min_h(0.0).children(items)
}

#[must_use]
pub fn modal_actions(actions: Vec<El>) -> El {
    row()
        .w_full()
        .justify_end()
        .gap_by(Space::RELATED)
        .children(actions)
}

pub struct DialogKeys<E, N> {
    escape: E,
    enter: N,
}

impl<E, N> DialogKeys<E, N> {
    #[must_use]
    pub const fn new(escape: E, enter: N) -> Self {
        Self { escape, enter }
    }

    #[must_use]
    pub fn handle<S>(self, state: &mut S, event: &KeyEvent) -> bool
    where
        E: FnOnce(&mut S),
        N: FnOnce(&mut S),
    {
        let Self { escape, enter } = self;
        if event.key == Key::Escape {
            escape(state);
            true
        } else if event.key == Key::Enter {
            enter(state);
            true
        } else {
            false
        }
    }
}
