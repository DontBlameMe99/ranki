//! Tags screen: the page header beside the tag list, and the dialog above it.
#![expect(
    clippy::too_many_arguments,
    reason = "the screen renders one tree of builder elements"
)]

use crate::components::Tip;
use std::borrow::Cow;

use ranki_model::TagUsage;
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, TextEdit, Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, Shades, Tone},
    icons, menu,
    theme::{self, Bordered, Edge, Palette, Rounding, Style},
};

use super::actions::{
    ask_remove, ask_remove_unused, browse_tag, click_tag, close_dialog,
    open_add, open_menu, open_rename, submit,
};
use super::state::State;
use crate::theme::Pad;
use crate::theme::Space;

/// Height of one row, so the virtual list places and measures it exactly.
const ROW_HEIGHT: f32 = 64.0;

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let style = Style::new(state.colors(), state.theme());
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        components::Page::new(style, "tags-scroll", compact)
            .child(self.header(state, style))
            .child(self.body(style))
            .build(&kit)
    }

    /// The row menu and the add and rename dialog, mounted above the shell.
    pub fn overlays(
        &self,
        state: &AppState,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        self.menu_overlay(layer, kit);
        self.dialog_overlay(state, layer, kit);
    }

    /// The menu a right click on a row opened, anchored at the press. It acts
    /// on what the search leaves of the selection: one name offers a rename,
    /// several only a removal.
    fn menu_overlay(&self, layer: &mut Vec<El>, kit: &kit::Kit) {
        let Some(at) = self.menu else {
            return;
        };
        let picked = self.visible_selection();
        let mut builder = kit::Menu::new("tags-menu")
            .label("Tag actions")
            .open(true)
            .at(at.x, at.y)
            .on_close(|state: &mut AppState| state.tags.menu = None);
        builder = match picked.as_slice() {
            [name] => one_tag_menu(builder, name),
            [] => return,
            many => many_tags_menu(builder, many.len()),
        };
        let _ = builder.build(kit, layer);
    }

    /// The add and rename dialog.
    fn dialog_overlay(
        &self,
        state: &AppState,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        let style = Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let prefix = dialog.kind.prefix();
        let mut body = col()
            .w_full()
            .pad(Space::SECTION)
            .pad_t(Space::NONE)
            .gap_by(Space::BLOCK)
            .child(
                text("Name")
                    .font(theme::text_style(12.0, 600.0))
                    .color(colors.subtext),
            )
            .child(line_input(
                style,
                &dialog.name,
                format!("{prefix}-name"),
                dialog.error.is_some(),
            ));
        if let Some(error) = &dialog.error {
            body = body.child(
                text(error.clone())
                    .font(theme::text_style(12.0, 400.0))
                    .color(colors.red)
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
                    components::button(
                        style,
                        Tone::Neutral,
                        &icons::X,
                        "Cancel",
                    )
                    .key(format!("{prefix}-cancel"))
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            close_dialog(state);
                        },
                    ),
                )
                .child(
                    components::button(
                        style,
                        Tone::Primary,
                        dialog.kind.glyph(),
                        dialog.kind.submit(),
                    )
                    .key(format!("{prefix}-submit"))
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            submit(state);
                        },
                    ),
                ),
        );
        kit::Dialog::new(prefix, dialog.kind.title())
            .width((state.width - 32.0).clamp(0.0, 420.0))
            .fit()
            .open(true)
            .click_outside(false)
            .on_close(close_dialog)
            .child(body.on_key_preview(dialog_key))
            .build(kit, layer);
    }

    fn header(&self, state: &AppState, style: Style) -> El {
        let compact = theme::compact_content(state.width);
        let add = add_button(style);
        let unused = delete_unused_button(style);
        let search =
            self.search_field(style, theme::is_mobile_width(state.width));
        if compact {
            col()
                .w_full()
                .gap_by(Space::RELATED)
                .child(components::page_header(
                    style,
                    "Tags",
                    None,
                    vec![unused, add],
                ))
                .child(search)
        } else {
            // The search sits between the title and the actions, so the
            // filled action keeps the row's trailing edge.
            let actions = row()
                .items_center()
                .gap_by(Space::RELATED)
                .child(search)
                .child(unused)
                .child(add);
            components::page_header(style, "Tags", None, vec![actions])
        }
    }

    fn search_field(&self, style: Style, mobile: bool) -> El {
        components::SearchBar::new(style, "tags-search", &self.search, mobile)
            .on_edit(|state: &mut AppState| &mut state.tags.search)
            .build()
    }

    fn body(&self, style: Style) -> El {
        if self.tags.is_empty() {
            return empty_state(
                "tags-empty",
                "No tags yet",
                "Add a tag to file notes under it. Tags you add here show up in Browse and while you add a card.",
                style,
            );
        }
        let (count, revision) = self.visible();
        if count == 0 {
            return empty_state(
                "tags-no-matches",
                "No matching tag",
                &format!("No tag matches \"{}\".", self.search.text.trim()),
                style,
            );
        }
        let colors = style.colors;
        col()
            .key("tags-list")
            .w_full()
            .min_w(0.0)
            .pad(Space::INLINE)
            .rounded(Rounding::Panel)
            .fill(colors.base)
            .rim(colors.surface0)
            .clipped(Rounding::Panel)
            .child(
                // Only the rows the window shows are built, so a collection
                // with thousands of tags scrolls like one with ten.
                col()
                    .key("tags-rows")
                    .w_full()
                    .min_w(0.0)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        count,
                        ROW_HEIGHT,
                        row_key,
                        move |state: &AppState, index| {
                            list_row(state, index, count, style)
                        },
                    )
                    .virtual_rows_version(revision),
            )
    }
}

/// The menu of one picked tag: a rename, and its removal.
fn one_tag_menu(builder: kit::Menu, name: &str) -> kit::Menu {
    let rename = name.to_owned();
    let remove = name.to_owned();
    builder
        .item(menu::item("Rename", &icons::PENCIL).on_select_tx(
            move |state: &mut AppState, tx: &mut Tx| {
                state.tags.menu = None;
                open_rename(state, &rename, tx);
            },
        ))
        .separator()
        .item(
            menu::item("Remove", &icons::TRASH)
                .danger(true)
                .on_select_tx(move |state: &mut AppState, _tx| {
                    state.tags.menu = None;
                    ask_remove(state, vec![remove.clone()]);
                }),
        )
}

/// The menu of several picked tags: only their removal.
fn many_tags_menu(builder: kit::Menu, count: usize) -> kit::Menu {
    builder.item(
        menu::item(format!("Remove {count} tags"), &icons::TRASH)
            .danger(true)
            .on_select_tx(move |state: &mut AppState, _tx| {
                state.tags.menu = None;
                ask_remove(state, state.tags.visible_selection());
            }),
    )
}
/// The key a row of the list carries, so a row keeps its measured height while
/// the tags around it change.
fn row_key(state: &AppState, index: usize) -> Cow<'_, str> {
    state
        .tags
        .tag(index)
        .map_or(Cow::Borrowed("tags-row-missing"), |tag| {
            Cow::Owned(format!("tags-row-{}", tag.name))
        })
}

/// The button that opens the add dialog.
fn add_button(style: Style) -> El {
    components::button(style, Tone::Primary, &icons::PLUS_THIN, "Add tag")
        .key("tags-add")
        .tip("Add a tag")
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            open_add(state, tx);
        })
}

/// The button that deletes every tag no note carries.
fn delete_unused_button(style: Style) -> El {
    components::button(style, Tone::Ghost, &icons::TRASH, "Delete unused")
        .key("tags-delete-unused")
        .tip("Delete every tag no note uses")
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            ask_remove_unused(state);
        })
}

/// One tag: its icon and its name over its note count, then its actions. A
/// press on the tile or the name selects the tag and a double click renames
/// it, the row's search action opens Browse on the cards it tags, and a right
/// click anywhere on the row opens its menu.
fn list_row(state: &AppState, index: usize, count: usize, style: Style) -> El {
    let Some(tag) = state.tags.tag(index) else {
        return el().h(ROW_HEIGHT).w_full();
    };
    let colors = style.colors;
    let selected = state.tags.selection.contains(&tag.name);
    let name = tag.name.clone();
    row()
        .key(format!("tags-row-{}", tag.name))
        .w_full()
        .min_w(0.0)
        .h(ROW_HEIGHT)
        // A rule between rows, never under the last one, so the list reads as
        // one panel.
        .rim_on(last_rule(index, count), colors.surface0)
        .on_secondary_press(
            move |state: &mut AppState, press: rune::PointerPress, _tx| {
                open_menu(state, &name, press);
            },
        )
        .child(tag_card(tag, selected, style))
}

/// The card a tag fills: its tile and its name over its note count, then its
/// actions. The card's body is one press target, so a click on it selects the
/// tag and a double click renames it, while the actions keep their own clicks.
/// The pointer fills the whole card, as it fills a deck or a card row.
fn tag_card(tag: &TagUsage, selected: bool, style: Style) -> El {
    let colors = style.colors;
    let hue = theme::tag_hue(&tag.name, colors);
    let name = tag.name.clone();
    let select = name.clone();
    let rename = name.clone();
    let shades = card_shades(colors, selected);
    components::pressable(
        shades,
        row()
            .key(format!("tags-select-{name}"))
            .role("button")
            .label(format!("Select tag {name}"))
            .checked(selected)
            .grow(1.0)
            .w_full()
            .min_w(0.0)
            .h(ROW_HEIGHT)
            .items_center()
            .gap_by(Space::RELATED)
            .pad_x(Space::RELATED)
            .fill(shades.fill)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                click_tag(state, &select, tx);
            })
            .on_double_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                open_rename(state, &rename, tx);
            })
            .child(components::icon_tile(hue, &icons::TAG_THIN))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .justify_center()
                    .gap_by(Space::INLINE)
                    .child(
                        text(components::deck_label(&name))
                            .font(theme::text_style(15.0, 600.0))
                            .color(colors.text)
                            .truncate()
                            .w_full()
                            .min_w(0.0)
                            .help_when_truncated(name),
                    )
                    .child(
                        // The count hugs its words and names its own tooltip, so
                        // resting on the numbers says what they count.
                        text(notes_label(tag.notes))
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.subtext)
                            .truncate()
                            .w_fit()
                            .tip(notes_help(tag.notes)),
                    ),
            )
            .child(search_action(tag, style))
            .child(rename_action(tag, style))
            .child(remove_action(tag, style)),
    )
}

/// The action that opens Browse on the cards carrying the tag.
fn search_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    icon_action(
        style,
        format!("tags-search-{name}"),
        &icons::DECK_SEARCH,
        "Browse this tag's cards",
        move |state: &mut AppState, tx: &mut Tx| {
            browse_tag(state, &name, tx);
        },
    )
}

/// The action that renames the tag.
fn rename_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    icon_action(
        style,
        format!("tags-rename-{name}"),
        &icons::PENCIL,
        "Rename tag",
        move |state: &mut AppState, tx: &mut Tx| {
            open_rename(state, &name, tx);
        },
    )
}

/// The action that removes the tag, once the confirmation asks.
fn remove_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    let remove = name.clone();
    icon_action(
        style,
        format!("tags-delete-{name}"),
        &icons::TRASH,
        "Remove tag",
        move |state: &mut AppState, _tx: &mut Tx| {
            ask_remove(state, vec![remove.clone()]);
        },
    )
}

/// The edge a row rules, so the list ends without one.
const fn last_rule(index: usize, count: usize) -> Edge {
    if index.saturating_add(1) == count {
        Edge::None
    } else {
        Edge::Bottom
    }
}

/// A card's interaction: a selected tag keeps its tint, and the pointer lifts
/// the card halfway to the raised surface, as a deck or card row lifts.
fn card_shades(colors: Palette, selected: bool) -> Shades {
    let rest = if selected {
        theme::blend(colors.base, colors.mauve, 0.16)
    } else {
        theme::alpha(colors.text, 0.0)
    };
    let under = if rest.a > 0.0 { rest } else { colors.base };
    Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: rest,
        ink: colors.text,
        hover: theme::blend(under, colors.surface1, 0.5),
        press: theme::blend(under, colors.surface1, 0.75),
        focus: colors.mauve,
    }
}

/// Enter saves the tag the dialog names.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the dialog's own key is consumed"
)]
fn dialog_key(state: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    match event.key {
        Key::Enter => {
            submit(state);
            true
        }
        _ => false,
    }
}

fn name_of(state: &mut AppState) -> &mut TextEdit {
    match state.tags.dialog.as_mut().map(|dialog| &mut dialog.name) {
        Some(name) => name,
        None => &mut state.tags.fallback,
    }
}

fn empty_state(
    key: &'static str,
    title: &str,
    detail: &str,
    style: Style,
) -> El {
    components::empty_state(style, key, &icons::TAG_THIN, title, detail, None)
}

/// A tag's note count as its row's quiet line shows it.
fn notes_label(notes: usize) -> String {
    match notes {
        0 => String::from("No notes"),
        1 => String::from("1 note"),
        notes => format!("{notes} notes"),
    }
}

/// What the count's tooltip says about the tag it counts for.
fn notes_help(notes: usize) -> String {
    match notes {
        1 => String::from("1 note carries this tag"),
        notes => format!("{} carry this tag", notes_label(notes)),
    }
}

fn icon_action(
    style: Style,
    key: impl Into<String>,
    glyph: &'static rune::Icon,
    label: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    components::icon_button(style, Tone::Ghost, glyph, label)
        .key(key)
        .size(theme::MOBILE_TOUCH_TARGET, theme::MOBILE_TOUCH_TARGET)
        .on_press_tx(handler)
}

/// A one-line input in its box. The key sits on the text itself, so a press
/// focuses the field. A refused name draws the box in red.
fn line_input(style: Style, edit: &TextEdit, key: String, refused: bool) -> El {
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .h(theme::BUTTON_HEIGHT)
        .items_center()
        .pad_x(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Control)
        .fill(colors.surface0)
        .rim(if refused { colors.red } else { colors.surface1 })
        .child(
            rune::text_input(edit, theme::text_style(14.0, 400.0))
                .key(key)
                .label("Tag name")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(colors.text)
                .placeholder("Tag name", theme::placeholder_color(style.theme))
                .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                .reveal_caret_on_focus(true)
                .on_edit(name_of),
        )
}

#[cfg(test)]
mod tests {
    use super::card_shades;
    use crate::theme::{self, Theme, palette};

    #[test]
    fn a_card_lifts_the_shade_the_deck_and_table_rows_lift() {
        let colors = palette(Theme::Dark);
        let rest = card_shades(colors, false);
        assert_eq!(rest.fill.a, 0.0, "an unselected card paints nothing");
        assert_eq!(
            rest.hover,
            theme::blend(colors.base, colors.surface1, 0.5),
            "an unselected card lifts from the list it sits on"
        );
        assert_eq!(
            rest.press,
            theme::blend(colors.base, colors.surface1, 0.75),
            "a held card lifts further"
        );

        let selected = card_shades(colors, true);
        assert_eq!(
            selected.fill,
            theme::blend(colors.base, colors.mauve, 0.16),
            "a selected card keeps its tint"
        );
        assert_eq!(
            selected.hover,
            theme::blend(selected.fill, colors.surface1, 0.5),
            "a selected card lifts from its own tint"
        );
        assert_ne!(
            selected.hover, rest.hover,
            "the tint stays visible under the pointer"
        );
        assert_eq!(rest.border.a, 0.0, "the card draws no outline");
    }
}
