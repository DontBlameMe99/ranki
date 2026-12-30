use crate::components::Tip;
use std::borrow::Cow;

use ranki_model::{Id, NoteModel};
use rune::tok::{Family, TextStyle};
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, PointerButton, PointerEvent, TextCase,
    TextEdit, Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::{RowHit, State as AppState, TablePress, on_row},
    components::{self, Shades, Tone},
    icons, menu,
    theme::{self, Bordered, Palette, Style},
};

use super::actions::{
    add_card, add_field, ask_remove, ask_remove_unused, browse_cards, click,
    close_create, open_create, open_menu, remove_card, remove_field, save,
    submit_create,
};
use super::state::{Draft, Shape, State};
use crate::theme::Pad;
use crate::theme::Space;

const LIST_WIDTH: f32 = 296.0;
const LIST_ROW_HEIGHT: f32 = 64.0;
const TEMPLATE_HEIGHT: f32 = 92.0;
const CSS_HEIGHT: f32 = 168.0;

fn remove_label(many: bool, picked: usize) -> String {
    if many {
        format!("Remove {picked} note types")
    } else {
        String::from("Remove")
    }
}

fn menu_browse_item() -> kit::MenuItem {
    menu::item("Browse cards", &icons::GRID).on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            state.note_types.menu = None;
            browse_cards(state, tx);
        },
    )
}

fn menu_rename_item() -> kit::MenuItem {
    menu::item("Rename", &icons::PENCIL).on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            state.note_types.menu = None;
            tx.focus("note-type-name", true);
        },
    )
}

fn menu_remove_item(label: String, ids: Vec<Id>) -> kit::MenuItem {
    menu::item(label, &icons::TRASH).danger(true).on_select_tx(
        move |state: &mut AppState, _tx: &mut Tx| {
            state.note_types.menu = None;
            ask_remove(state, ids.clone());
        },
    )
}

fn menu_unavailable_item() -> kit::MenuItem {
    menu::item("A collection keeps at least one note type", &icons::INFO)
        .disabled(true)
}

fn create_buttons(style: Style) -> El {
    row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_by(Space::RELATED)
        .child(
            components::Button::new(style, Tone::Neutral, &icons::X)
                .build::<AppState>("Cancel")
                .key("note-types-create-cancel")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    close_create(state);
                }),
        )
        .child(
            components::Button::new(style, Tone::Primary, &icons::CHECK)
                .build::<AppState>("Create")
                .key("note-types-create-submit")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    submit_create(state);
                }),
        )
}

pub fn view(ui: &State, state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let style = Style::new(state.colors(), state.theme());
    let kit = state.kit();
    let compact = theme::compact_content(state.width);
    let body = if compact {
        col()
            .w_full()
            .gap_by(Space::SECTION)
            .child(list(state, style))
            .child(editor(ui, state, style))
    } else {
        row()
            .w_full()
            .items_start()
            .gap_by(Space::GUTTER)
            .child(list(state, style).w(LIST_WIDTH).shrink())
            .child(editor(ui, state, style).grow(1.0).min_w(0.0))
    };
    components::Page::new(style, "note-types-scroll", compact)
        .child(header(state, style))
        .child(body)
        .build(&kit)
}

pub fn overlays(ui: &State, state: &AppState, layer: &mut Vec<El>) {
    menu_overlay(ui, state, layer);
    create_dialog(ui, state, layer);
}

fn menu_overlay(ui: &State, state: &AppState, layer: &mut Vec<El>) {
    let Some(menu) = ui.menu else {
        return;
    };
    let kit = state.kit();
    let id = menu.id;
    let picked = state.note_types.selection.items().to_vec();
    let many = picked.len() > 1;
    let removable = picked.len() < state.models.len();
    let mut builder = kit::Menu::new(format!("note-types-menu-{id}"))
        .label("Note type actions")
        .open(true)
        .at(menu.at.x, menu.at.y)
        .on_close(|state: &mut AppState| state.note_types.menu = None);
    if !many {
        builder = builder.item(menu_browse_item()).item(menu_rename_item());
    }
    if removable {
        let label = remove_label(many, picked.len());
        builder = builder.separator().item(menu_remove_item(label, picked));
    } else if many {
        builder = builder.separator().item(menu_unavailable_item());
    }
    let _ = builder.build(&kit, layer);
}

fn create_dialog(ui: &State, state: &AppState, layer: &mut Vec<El>) {
    if ui.create.is_none() {
        return;
    }
    let style = Style::new(state.colors(), state.theme());
    let kit = state.kit();
    let body = create_body(ui, state, style);
    kit::Dialog::new("note-types-create", "New note type")
        .preserve_focus_on_body_press(false)
        .width((state.width - 32.0).clamp(0.0, 460.0))
        .fit()
        .open(true)
        .click_outside(false)
        .on_close(close_create)
        .child(
            components::dialog_body::<AppState>(body)
                .on_key_preview(dialog_key),
        )
        .build(&kit, layer);
}

fn create_body(ui: &State, state: &AppState, style: Style) -> El {
    let Some(create) = ui.create.as_ref() else {
        return col();
    };
    let shape_now = create.shape;
    let colors = style.colors;
    let kit = state.kit();
    let choice = col()
        .w_full()
        .gap_by(Space::INLINE)
        .child(
            text("Starting template")
                .font(theme::text_style(12.0, 600.0))
                .color(colors.subtext),
        )
        .child(
            row()
                .w_full()
                .gap_by(Space::GROUP)
                .child(shape_choice(
                    style,
                    ShapeChoice {
                        now: shape_now,
                        shape: Shape::Basic,
                        key: "note-types-create-basic",
                    },
                ))
                .child(shape_choice(
                    style,
                    ShapeChoice {
                        now: shape_now,
                        shape: Shape::Cloze,
                        key: "note-types-create-cloze",
                    },
                )),
        );
    let mut name = components::LineInput::new(&kit, style, &create.name)
        .key("note-types-create-name")
        .label("Note type name")
        .placeholder("Note type name")
        .rim(theme::control_border(colors))
        .build::<AppState, _>(|state: &mut AppState| {
            state.note_types.edit_create()
        });
    if create.error.is_some() {
        name = name.rim(colors.red);
    }
    let mut body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(name)
        .child(choice)
        .child(
            text(create.shape.caption())
                .font(theme::text_style(12.0, 400.0))
                .color(colors.subtext)
                .wrap()
                .w_full(),
        );
    if let Some(error) = &create.error {
        body = body.child(
            text(error.clone())
                .font(theme::text_style(12.0, 400.0))
                .color(colors.red)
                .wrap()
                .w_full(),
        );
    }
    body.child(create_buttons(style))
}

fn header(state: &AppState, style: Style) -> El {
    let new_type = components::Button::new(style, Tone::Primary, &icons::PLUS)
        .build::<AppState>("New note type")
        .key("note-types-new")
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            open_create(state, tx);
        });
    let unused = components::Button::new(style, Tone::Ghost, &icons::TRASH)
        .build::<AppState>("Delete unused")
        .key("note-types-delete-unused")
        .tip("Delete unused note types. The stock types stay")
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            ask_remove_unused(state);
        });
    if theme::compact_content(state.width) {
        col()
            .w_full()
            .gap_by(Space::RELATED)
            .child(
                components::page_title("Note types", style.colors.text)
                    .role("heading")
                    .level(1),
            )
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap_by(Space::RELATED)
                    .child(unused)
                    .child(new_type),
            )
    } else {
        components::PageHeader::new(style, "Note types")
            .actions([unused, new_type])
            .build()
    }
}

fn list(state: &AppState, style: Style) -> El {
    let colors = style.colors;
    let count = state.models.len();
    let mut panel = col()
        .key("note-types-list")
        .w_full()
        .min_w(0.0)
        .gap_by(Space::INLINE)
        .pad(Space::GROUP)
        .rounded(theme::Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0);
    panel = panel.on_any_press(
        move |_state: &mut AppState,
              button: PointerButton,
              press: PointerEvent,
              tx: &mut Tx| {
            on_row(
                tx,
                TablePress {
                    table: "note-types-list",
                    button,
                    press,
                },
                open_menu,
            );
        },
    );
    let eager = f32::from(u16::try_from(count).unwrap_or(u16::MAX))
        * LIST_ROW_HEIGHT
        <= state.height;
    if eager {
        panel = panel.children(
            state
                .models
                .iter()
                .map(|model| list_row(state, style, model)),
        );
    } else {
        panel = panel.child(list_virtual_rows(state, style, count));
    }
    panel
}

fn editor(ui: &State, state: &AppState, style: Style) -> El {
    let colors = style.colors;
    let kit = state.kit();
    let Some(draft) = ui.draft.as_ref() else {
        return col()
            .key("note-type-editor")
            .w_full()
            .min_w(0.0)
            .pad(Space::SECTION)
            .rounded(theme::Rounding::Panel)
            .fill(colors.base)
            .rim(colors.surface0)
            .child(
                text("Add a note type to edit its fields and cards.")
                    .font(theme::text_style(13.0, 400.0))
                    .color(colors.subtext)
                    .wrap(),
            );
    };
    let mut panel = col()
        .key("note-type-editor")
        .w_full()
        .min_w(0.0)
        .gap_by(Space::SECTION)
        .pad(Space::SECTION)
        .rounded(theme::Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .child(head(state, draft, style));
    if let Some(error) = &ui.error {
        panel = panel.child(
            text(error.clone())
                .font(theme::text_style(13.0, 400.0))
                .color(colors.red)
                .wrap()
                .w_full(),
        );
    }
    panel = panel
        .child(draft.name_section::<AppState>((&kit, style), draft_or_fallback))
        .child(SectionUi::new(&kit, style).fields(draft))
        .child(SectionUi::new(&kit, style).cards(draft))
        .child(draft.css_section::<AppState>(style, draft_or_fallback));
    panel
}

fn head(state: &AppState, draft: &Draft, style: Style) -> El {
    let colors = style.colors;
    let name = stored_name(state, draft);
    let glyph = if draft.is_cloze() {
        &icons::CARD_CLOZE
    } else {
        &icons::CARD_BASIC
    };
    let mut head = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap_by(Space::GROUP)
        .child(components::icon(glyph, 20.0, colors.mauve))
        .child(
            text(name.clone())
                .role("heading")
                .level(2)
                .font(theme::TEXT_SECTION)
                .color(colors.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(name),
        )
        .child(
            components::Button::new(style, Tone::Primary, &icons::CHECK)
                .build::<AppState>("Save")
                .key("note-type-save")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    save(state);
                }),
        )
        .child(
            components::IconButton::new(
                style,
                Tone::Ghost,
                &icons::DECK_SEARCH,
            )
            .build::<AppState>("Browse this note type's cards")
            .key("note-type-browse")
            .on_press_tx(browse_cards),
        );
    if let Some(delete) = delete_action(state, draft, style) {
        head = head.child(delete);
    }
    head
}

fn delete_action(state: &AppState, draft: &Draft, style: Style) -> Option<El> {
    if state.models.len() <= 1 {
        return None;
    }
    let id = draft.id();
    Some(
        components::IconButton::new(style, Tone::Destructive, &icons::TRASH)
            .build::<AppState>("Delete note type")
            .key("note-type-delete")
            .size(theme::MOBILE_TOUCH_TARGET, theme::MOBILE_TOUCH_TARGET)
            .tip("Delete this note type and every note and card that uses it")
            .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                ask_remove(state, vec![id]);
            }),
    )
}

const fn draft_or_fallback(
    state: &mut AppState,
) -> Result<&mut Draft, &mut TextEdit> {
    match state.note_types.draft.as_mut() {
        Some(draft) => Ok(draft),
        None => Err(&mut state.note_types.fallback),
    }
}

impl Draft {
    fn name_section<S: 'static>(
        &self,
        look: (&kit::Kit, Style),
        project: impl for<'a> Fn(
            &'a mut S,
        ) -> Result<&'a mut Self, &'a mut TextEdit>
        + Copy
        + 'static,
    ) -> El {
        let (kit, style) = look;
        let colors = style.colors;
        col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(colors, "Name"))
            .child(
                components::LineInput::new(kit, style, &self.name)
                    .key("note-type-name")
                    .label("Note type name")
                    .placeholder("Name")
                    .rim(theme::control_border(colors))
                    .build::<S, _>(move |state: &mut S| match project(state) {
                        Ok(draft) => &mut draft.name,
                        Err(fallback) => fallback,
                    }),
            )
    }

    fn css_section<S: 'static>(
        &self,
        style: Style,
        project: impl for<'a> Fn(
            &'a mut S,
        ) -> Result<&'a mut Self, &'a mut TextEdit>
        + Copy
        + 'static,
    ) -> El {
        let colors = style.colors;
        col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(
                section_title(colors, "Styling")
                    .tip("CSS applied to every card of this note type"),
            )
            .child(
                BlockInput::<S> {
                    style,
                    font: mono_style(),
                    caption: None,
                    label: "Note type styling",
                    edit: &self.css,
                    key: String::from("note-css"),
                    height: CSS_HEIGHT,
                    access: Box::new(move |state: &mut S| {
                        match project(state) {
                            Ok(draft) => &mut draft.css,
                            Err(fallback) => fallback,
                        }
                    }),
                }
                .build(),
            )
    }
}

fn row_key(state: &AppState, index: usize) -> Cow<'_, str> {
    state
        .models
        .get(index)
        .map_or(Cow::Borrowed("note-types-row-missing"), |model| {
            Cow::Owned(format!("note-types-row-{}", model.id))
        })
}

fn list_virtual_rows(state: &AppState, style: Style, count: usize) -> El {
    col()
        .key("note-types-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            LIST_ROW_HEIGHT,
            row_key,
            move |state: &AppState, index| {
                state
                    .models
                    .get(index)
                    .map_or_else(el, |model| list_row(state, style, model))
            },
        )
        .virtual_rows_version((state.note_types.revision, count))
}

struct SectionUi<'a> {
    kit: &'a kit::Kit,
    style: Style,
    colors: Palette,
}

impl<'a> SectionUi<'a> {
    const fn new(kit: &'a kit::Kit, style: Style) -> Self {
        Self {
            kit,
            style,
            colors: style.colors,
        }
    }

    fn fields(&self, draft: &Draft) -> El {
        let mut section = col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(self.colors, "Fields"));
        for index in 0..draft.fields_len() {
            section = section.child(self.field_line(draft, index));
        }
        section.child(
            row().w_full().child(
                components::Button::new(
                    self.style,
                    Tone::Neutral,
                    &icons::PLUS,
                )
                .build::<AppState>("Add field")
                .key("note-field-add")
                .on_press_tx(
                    |state: &mut AppState, _tx: &mut Tx| add_field(state),
                ),
            ),
        )
    }

    fn field_line(&self, draft: &Draft, index: usize) -> El {
        let Some(field) = draft.field(index) else {
            return el();
        };
        let mut line = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap_by(Space::GROUP)
            .child(
                components::LineInput::new(self.kit, self.style, field)
                    .key(format!("note-field-{index}"))
                    .label("Field name")
                    .placeholder("Field name")
                    .rim(theme::control_border(self.colors))
                    .build::<AppState, _>(move |state: &mut AppState| {
                        edit_field(state, index)
                    })
                    .grow(1.0)
                    .min_w(0.0),
            );
        let remove = move |state: &mut AppState, _tx: &mut Tx| {
            remove_field(state, index);
        };
        if draft.fields_len() > 1 && !draft.field_is_required(index) {
            line = line.child(
                components::IconButton::new(self.style, Tone::Ghost, &icons::X)
                    .build::<AppState>("Remove field")
                    .key(format!("note-field-remove-{index}"))
                    .on_press_tx(remove),
            );
        }
        line
    }

    fn cards(&self, draft: &Draft) -> El {
        let mut section = col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(self.colors, "Card templates"));
        for index in 0..draft.templates_len() {
            section = section.child(self.template_panel(draft, index));
        }
        if !draft.is_cloze() {
            section = section.child(
                row().w_full().child(
                    components::Button::new(
                        self.style,
                        Tone::Neutral,
                        &icons::PLUS,
                    )
                    .build::<AppState>("Add template")
                    .key("note-card-add")
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| add_card(state),
                    ),
                ),
            );
        }
        section
    }

    fn template_panel(&self, draft: &Draft, index: usize) -> El {
        let Some(template) = draft.template(index) else {
            return el();
        };
        let mut name = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap_by(Space::GROUP)
            .child(
                components::LineInput::new(
                    self.kit,
                    self.style,
                    &template.name,
                )
                .key(format!("note-card-{index}"))
                .label("Card name")
                .placeholder("Card name")
                .rim(theme::control_border(self.colors))
                .build::<AppState, _>(move |state: &mut AppState| {
                    edit_template_name(state, index)
                })
                .grow(1.0)
                .min_w(0.0),
            );
        let remove = move |state: &mut AppState, _tx: &mut Tx| {
            remove_card(state, index);
        };
        if draft.templates_len() > 1 {
            name = name.child(
                components::IconButton::new(self.style, Tone::Ghost, &icons::X)
                    .build::<AppState>("Remove card")
                    .key(format!("note-card-remove-{index}"))
                    .on_press_tx(remove),
            );
        }
        let front = BlockInput::<AppState> {
            style: self.style,
            font: sans_style(),
            caption: Some("Front template"),
            label: "Front template",
            edit: &template.front,
            key: format!("note-card-front-{index}"),
            height: TEMPLATE_HEIGHT,
            access: Box::new(move |state: &mut AppState| {
                edit_template_front(state, index)
            }),
        }
        .build();
        let back = BlockInput::<AppState> {
            style: self.style,
            font: sans_style(),
            caption: Some("Back template"),
            label: "Back template",
            edit: &template.back,
            key: format!("note-card-back-{index}"),
            height: TEMPLATE_HEIGHT,
            access: Box::new(move |state: &mut AppState| {
                edit_template_back(state, index)
            }),
        }
        .build();
        col()
            .key(format!("note-card-panel-{index}"))
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .pad(Space::RELATED)
            .rounded(theme::Rounding::Control)
            .fill(self.colors.mantle)
            .rim(self.colors.surface0)
            .child(name)
            .child(front)
            .child(back)
    }
}

fn edit_field(state: &mut AppState, index: usize) -> &mut TextEdit {
    state.note_types.edit(|draft| draft.field_mut(index))
}

fn edit_template_name(state: &mut AppState, index: usize) -> &mut TextEdit {
    state
        .note_types
        .edit(|draft| draft.template_name_mut(index))
}

fn edit_template_front(state: &mut AppState, index: usize) -> &mut TextEdit {
    state
        .note_types
        .edit(|draft| draft.template_front_mut(index))
}

fn edit_template_back(state: &mut AppState, index: usize) -> &mut TextEdit {
    state
        .note_types
        .edit(|draft| draft.template_back_mut(index))
}

fn list_row(state: &AppState, style: Style, model: &NoteModel) -> El {
    let colors = style.colors;
    let selected = state.note_types.selection.contains(&model.id);
    let shades = row_shades(style, selected);
    let ink = if selected { colors.mauve } else { colors.text };
    let id = model.id;
    let notes = state.note_types.notes.get(&id).copied().unwrap_or(0);
    components::pressable(
        shades,
        col()
            .key(format!("note-types-row-{id}"))
            .role("button")
            .label(model.name.clone())
            .focusable(true)
            .checked(selected)
            .w_full()
            .min_w(0.0)
            .min_h(theme::MOBILE_TOUCH_TARGET)
            .justify_center()
            .gap_by(Space::INLINE)
            .pad(Space::RELATED)
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                click(state, id, tx.mods());
            })
            .on_secondary_press(move |state: &mut AppState, press, _tx| {
                open_menu(state, id, press);
            })
            .child(
                text(model.name.clone())
                    .font(theme::text_style(15.0, 600.0))
                    .color(ink)
                    .truncate()
                    .w_full()
                    .min_w(0.0)
                    .help_when_truncated(model.name.clone()),
            )
            .child(
                text(theme::counted(notes, "note"))
                    .font(theme::text_style(12.0, 400.0))
                    .color(colors.subtext)
                    .truncate()
                    .w_full()
                    .min_w(0.0),
            ),
    )
    .data(RowHit(id))
}

fn stored_name(state: &AppState, draft: &Draft) -> String {
    state
        .models
        .iter()
        .find(|model| model.id == draft.id())
        .map_or_else(|| draft.display_name(), |model| model.name.clone())
}

fn dialog_key(state: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if matches!(&event.key, Key::Enter) {
        submit_create(state);
        true
    } else {
        false
    }
}

#[derive(Clone, Copy)]
struct ShapeChoice {
    now: Shape,
    shape: Shape,
    key: &'static str,
}

fn shape_choice(style: Style, spec: ShapeChoice) -> El {
    let colors = style.colors;
    let shape = spec.shape;
    let selected = spec.now == shape;
    let shades = Shades {
        border: if selected {
            colors.mauve
        } else {
            colors.surface1
        },
        fill: if selected {
            theme::alpha(colors.mauve, 0.16)
        } else {
            colors.surface0
        },
        ink: if selected { colors.mauve } else { colors.text },
        hover: colors.surface1,
        press: colors.surface1,
        focus: colors.mauve,
    };
    let choice = components::pressable(
        shades,
        row()
            .key(spec.key)
            .role("button")
            .label(shape.label())
            .grow(1.0)
            .min_w(0.0)
            .min_h(theme::MOBILE_TOUCH_TARGET)
            .items_center()
            .justify_center()
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                state.note_types.set_shape(shape.index());
            })
            .child(
                text(shape.label())
                    .font(theme::text_style(14.0, 600.0))
                    .color(shades.ink),
            ),
    );
    if shape == Shape::Cloze {
        choice.tip(shape.caption().trim_end_matches('.'))
    } else {
        choice
    }
}

fn row_shades(style: Style, selected: bool) -> Shades {
    let colors = style.colors;
    let fill = if selected {
        theme::blend(colors.base, colors.mauve, 0.16)
    } else {
        theme::alpha(colors.text, 0.0)
    };
    let under = if fill.a > 0.0 { fill } else { colors.base };
    Shades {
        border: theme::alpha(colors.text, 0.0),
        fill,
        ink: if selected { colors.mauve } else { colors.text },
        hover: theme::blend(under, colors.surface1, 0.5),
        press: theme::blend(under, colors.surface1, 0.75),
        focus: colors.mauve,
    }
}

fn section_title(colors: Palette, label: &'static str) -> El {
    col()
        .w_full()
        .rim_on(theme::Edge::Top, colors.surface0)
        .border_layout()
        .pad_t(Space::units(5))
        .child(
            text(label)
                .font(theme::TEXT_OVERLINE)
                .color(colors.mauve)
                .text_case(TextCase::Uppercase),
        )
}

fn sans_style() -> TextStyle {
    theme::text_style(13.0, 400.0)
}

fn mono_style() -> TextStyle {
    theme::text_style(13.0, 400.0).family(Family::Named(theme::MONO_FAMILY))
}

type TextAccess<S> = Box<dyn for<'a> Fn(&'a mut S) -> &'a mut TextEdit>;

struct BlockInput<'a, S: 'static> {
    style: Style,
    font: TextStyle,
    caption: Option<&'static str>,
    label: &'static str,
    edit: &'a TextEdit,
    key: String,
    height: f32,
    access: TextAccess<S>,
}

impl<S: 'static> BlockInput<'_, S> {
    fn build(self) -> El {
        let colors = self.style.colors;
        col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::INLINE)
            .children(self.caption.map(|line| {
                text(line)
                    .font(theme::text_style(12.0, 600.0))
                    .color(colors.subtext)
                    .tip(
                        "A field shows its text as {{Field}}. Wrap a part in \
                         {{#Field}} and {{/Field}} to show it only when that field \
                         is filled",
                    )
            }))
            .child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .min_h(self.height)
                    .pad(Space::RELATED)
                    .rounded(theme::Rounding::Control)
                    .fill(colors.surface0)
                    .rim(theme::control_border(colors))
                    .child(
                        rune::text_input(self.edit, self.font)
                            .key(self.key)
                            .label(self.label)
                            .w_full()
                            .min_w(0.0)
                            .color(colors.text)
                            .caret(
                                colors.text,
                                theme::alpha(colors.mauve, 0.3),
                            )
                            .reveal_caret_on_focus(true)
                            .on_edit(self.access),
                    ),
            )
    }
}
