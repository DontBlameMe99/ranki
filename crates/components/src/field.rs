use std::sync::Arc;

use rune::{
    Align, Color, Cursor, El, Icon, TextEdit, TextStyle, Tx, el, row,
    text_input,
};
use rune_kit as kit;

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    BUTTON_HEIGHT, Bordered, Rounding, Style, alpha, placeholder_color,
    text_style,
};

use crate::icons;

use super::badge::{icon, keycap};
use super::tip::Tip;

const SEARCH_TEXT: TextStyle = TextStyle::new(15.0, 400.0);
const ICON_PAD: Space = Space::RELATED;

type Edit<S> = Arc<dyn for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static>;
type Change<S> = Arc<dyn Fn(&mut S, &mut Tx) + 'static>;

pub const SEARCH_WIDTH: f32 = 320.0;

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

    #[must_use]
    pub const fn glyph(mut self, glyph: &'static Icon) -> Self {
        self.glyph = glyph;
        self
    }

    #[must_use]
    pub const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }

    #[must_use]
    pub fn on_edit(
        mut self,
        edit: impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static,
    ) -> Self {
        self.on_edit = Some(Arc::new(edit));
        self
    }

    #[must_use]
    pub fn on_change(
        mut self,
        change: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(change));
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.style.colors;
        let input_key = format!("{}-input", self.key);
        // Rune keeps accessibility on the element that owns the input, not the row around it.
        let mut field = text_input(self.input, SEARCH_TEXT)
            .key(input_key.clone())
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
            .cursor(Cursor::Text)
            .on_background_press_tx(move |_: &mut S, tx: &mut Tx| {
                tx.focus(input_key.clone(), true);
            })
            .child(icon(self.glyph, 18.0, colors.subtext))
            .child(field);
        if self.mobile {
            return shell.w_full();
        }
        shell
            .child(keycap(colors, false, "/").tip("Press / to focus search."))
            .w(SEARCH_WIDTH)
            .max_w(SEARCH_WIDTH)
    }
}

#[must_use]
pub fn divider(color: rune::Color) -> El {
    el().w_full().h(1.0).fill(color)
}

pub struct LabelledField<'a, S: 'static> {
    kit: &'a kit::Kit,
    label: &'a str,
    input_label: &'a str,
    help: Option<&'static str>,
    placeholder: Option<String>,
    edit: &'a TextEdit,
    on_edit: Option<Edit<S>>,
    on_change: Option<Change<S>>,
}

impl<'a, S: 'static> LabelledField<'a, S> {
    #[must_use]
    pub const fn new(
        kit: &'a kit::Kit,
        label: &'a str,
        edit: &'a TextEdit,
    ) -> Self {
        Self {
            kit,
            label,
            input_label: label,
            help: None,
            placeholder: None,
            edit,
            on_edit: None,
            on_change: None,
        }
    }

    #[must_use]
    pub const fn input_label(mut self, input_label: &'a str) -> Self {
        self.input_label = input_label;
        self
    }

    #[must_use]
    pub const fn help(mut self, help: &'static str) -> Self {
        self.help = Some(help);
        self
    }

    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    #[must_use]
    pub fn on_edit(
        mut self,
        edit: impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static,
    ) -> Self {
        self.on_edit = Some(Arc::new(edit));
        self
    }

    #[must_use]
    pub fn on_change(
        mut self,
        change: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(change));
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let mut input = kit::TextInput::new(self.edit)
            .label(self.input_label)
            .width(None);
        if let Some(placeholder) = self.placeholder {
            input = input.placeholder(placeholder);
        }
        if let Some(edit) = self.on_edit.clone() {
            input = input.on_edit(move |state: &mut S| edit(state));
        }
        if let Some(change) = self.on_change.clone() {
            input = input
                .on_change(move |state: &mut S, tx: &mut Tx| change(state, tx));
        }
        let field = kit::Field::new()
            .label(self.label)
            .control(input.build(self.kit))
            .build(self.kit)
            .role("textbox")
            .cursor(Cursor::Default);
        match self.help {
            Some(help) => field.tip(help),
            None => field,
        }
    }
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an input is its style, text, key, names, rim, and accessor"
)]
pub fn line_input<S: 'static, F>(
    style: Style,
    edit: &TextEdit,
    key: impl Into<String>,
    label: &'static str,
    placeholder: &'static str,
    rim: Color,
    access: F,
) -> El
where
    F: for<'a> Fn(&'a mut S) -> &'a mut TextEdit + 'static,
{
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .h(BUTTON_HEIGHT)
        .items_center()
        .pad_x(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Control)
        .fill(colors.surface0)
        .rim(rim)
        .child(
            text_input(edit, text_style(14.0, 400.0))
                .key(key)
                .label(label)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(colors.text)
                .placeholder(placeholder, placeholder_color(style.theme))
                .caret(colors.text, alpha(colors.mauve, 0.3))
                .reveal_caret_on_focus(true)
                .on_edit(access),
        )
}
