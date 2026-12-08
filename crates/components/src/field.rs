//! The one search bar every screen uses.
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

/// The bar's width when it shows the `/` keycap.
pub const SEARCH_WIDTH: f32 = 320.0;

/// A search bar: an icon, a single-line field, and a keycap.
pub struct SearchBar<'a, S: 'static> {
    style: Style,
    key: String,
    glyph: &'static Icon,
    hint: &'static str,
    input: &'a TextEdit,
    on_edit: Option<Edit<S>>,
    on_change: Option<Change<S>>,
    mobile: bool,
}

impl<'a, S: 'static> SearchBar<'a, S> {
    /// The bar for the field `input`, keyed `key`. A mobile bar fills its row
    /// and drops the keycap, since a phone has no `/` key to press.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "a search bar is its style, key, field, and density"
    )]
    pub fn new(
        style: Style,
        key: impl Into<String>,
        input: &'a TextEdit,
        mobile: bool,
    ) -> Self {
        Self {
            style,
            key: key.into(),
            glyph: &icons::DECK_SEARCH,
            hint: "Search",
            input,
            on_edit: None,
            on_change: None,
            mobile,
        }
    }

    /// The leading glyph. A search bar shows a magnifier unless it asks for
    /// another mark.
    #[must_use]
    pub const fn glyph(mut self, glyph: &'static Icon) -> Self {
        self.glyph = glyph;
        self
    }

    /// The grey words the empty field shows, so a screen can teach its query
    /// language without a tooltip.
    #[must_use]
    pub const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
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

    /// The bar, its icon, its field, and its keycap.
    #[must_use]
    pub fn build(self) -> El {
        let colors = self.style.colors;
        // The edit binding belongs on the field itself: Rune keeps the access
        // on the element that owns the input, not on the row around it.
        let mut field = text_input(self.input, SEARCH_TEXT)
            .key(format!("{}-input", self.key))
            .label("Search")
            .single_line()
            .align_y(Align::Center)
            .grow(1.0)
            .min_w(0.0)
            .color(colors.text)
            .placeholder(self.hint, placeholder_color(self.style.theme))
            .caret(colors.text, alpha(colors.mauve, 0.3));
        if let Some(edit) = self.on_edit.clone() {
            field = field.on_edit(move |state: &mut S| edit(state));
        }
        if let Some(change) = self.on_change.clone() {
            let hook = move |state: &mut S, tx: &mut Tx| change(state, tx);
            field = field.on_input_change(hook);
        }
        let shell = row()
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
        if self.mobile {
            return shell.w_full();
        }
        shell
            .child(keycap(colors, false, "/"))
            .w(SEARCH_WIDTH)
            .max_w(SEARCH_WIDTH)
    }
}

/// A one point divider that fills its row.
#[must_use]
pub fn divider(color: rune::Color) -> El {
    el().w_full().h(1.0).fill(color)
}
