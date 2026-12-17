use crate::components::Tip;
use std::borrow::Cow;

use ranki_model::TagUsage;
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, TextEdit, Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, BuildButton as _, Shades, Tone},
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

const ROW_HEIGHT: f32 = 64.0;

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let style = Style::new(state.colors(), state.theme());
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        components::Page::new(style, "tags-scroll", compact)
            .child(self.header(state))
            .child(self.body(style))
            .build(&kit)
    }

    pub fn overlays(&self, state: &AppState, layer: &mut Vec<El>) {
        let kit = state.kit();
        self.menu_overlay(layer, &kit);
        self.dialog_overlay(state, layer);
    }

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

    fn dialog_overlay(&self, state: &AppState, layer: &mut Vec<El>) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        let kit = state.kit();
        let style = Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let prefix = dialog.kind.prefix();
        let rim = dialog
            .error
            .as_ref()
            .map_or(colors.surface1, |_| colors.red);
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
            .child(
                components::LineInput::new(&kit, style, &dialog.name)
                    .key(format!("{prefix}-name"))
                    .label("Tag name")
                    .placeholder("Tag name")
                    .rim(rim)
                    .build::<AppState, _>(name_of),
            );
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
                    components::Button::new(style, Tone::Neutral, &icons::X)
                        .app("Cancel")
                        .key(format!("{prefix}-cancel"))
                        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                            close_dialog(state);
                        }),
                )
                .child(
                    components::Button::new(
                        style,
                        Tone::Primary,
                        dialog.kind.glyph(),
                    )
                    .app(dialog.kind.submit())
                    .key(format!("{prefix}-submit"))
                    .on_press_tx(
                        |state: &mut AppState, _tx: &mut Tx| {
                            submit(state);
                        },
                    ),
                ),
        );
        kit::Dialog::new(prefix, dialog.kind.title())
            .preserve_focus_on_body_press(false)
            .width((state.width - 32.0).clamp(0.0, 420.0))
            .fit()
            .open(true)
            .click_outside(false)
            .on_close(close_dialog)
            .child(components::dialog_body(body).on_key_preview(dialog_key))
            .build(&kit, layer);
    }

    fn header(&self, state: &AppState) -> El {
        let style = Style::new(state.colors(), state.theme());
        let compact = theme::compact_content(state.width);
        let add = add_button(style);
        let unused = delete_unused_button(style);
        let search = self.search_field(state);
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

    fn search_field(&self, state: &AppState) -> El {
        let style = Style::new(state.colors(), state.theme());
        let kit = state.kit();
        components::SearchBar::new(&kit, style, &self.search)
            .key("tags-search")
            .layout(if theme::is_mobile_width(state.width) {
                components::SearchLayout::Mobile
            } else {
                components::SearchLayout::Desktop
            })
            .on_edit(|s: &mut AppState| &mut s.tags.search)
            .build()
    }

    fn body(&self, style: Style) -> El {
        if self.tags.is_empty() {
            return self.empty_state(TagsEmpty::NoTags, style);
        }
        let (count, revision) = self.visible();
        if count == 0 {
            return self.empty_state(TagsEmpty::NoMatches, style);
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
}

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
        .app("Add tag")
        .key("tags-add")
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            open_add(state, tx);
        })
}

fn delete_unused_button(style: Style) -> El {
    components::Button::new(style, Tone::Ghost, &icons::TRASH)
        .app("Delete unused")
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
        let selected = state.tags.selection.contains(&tag.name);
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
        .app("Browse this tag's cards")
        .key(format!("tags-search-{name}"))
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            browse_tag(state, &name, tx);
        })
}

fn rename_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    components::IconButton::new(style, Tone::Ghost, &icons::PENCIL)
        .app("Rename tag")
        .key(format!("tags-rename-{name}"))
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            open_rename(state, &name, tx);
        })
}

fn remove_action(tag: &TagUsage, style: Style) -> El {
    let name = tag.name.clone();
    let remove = name.clone();
    components::IconButton::new(style, Tone::Ghost, &icons::TRASH)
        .app("Remove tag")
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

fn name_of(state: &mut AppState) -> &mut TextEdit {
    match state.tags.dialog.as_mut().map(|dialog| &mut dialog.name) {
        Some(name) => name,
        None => &mut state.tags.fallback,
    }
}

#[derive(Clone, Copy)]
enum TagsEmpty {
    NoTags,
    NoMatches,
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
