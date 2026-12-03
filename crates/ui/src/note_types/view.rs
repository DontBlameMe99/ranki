//! Note types screen: the type list beside the field, card, and styling editor.
#![expect(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::unused_self,
    reason = "the screen renders one tree of builder elements"
)]

use std::borrow::Cow;

use ranki_model::NoteModel;
use rune::tok::{Family, TextStyle};
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, Mods, PointerButton, PointerEvent,
    ScrollSpec, TextCase, TextEdit, Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::{RowHit, State as AppState, on_row},
    components::{self, ButtonTone, Shades},
    icons, menu,
    theme::{self, Bordered, Palette, Style},
};

use super::actions::{
    add_card, add_field, ask_remove, browse_cards, clear_selection, click,
    close_create, open_create, remove_card, remove_field, save, submit_create,
};
use super::state::{Draft, Menu, Shape, State};
use crate::theme::Pad;
use crate::theme::Space;

/// Width of the type list column beside the editor on a wide window.
const LIST_WIDTH: f32 = 296.0;
/// Height one list row takes before it is measured: its padding, its name, and
/// its counts. Only rows in the window are built, and only those measure.
const LIST_ROW_HEIGHT: f32 = 64.0;
/// Height of a card template's front or back editor.
const TEMPLATE_HEIGHT: f32 = 92.0;
/// Height of the note type's styling editor.
const CSS_HEIGHT: f32 = 168.0;

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let style = Style::new(state.colors(), state.theme());
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        let (px, pt, pb) = theme::page_padding(compact);
        let body = if compact {
            col()
                .w_full()
                .gap_by(Space::SECTION)
                .child(self.list(state, style))
                .child(self.editor(state, style))
        } else {
            row()
                .w_full()
                .items_start()
                .gap_by(Space::GUTTER)
                .child(self.list(state, style).w(LIST_WIDTH).shrink())
                .child(self.editor(state, style).grow(1.0).min_w(0.0))
        };
        kit::ScrollBar::scroll_bar(
            col()
                .key("note-types-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(style.colors.mantle)
                .scroll(ScrollSpec::default())
                // The page inset sits on the content: a scroll viewport sizes
                // its scrollable height to its last child, so its own bottom
                // padding would never show at the end of the scroll.
                .child(
                    col()
                        .w_full()
                        .gap_by(Space::SECTION)
                        .pad_x(px)
                        .pad_t(pt)
                        .pad_b(pb)
                        .child(self.header(style))
                        .children(self.selection_bar(state, style))
                        .child(body),
                ),
            &kit,
        )
    }

    /// The new-note-type dialog and the list's right-click menu, mounted above
    /// the shell.
    pub fn overlays(
        &self,
        state: &AppState,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        self.menu_overlay(state, layer, kit);
        self.create_dialog(state, layer, kit);
    }

    /// The menu a right click on a list row opened, anchored at the press.
    fn menu_overlay(
        &self,
        state: &AppState,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        let Some(menu) = self.menu else {
            return;
        };
        let id = menu.id;
        let mut builder = kit::Menu::new(format!("note-types-menu-{id}"))
            .label("Note type actions")
            .open(true)
            .at(menu.at.x, menu.at.y)
            .on_close(|state: &mut AppState| state.note_types.menu = None)
            .item(menu::item("Browse cards", &icons::GRID).on_select_tx(
                move |state: &mut AppState, tx: &mut Tx| {
                    state.note_types.menu = None;
                    browse_cards(state, tx);
                },
            ));
        // A collection keeps one note type to add cards with.
        if state.models.len() > 1 {
            builder = builder.separator().item(
                menu::item("Remove", &icons::TRASH)
                    .danger(true)
                    .on_select_tx(move |state: &mut AppState, _tx: &mut Tx| {
                        state.note_types.menu = None;
                        ask_remove(state, vec![id]);
                    }),
            );
        }
        let _ = builder.build(kit, layer);
    }

    /// The new-note-type dialog, mounted above the shell.
    fn create_dialog(
        &self,
        state: &AppState,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        let Some(create) = self.create.as_ref() else {
            return;
        };
        let style = Style::new(state.colors(), state.theme());
        let choice = col()
            .w_full()
            .gap_by(Space::INLINE)
            .child(
                text("Starting template")
                    .font(theme::text_style(12.0, 600.0))
                    .color(style.colors.subtext),
            )
            .child(
                row()
                    .w_full()
                    .gap_by(Space::GROUP)
                    .child(shape_choice(
                        style,
                        create.shape,
                        Shape::Basic,
                        "note-types-create-basic",
                    ))
                    .child(shape_choice(
                        style,
                        create.shape,
                        Shape::Cloze,
                        "note-types-create-cloze",
                    )),
            );
        let mut body = col()
            .w_full()
            .pad(Space::SECTION)
            .pad_t(Space::NONE)
            .gap_by(Space::BLOCK)
            .child(line_input(
                style,
                &create.name,
                "note-types-create-name",
                "Note type name",
                "Note type name",
                dialog_name_of,
            ))
            .child(choice)
            .child(
                text(create.shape.caption())
                    .font(theme::text_style(12.0, 400.0))
                    .color(style.colors.subtext)
                    .wrap()
                    .w_full(),
            );
        if let Some(error) = &create.error {
            body = body.child(
                text(error.clone())
                    .font(theme::text_style(12.0, 400.0))
                    .color(style.colors.red)
                    .wrap()
                    .w_full(),
            );
        }
        body = body.child(
            row()
                .w_full()
                .flex_wrap()
                .justify_end()
                .gap_by(Space::RELATED)
                .child(
                    components::button_icon(
                        style,
                        ButtonTone::Neutral,
                        &icons::X,
                        "Cancel",
                    )
                    .key("note-types-create-cancel")
                    .help("Close without creating a note type")
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            close_create(state);
                        },
                    ),
                )
                .child(
                    components::button_icon(
                        style,
                        ButtonTone::Primary,
                        &icons::CHECK,
                        "Create",
                    )
                    .key("note-types-create-submit")
                    .help("Create this note type")
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            submit_create(state);
                        },
                    ),
                ),
        );
        kit::Dialog::new("note-types-create", "New note type")
            .width((state.width - 32.0).clamp(0.0, 460.0))
            .fit()
            .open(true)
            .click_outside(false)
            .on_close(close_create)
            .child(body.on_key_preview(dialog_key))
            .build(kit, layer);
    }

    fn header(&self, style: Style) -> El {
        let new_type = components::toolbar_button(
            style,
            &icons::PLUS,
            "New note type",
            "note-types-new",
            |state: &mut AppState, tx: &mut Tx| {
                open_create(state, tx);
            },
        )
        .help("Create a note type");
        row()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_by(Space::BLOCK)
            .child(
                components::page_title("Note types", style.colors.text)
                    .role("heading")
                    .level(1),
            )
            .child(new_type)
    }

    fn list(&self, state: &AppState, style: Style) -> El {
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
        // A right click opens the menu of the row under it, picked from the
        // rows the list drew so a press past the visible ones opens nothing.
        panel = panel.on_any_press(
            move |_state: &mut AppState,
                  button: PointerButton,
                  press: PointerEvent,
                  tx: &mut Tx| {
                on_row(
                    tx,
                    "note-types-list",
                    button,
                    press,
                    |state, id, at| {
                        click(state, id, Mods::default());
                        state.note_types.menu = Some(Menu { id, at });
                    },
                );
            },
        );
        // A row is built again on every commit, so a list longer than the
        // window draws only the rows in it, however many types there are.
        let eager = f32::from(u16::try_from(count).unwrap_or(u16::MAX))
            * LIST_ROW_HEIGHT
            <= state.height;
        if eager {
            for model in &state.models {
                panel = panel.child(list_row(state, style, model));
            }
        } else {
            panel = panel.child(
                col()
                    .key("note-types-rows")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        count,
                        LIST_ROW_HEIGHT,
                        |state: &AppState, index| {
                            state.models.get(index).map_or(
                                Cow::Borrowed("note-types-row-missing"),
                                |model| {
                                    Cow::Owned(format!(
                                        "note-types-row-{}",
                                        model.id
                                    ))
                                },
                            )
                        },
                        move |state: &AppState, index| {
                            state.models.get(index).map_or_else(el, |model| {
                                list_row(state, style, model)
                            })
                        },
                    )
                    .virtual_rows_version((state.note_types.revision, count)),
            );
        }
        panel
    }

    /// What a bulk action has selected, above the list. One selected type is
    /// the one the editor shows, so the bar waits for a second.
    fn selection_bar(&self, state: &AppState, style: Style) -> Option<El> {
        let count = self.selection.len();
        if count < 2 {
            return None;
        }
        // A collection keeps one note type to add cards with, so the action
        // waits for a selection that leaves one behind.
        let removable = count < state.models.len();
        let summary = if removable {
            format!("{count} note types selected")
        } else {
            String::from("A collection keeps at least one note type")
        };
        let action: Option<components::SelectionAction<AppState>> = if removable
        {
            Some((
                String::from("Delete"),
                Box::new(|state: &mut AppState, _tx: &mut Tx| {
                    ask_remove(
                        state,
                        state.note_types.selection.items().to_vec(),
                    );
                }),
            ))
        } else {
            None
        };
        Some(components::selection_bar(
            style,
            "note-types-selection",
            summary,
            action,
            clear_selection,
        ))
    }

    fn editor(&self, state: &AppState, style: Style) -> El {
        let colors = style.colors;
        let Some(draft) = self.draft.as_ref() else {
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
            .child(self.head(state, draft, style));
        if let Some(error) = &self.error {
            panel = panel.child(
                text(error.clone())
                    .font(theme::text_style(13.0, 400.0))
                    .color(colors.red)
                    .wrap()
                    .w_full(),
            );
        }
        panel = panel
            .child(self.name_section(state, draft, style))
            .child(self.fields_section(draft, style))
            .child(self.cards_section(draft, style))
            .child(self.css_section(draft, style));
        panel
    }

    /// The panel's title row: the type, and the actions on the whole of it.
    fn head(&self, state: &AppState, draft: &Draft, style: Style) -> El {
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
            .child(icon_action(
                style,
                "note-type-browse",
                &icons::DECK_SEARCH,
                "Browse this note type's cards",
                browse_cards,
            ));
        if let Some(delete) = self.delete_action(state, draft, style) {
            head = head.child(delete);
        }
        head
    }

    /// The delete control, or nothing while the collection keeps its last type.
    fn delete_action(
        &self,
        state: &AppState,
        draft: &Draft,
        style: Style,
    ) -> Option<El> {
        // A collection keeps one note type to add cards with.
        if state.models.len() <= 1 {
            return None;
        }
        let colors = style.colors;
        let id = draft.id();
        Some(
            components::icon_button(
                "note-type-delete",
                &icons::TRASH,
                theme::MOBILE_TOUCH_TARGET,
                18.0,
                colors.subtext,
                theme::alpha(colors.red, 0.16),
            )
            .label("Delete note type")
            .help("Delete this note type and every note and card of it")
            .on_press_tx(
                move |state: &mut AppState, _tx: &mut Tx| {
                    ask_remove(state, vec![id]);
                },
            ),
        )
    }

    fn name_section(
        &self,
        state: &AppState,
        draft: &Draft,
        style: Style,
    ) -> El {
        let colors = style.colors;
        let phone = theme::is_mobile_width(state.width);
        let input = line_input(
            style,
            &draft.name,
            "note-type-name",
            "Note type name",
            "Name",
            name_of,
        );
        let save = components::button_icon(
            style,
            ButtonTone::Primary,
            &icons::CHECK,
            "Save",
        )
        .key("note-type-save")
        .help("Save this note type")
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| save(state));
        let controls = row()
            .flex_wrap()
            .items_center()
            .gap_by(Space::RELATED)
            .child(save);
        let fields = if phone {
            col()
                .w_full()
                .min_w(0.0)
                .gap_by(Space::RELATED)
                .child(input)
                .child(controls)
        } else {
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap_by(Space::RELATED)
                .child(input.grow(1.0).min_w(0.0))
                .child(controls)
        };
        col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(colors, "Name"))
            .child(fields)
    }

    fn fields_section(&self, draft: &Draft, style: Style) -> El {
        let colors = style.colors;
        let mut section = col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(colors, "Fields"));
        for (index, field) in draft.fields.iter().enumerate() {
            let mut line = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap_by(Space::GROUP)
                .child(
                    line_input(
                        style,
                        field,
                        format!("note-field-{index}"),
                        "Field name",
                        "Field name",
                        move |state: &mut AppState| field_of(state, index),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                );
            if draft.fields.len() > 1 && !draft.field_is_required(index) {
                line = line.child(icon_action(
                    style,
                    format!("note-field-remove-{index}"),
                    &icons::X,
                    "Remove field",
                    move |state: &mut AppState, _tx: &mut Tx| {
                        remove_field(state, index);
                    },
                ));
            }
            section = section.child(line);
        }
        section.child(
            row().w_full().child(
                components::button_icon(
                    style,
                    ButtonTone::Neutral,
                    &icons::PLUS,
                    "Add field",
                )
                .key("note-field-add")
                .help("Add a field")
                .on_press_tx(
                    |state: &mut AppState, _tx: &mut Tx| {
                        add_field(state);
                    },
                ),
            ),
        )
    }

    fn cards_section(&self, draft: &Draft, style: Style) -> El {
        let colors = style.colors;
        let mut section = col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(colors, "Card templates"));
        for (index, template) in draft.templates.iter().enumerate() {
            let mut name = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap_by(Space::GROUP)
                .child(
                    line_input(
                        style,
                        &template.name,
                        format!("note-card-{index}"),
                        "Card name",
                        "Card name",
                        move |state: &mut AppState| card_name_of(state, index),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                );
            if draft.templates.len() > 1 {
                name = name.child(icon_action(
                    style,
                    format!("note-card-remove-{index}"),
                    &icons::X,
                    "Remove card",
                    move |state: &mut AppState, _tx: &mut Tx| {
                        remove_card(state, index);
                    },
                ));
            }
            section = section.child(
                col()
                    .key(format!("note-card-panel-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap_by(Space::RELATED)
                    .pad(Space::RELATED)
                    .rounded(theme::Rounding::Control)
                    .fill(colors.mantle)
                    .rim(colors.surface0)
                    .child(name)
                    .child(block_input(
                        style,
                        sans_style(),
                        Some("Front template"),
                        "Front template",
                        &template.front,
                        format!("note-card-front-{index}"),
                        TEMPLATE_HEIGHT,
                        move |state: &mut AppState| card_front_of(state, index),
                    ))
                    .child(block_input(
                        style,
                        sans_style(),
                        Some("Back template"),
                        "Back template",
                        &template.back,
                        format!("note-card-back-{index}"),
                        TEMPLATE_HEIGHT,
                        move |state: &mut AppState| card_back_of(state, index),
                    )),
            );
        }
        // A cloze type generates its cards from the blanks in one template.
        if !draft.is_cloze() {
            section = section.child(
                row().w_full().child(
                    components::button_icon(
                        style,
                        ButtonTone::Neutral,
                        &icons::PLUS,
                        "Add card",
                    )
                    .key("note-card-add")
                    .help("Add a card template")
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            add_card(state);
                        },
                    ),
                ),
            );
        }
        section
    }

    fn css_section(&self, draft: &Draft, style: Style) -> El {
        let colors = style.colors;
        col()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::RELATED)
            .child(section_title(colors, "Styling"))
            .child(block_input(
                style,
                mono_style(),
                None,
                "Note type styling",
                &draft.css,
                "note-css",
                CSS_HEIGHT,
                css_of,
            ))
    }
}

/// One entry of the type list: its name over its field and card template counts.
fn list_row(state: &AppState, style: Style, model: &NoteModel) -> El {
    let colors = style.colors;
    let selected = state.note_types.selection.contains(&model.id);
    let shades = row_shades(style, selected);
    let ink = if selected { colors.mauve } else { colors.text };
    let id = model.id;
    components::pressable(
        shades,
        col()
            .key(format!("note-types-row-{id}"))
            .role("button")
            .label(model.name.clone())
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
                text(format!(
                    "{} / {}",
                    counted(model.fields.len(), "field"),
                    counted(model.templates.len(), "card template"),
                ))
                .font(theme::text_style(12.0, 400.0))
                .color(colors.subtext)
                .truncate()
                .w_full()
                .min_w(0.0),
            ),
    )
    .data(RowHit(id))
}

/// The name the collection stores for the type the draft edits.
fn stored_name(state: &AppState, draft: &Draft) -> String {
    state
        .models
        .iter()
        .find(|model| model.id == draft.id())
        .map_or_else(|| draft.name.text.clone(), |model| model.name.clone())
}

/// The draft's editors, or a scratch one when a stale frame still asks for a
/// field after the draft went away.
fn name_of(state: &mut AppState) -> &mut TextEdit {
    match state.note_types.draft.as_mut().map(|draft| &mut draft.name) {
        Some(name) => name,
        None => &mut state.note_types.fallback,
    }
}

fn field_of(state: &mut AppState, index: usize) -> &mut TextEdit {
    let slot = state
        .note_types
        .draft
        .as_mut()
        .and_then(|draft| draft.fields.get_mut(index));
    match slot {
        Some(field) => field,
        None => &mut state.note_types.fallback,
    }
}

fn card_name_of(state: &mut AppState, index: usize) -> &mut TextEdit {
    let slot = state
        .note_types
        .draft
        .as_mut()
        .and_then(|draft| draft.templates.get_mut(index))
        .map(|template| &mut template.name);
    match slot {
        Some(name) => name,
        None => &mut state.note_types.fallback,
    }
}

fn card_front_of(state: &mut AppState, index: usize) -> &mut TextEdit {
    let slot = state
        .note_types
        .draft
        .as_mut()
        .and_then(|draft| draft.templates.get_mut(index))
        .map(|template| &mut template.front);
    match slot {
        Some(front) => front,
        None => &mut state.note_types.fallback,
    }
}

fn card_back_of(state: &mut AppState, index: usize) -> &mut TextEdit {
    let slot = state
        .note_types
        .draft
        .as_mut()
        .and_then(|draft| draft.templates.get_mut(index))
        .map(|template| &mut template.back);
    match slot {
        Some(back) => back,
        None => &mut state.note_types.fallback,
    }
}

fn css_of(state: &mut AppState) -> &mut TextEdit {
    match state.note_types.draft.as_mut().map(|draft| &mut draft.css) {
        Some(css) => css,
        None => &mut state.note_types.fallback,
    }
}

fn dialog_name_of(state: &mut AppState) -> &mut TextEdit {
    match state
        .note_types
        .create
        .as_mut()
        .map(|create| &mut create.name)
    {
        Some(name) => name,
        None => &mut state.note_types.fallback,
    }
}

/// Enter creates the note type the dialog describes.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the dialog's own key is consumed"
)]
fn dialog_key(state: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    match event.key {
        Key::Enter => {
            submit_create(state);
            true
        }
        _ => false,
    }
}

/// One of the dialog's two starting shapes.
fn shape_choice(
    style: Style,
    shape_now: Shape,
    shape: Shape,
    key: &'static str,
) -> El {
    let colors = style.colors;
    let selected = shape_now == shape;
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
    components::pressable(
        shades,
        row()
            .key(key)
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
    )
}

fn row_shades(style: Style, selected: bool) -> Shades {
    let colors = style.colors;
    Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: if selected {
            theme::alpha(colors.mauve, 0.16)
        } else {
            theme::alpha(colors.text, 0.0)
        },
        ink: if selected { colors.mauve } else { colors.text },
        hover: colors.surface0,
        press: colors.surface1,
        focus: colors.mauve,
    }
}

/// A section caption, over the hairline that starts it.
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

/// A count with its unit, as in `2 fields`.
fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn sans_style() -> TextStyle {
    theme::text_style(13.0, 400.0)
}

/// Monospace text, for a template or a stylesheet.
fn mono_style() -> TextStyle {
    theme::text_style(13.0, 400.0).family(Family::Named(theme::MONO_FAMILY))
}

fn icon_action(
    style: Style,
    key: impl Into<String>,
    glyph: &'static rune::Icon,
    label: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let colors = style.colors;
    components::icon_button(
        key,
        glyph,
        theme::MOBILE_TOUCH_TARGET,
        18.0,
        colors.subtext,
        colors.surface1,
    )
    .label(label)
    .help(label)
    .on_press_tx(handler)
}

/// A one-line input in its box. The key sits on the text itself, so a press
/// focuses the field.
fn line_input<F>(
    style: Style,
    edit: &TextEdit,
    key: impl Into<String>,
    label: &'static str,
    placeholder: &'static str,
    access: F,
) -> El
where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
{
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .h(theme::BUTTON_HEIGHT)
        .items_center()
        .pad_x(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(theme::Rounding::Control)
        .fill(colors.surface0)
        .rim(theme::control_border(colors))
        .child(
            rune::text_input(edit, theme::text_style(14.0, 400.0))
                .key(key)
                .label(label)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(colors.text)
                .placeholder(placeholder, theme::placeholder_color(style.theme))
                .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                .reveal_caret_on_focus(true)
                .on_edit(access),
        )
}

/// A captioned multi-line editor in its box. A block whose section already
/// names it passes no caption.
#[expect(
    clippy::too_many_arguments,
    reason = "an editor block is its caption, label, text, key, and height"
)]
fn block_input<F>(
    style: Style,
    font: TextStyle,
    caption: Option<&'static str>,
    label: &'static str,
    edit: &TextEdit,
    key: impl Into<String>,
    height: f32,
    access: F,
) -> El
where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
{
    let colors = style.colors;
    col()
        .w_full()
        .min_w(0.0)
        .gap_by(Space::INLINE)
        .children(caption.map(|line| {
            text(line)
                .font(theme::text_style(12.0, 600.0))
                .color(colors.subtext)
        }))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .min_h(height)
                .pad(Space::RELATED)
                .rounded(theme::Rounding::Control)
                .fill(colors.surface0)
                .rim(theme::control_border(colors))
                .child(
                    rune::text_input(edit, font)
                        .key(key)
                        .label(label)
                        .w_full()
                        .min_w(0.0)
                        .color(colors.text)
                        .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                        .reveal_caret_on_focus(true)
                        .on_edit(access),
                ),
        )
}
