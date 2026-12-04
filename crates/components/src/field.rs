//! Text fields: the one search bar every screen uses, and plain fields.
//!
//! A search bar is the same row everywhere: one icon, one field, and an
//! optional keycap, on the raised surface. The field gives way to the row and
//! the label truncates, so a long query never widens the bar past its width.

use std::sync::Arc;

use rune::{Align, El, Icon, TextEdit, TextStyle, Tx, el, row, text_input};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    BUTTON_HEIGHT, Bordered, Rounding, Style, alpha, placeholder_color,
};

use crate::icons;

use super::badge::{icon, keycap};

/// The search field's text size.
const SEARCH_TEXT: TextStyle = TextStyle::new(15.0, 400.0);
/// The space an icon keeps from the field's edges.
const ICON_PAD: Space = Space::RELATED;

type Edit<S> = Arc<dyn for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static>;
type Change<S> = Arc<dyn Fn(&mut S, &mut Tx) + 'static>;

/// A search bar: an icon, a single-line field, and an optional keycap.
pub struct SearchBar<'a, S: 'static> {
    style: Style,
    key: String,
    label: String,
    placeholder: String,
    glyph: &'static Icon,
    input: &'a TextEdit,
    on_edit: Option<Edit<S>>,
    on_change: Option<Change<S>>,
    cap: Option<&'static str>,
    width: Option<f32>,
}

impl<'a, S: 'static> SearchBar<'a, S> {
    /// The bar for the field `input`, keyed `key` and named `label` for
    /// assistive technology. `placeholder` is what an empty field shows.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "a search bar is its style, key, name, placeholder, and field"
    )]
    pub fn new(
        style: Style,
        key: impl Into<String>,
        label: impl Into<String>,
        placeholder: impl Into<String>,
        input: &'a TextEdit,
    ) -> Self {
        Self {
            style,
            key: key.into(),
            label: label.into(),
            placeholder: placeholder.into(),
            glyph: &icons::DECK_SEARCH,
            input,
            on_edit: None,
            on_change: None,
            cap: None,
            width: None,
        }
    }

    /// The leading glyph. A search bar shows a magnifier unless it asks for
    /// another mark.
    #[must_use]
    pub const fn glyph(mut self, glyph: &'static Icon) -> Self {
        self.glyph = glyph;
        self
    }

    /// Binds the field to the app's own text edit.
    #[must_use]
    pub fn on_edit(
        mut self,
        edit: impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static,
    ) -> Self {
        self.on_edit = Some(Arc::new(edit));
        self
    }

    /// Runs after every edit, so the screen can refresh what it shows.
    #[must_use]
    pub fn on_change(
        mut self,
        change: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(change));
        self
    }

    /// A trailing keycap that names the key which focuses the field.
    #[must_use]
    pub const fn cap(mut self, cap: &'static str) -> Self {
        self.cap = Some(cap);
        self
    }

    /// A fixed width. Without one the bar fills the row it sits in.
    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The bar, its icon, its field, and its keycap.
    #[must_use]
    pub fn build(self) -> El {
        let colors = self.style.colors;
        // The edit binding belongs on the field itself: Rune keeps the access
        // on the element that owns the input, not on the row around it.
        let mut field = text_input(self.input, SEARCH_TEXT)
            .key(format!("{}-input", self.key))
            .label(self.label.clone())
            .single_line()
            .align_y(Align::Center)
            .grow(1.0)
            .min_w(0.0)
            .color(colors.text)
            .placeholder(
                self.placeholder.clone(),
                placeholder_color(self.style.theme),
            )
            .caret(colors.text, alpha(colors.mauve, 0.3));
        if let Some(edit) = self.on_edit.clone() {
            field = field.on_edit(move |state: &mut S| edit(state));
        }
        if let Some(change) = self.on_change.clone() {
            let hook = move |state: &mut S, tx: &mut Tx| change(state, tx);
            field = field.on_input_change(hook);
        }
        let mut shell = row()
            .key(self.key.clone())
            .h(BUTTON_HEIGHT)
            .min_w(0.0)
            .shrink()
            .items_center()
            .gap_by(Space::GROUP)
            .pad_x(ICON_PAD)
            .rounded(Rounding::Control)
            .fill(colors.surface0)
            .focus_within_ring(1.0, -1.0, colors.mauve)
            .child(icon(self.glyph, 18.0, colors.subtext))
            .child(field);
        if let Some(cap) = self.cap {
            shell = shell.child(keycap(colors, false, cap));
        }
        match self.width {
            Some(width) => shell.w(width).max_w(width),
            None => shell.w_full(),
        }
    }
}

/// A one point divider that fills its row.
#[must_use]
pub fn divider(color: rune::Color) -> El {
    el().w_full().h(1.0).fill(color)
}
