use std::sync::Arc;

use rune::{Color, Cursor, El, Icon, TextEdit, TextStyle, Tx, el, row};
use rune_kit as kit;

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    BUTTON_HEIGHT, Bordered, Rounding, Style, placeholder_color, text_style,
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
    kit: &'a kit::Kit,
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
        kit: &'a kit::Kit,
        style: Style,
        key: impl Into<String>,
        input: &'a TextEdit,
        mobile: bool,
    ) -> Self {
        Self {
            kit,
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
        let mut kit = self.kit.clone();
        kit.c.bg_base = colors.surface0;
        kit.c.hover = colors.surface0;
        kit.c.text_faint = placeholder_color(self.style.theme);
        kit.elevation = kit.elevation.clone().with_input(Vec::new());
        kit.elevation.button_neutral.clear();
        kit.metrics.field = Some(kit::FieldMetrics {
            padding_x: ICON_PAD.px(),
            ..kit::FieldMetrics::kit(&kit)
        });
        let mut input = kit::TextInput::new(self.input)
            .label("Search")
            .placeholder(self.hint)
            .text_style(SEARCH_TEXT)
            .height(BUTTON_HEIGHT)
            .width(if self.mobile {
                None
            } else {
                Some(SEARCH_WIDTH)
            })
            .leading(icon(self.glyph, 18.0, colors.subtext).mr(2.0));
        if let Some(edit) = self.on_edit.clone() {
            input = input.on_edit(move |state: &mut S| edit(state));
        }
        if let Some(change) = self.on_change.clone() {
            input = input
                .on_change(move |state: &mut S, tx: &mut Tx| change(state, tx));
        }
        if !self.mobile {
            input = input.trailing(
                keycap(colors, false, "/").tip("Press / to focus search."),
            );
        }
        let bar = input
            .build(&kit)
            .key(self.key.clone())
            .cursor(Cursor::Text)
            .shrink();
        if self.mobile {
            bar
        } else {
            bar.max_w(SEARCH_WIDTH)
        }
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
    kit: &kit::Kit,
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
    let mut hint_kit = kit.clone();
    hint_kit.c.text_faint = placeholder_color(style.theme);
    let input = kit::TextInput::new(edit)
        .label(label)
        .placeholder(placeholder)
        .text_style(text_style(14.0, 400.0))
        .width(None)
        .plain()
        .reveal_caret_on_focus(true)
        .on_edit(access)
        .build(&hint_kit)
        .grow(1.0)
        .shrink()
        .min_w(0.0);
    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .h(BUTTON_HEIGHT)
        .items_center()
        .pad_x(Space::RELATED)
        .pl(Space::INLINE.px())
        .pr(Space::INLINE.px())
        .gap_by(Space::GROUP)
        .rounded(Rounding::Control)
        .fill(colors.surface0)
        .rim(rim)
        .child(input)
}
