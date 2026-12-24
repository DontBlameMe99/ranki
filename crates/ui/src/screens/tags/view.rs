use crate::components::Tip;
use std::borrow::Cow;

use ranki_model::TagUsage;
use rune::{Cx, El, GrowthSpec, Key, KeyEvent, Tx, col, el, row, text};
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
use super::state::{OverlayContext, SearchContext, State};
use crate::theme::Pad;
use crate::theme::Space;

const ROW_HEIGHT: f32 = 64.0;

pub fn view(tags: &State, state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let style = Style::new(state.colors(), state.theme());
    let kit = state.kit();
    let compact = theme::compact_content(state.width);
    components::Page::new(style, "tags-scroll", compact)
        .child(header(tags, state))
        .child(body(tags, style))
        .build(&kit)
}

pub fn overlays(tags: &State, state: &AppState, layer: &mut Vec<El>) {
    let kit = state.kit();
    menu_overlay(tags, layer, &kit);
    dialog_overlay(tags, state, layer);
}

fn menu_overlay(tags: &State, layer: &mut Vec<El>, kit: &kit::Kit) {
    let Some(at) = tags.menu_at() else {
        return;
    };
    let picked = tags.visible_selection();
    let mut builder = kit::Menu::new("tags-menu")
        .label("Tag actions")
        .open(true)
        .at(at.x, at.y)
        .on_close(|state: &mut AppState| state.tags.dismiss_menu());
    builder = match picked.as_slice() {
        [name] => one_tag_menu(builder, name),
        [] => return,
        many => many_tags_menu(builder, many.len()),
    };
    let _ = builder.build(kit, layer);
}

fn dialog_overlay(tags: &State, state: &AppState, layer: &mut Vec<El>) {
    let kit = state.kit();
    let style = Style::new(state.colors(), state.theme());
    tags.dialog_overlay(&mut OverlayContext {
        kit: &kit,
        style,
        width: state.width,
        layer,
        project: tags_of,
        close: close_dialog,
        submit_action: submit,
        key: dialog_key,
    });
}

pub fn header(tags: &State, state: &AppState) -> El {
    let style = Style::new(state.colors(), state.theme());
    let compact = theme::compact_content(state.width);
    let add = add_button(style);
    let unused = delete_unused_button(style);
    let search = search_field(tags, state);
    if compact {
        col()
            .w_full()
            .gap_by(Space::RELATED)
            .child(
                components::PageHeader::new(style, "Tags")
                    .actions([unused, add])
                    .build(),
            )
            .child(search)
    } else {
        let actions = row()
            .items_center()
            .gap_by(Space::RELATED)
            .child(search)
            .child(unused)
            .child(add);
        components::PageHeader::new(style, "Tags")
            .actions([actions])
            .build()
    }
}

fn search_field(tags: &State, state: &AppState) -> El {
    let style = Style::new(state.colors(), state.theme());
    let kit = state.kit();
    let mobile = theme::is_mobile_width(state.width);
    tags.search_field(&SearchContext {
        kit: &kit,
        style,
        mobile,
        project: tags_of,
    })
}

pub fn body(tags: &State, style: Style) -> El {
    if tags.is_empty() {
        return tags.empty_state(TagsEmpty::NoTags, style);
    }
    let (count, revision) = tags.visible();
    if count == 0 {
        return tags.empty_state(TagsEmpty::NoMatches, style);
    }
    let colors = style.colors;
    col()
        .key("tags-list")
        .w_full()
        .min_w(0.0)
        .rounded(Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .clipped(Rounding::Panel)
        .child(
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
                        TagsList { count, style }.row(state, index)
                    },
                )
                .virtual_rows_version(revision),
        )
}

fn one_tag_menu(builder: kit::Menu, name: &str) -> kit::Menu {
    let rename = name.to_owned();
    let remove = name.to_owned();
    builder
        .item(menu::item("Rename", &icons::PENCIL).on_select_tx(
            move |state: &mut AppState, tx: &mut Tx| {
                state.tags.dismiss_menu();
                open_rename(state, &rename, tx);
            },
        ))
        .separator()
        .item(
            menu::item("Remove", &icons::TRASH)
                .danger(true)
                .on_select_tx(move |state: &mut AppState, _tx| {
                    state.tags.dismiss_menu();
                    ask_remove(state, vec![remove.clone()]);
                }),
        )
}

fn many_tags_menu(builder: kit::Menu, count: usize) -> kit::Menu {
    builder.item(
        menu::item(format!("Remove {count} tags"), &icons::TRASH)
            .danger(true)
            .on_select_tx(move |state: &mut AppState, _tx| {
                state.tags.dismiss_menu();
                ask_remove(state, state.tags.visible_selection());
            }),
    )
}
fn row_key(state: &AppState, index: usize) -> Cow<'_, str> {
    state
        .tags
        .tag(index)
        .map_or(Cow::Borrowed("tags-row-missing"), |tag| {
            Cow::Owned(format!("tags-row-{}", tag.name))
        })
}

fn add_button(style: Style) -> El {
    components::Button::new(style, Tone::Primary, &icons::PLUS_THIN)
        .build::<AppState>("Add tag")
        .key("tags-add")
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            open_add(state, tx);
        })
}

fn delete_unused_button(style: Style) -> El {
    components::Button::new(style, Tone::Ghost, &icons::TRASH)
        .build::<AppState>("Delete unused")
        .key("tags-delete-unused")
        .tip("Delete every tag no note uses")
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            ask_remove_unused(state);
        })
}

#[derive(Clone, Copy)]
struct TagsList {
    count: usize,
    style: Style,
}

impl TagsList {
    fn row(self, state: &AppState, index: usize) -> El {
        let Some(tag) = state.tags.tag(index) else {
            return el().h(ROW_HEIGHT).w_full();
        };
        let style = self.style;
        let colors = style.colors;
        let selected = state.tags.is_selected(&tag.name);
        let name = tag.name.clone();
        row()
            .key(format!("tags-row-{}", tag.name))
            .w_full()
            .min_w(0.0)
            .h(ROW_HEIGHT)
            .rim_on(last_rule(index, self.count), colors.surface0)
            .on_secondary_press(
                move |state: &mut AppState, press: rune::PointerPress, _tx| {
                    open_menu(state, &name, press);
                },
            )
            .child(tag_card(tag, selected, style))
    }
}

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
                        text(notes_label(tag.notes))
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.subtext)
                            .truncate()
                            .w_fit(),
                    ),
            )
            .child(search_action(tag, style))
            .child(rename_action(tag, style))
            .child(remove_action(tag, style)),
    )
}

fn search_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    components::IconButton::new(style, Tone::Ghost, &icons::DECK_SEARCH)
        .build::<AppState>("Browse this tag's cards")
        .key(format!("tags-search-{name}"))
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            browse_tag(state, &name, tx);
        })
}

fn rename_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    components::IconButton::new(style, Tone::Ghost, &icons::PENCIL)
        .build::<AppState>("Rename tag")
        .key(format!("tags-rename-{name}"))
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            open_rename(state, &name, tx);
        })
}

fn remove_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    let remove = name.clone();
    components::IconButton::new(style, Tone::Ghost, &icons::TRASH)
        .build::<AppState>("Remove tag")
        .key(format!("tags-delete-{name}"))
        .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
            ask_remove(state, vec![remove.clone()]);
        })
}

const fn last_rule(index: usize, count: usize) -> Edge {
    if index.saturating_add(1) == count {
        Edge::None
    } else {
        Edge::Bottom
    }
}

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

fn dialog_key(state: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if matches!(&event.key, Key::Enter) {
        submit(state);
        true
    } else {
        false
    }
}

#[derive(Clone, Copy)]
enum TagsEmpty {
    NoTags,
    NoMatches,
}

const fn tags_of(state: &mut AppState) -> &mut State {
    &mut state.tags
}

impl State {
    fn empty_state(&self, kind: TagsEmpty, style: Style) -> El {
        let (key, title, detail) = match kind {
            TagsEmpty::NoTags => (
                "tags-empty",
                "No tags yet",
                String::from(
                    "Tags are labels for your notes. Add one to find related notes quickly in Browse.",
                ),
            ),
            TagsEmpty::NoMatches => (
                "tags-no-matches",
                "No matching tag",
                format!("No tag matches \"{}\".", self.search.text.trim()),
            ),
        };
        components::EmptyState::new(style, key, &icons::TAG_THIN)
            .title(title)
            .detail(&detail)
            .build()
    }
}

fn notes_label(notes: usize) -> String {
    match notes {
        0 => String::from("No notes"),
        1 => String::from("1 note"),
        notes => format!("{notes} notes"),
    }
}
