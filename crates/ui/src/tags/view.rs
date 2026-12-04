//! Tags screen: the page header beside the tag list, and the dialog above it.
#![expect(
    clippy::too_many_arguments,
    reason = "the screen renders one tree of builder elements"
)]

use std::borrow::Cow;

use ranki_model::TagUsage;
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row,
    text,
};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, ButtonTone, Shades},
    icons,
    theme::{self, Bordered, Edge, Palette, Rounding, Style},
};

use super::actions::{
    ask_remove, clear_selection, click_tag, close_dialog, open_add,
    open_rename, submit,
};
use super::state::State;
use crate::theme::Pad;
use crate::theme::Space;

/// Width of the search field in the wide header.
const SEARCH_WIDTH: f32 = 280.0;
/// Height of one row, so the virtual list places and measures it exactly.
const ROW_HEIGHT: f32 = 64.0;
/// Side of the icon tile every row opens with.
const TILE: f32 = 36.0;
/// Side of an action's glyph.
const ACTION_GLYPH: f32 = 18.0;

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let style = Style::new(state.colors(), state.theme());
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        let (px, pt, pb) = theme::page_padding(compact);
        kit::ScrollBar::scroll_bar(
            col()
                .key("tags-scroll")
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
                        .child(self.header(state, style))
                        .children(self.selection_bar(style))
                        .child(self.body(style)),
                ),
            &kit,
        )
    }

    /// The add and rename dialog, mounted above the shell.
    pub fn overlays(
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
            .child(line_input(style, &dialog.name, format!("{prefix}-name")));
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
                    components::button(style, ButtonTone::Neutral, "Cancel")
                        .key(format!("{prefix}-cancel"))
                        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                            close_dialog(state);
                        }),
                )
                .child(
                    components::button(
                        style,
                        ButtonTone::Primary,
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
        if compact {
            col()
                .w_full()
                .gap_by(Space::RELATED)
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_by(Space::BLOCK)
                        .child(self.title(style))
                        .child(add),
                )
                .child(self.search_field(style).w_full())
        } else {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap_by(Space::BLOCK)
                .child(self.title(style))
                .child(
                    row()
                        .items_center()
                        .gap_by(Space::RELATED)
                        .child(self.search_field(style).w(SEARCH_WIDTH))
                        .child(add),
                )
        }
    }

    /// What a bulk action has selected, above the list. Nothing is drawn while
    /// the selection is empty.
    fn selection_bar(&self, style: Style) -> Option<El> {
        let picked = self.visible_selection();
        if picked.is_empty() {
            return None;
        }
        let count = picked.len();
        let noun = if count == 1 { "tag" } else { "tags" };
        Some(components::selection_bar(
            style,
            "tags-selection",
            format!("{count} {noun} selected"),
            Some((
                format!("Remove {noun}"),
                Box::new(|state: &mut AppState, _tx: &mut Tx| {
                    ask_remove(state, state.tags.visible_selection());
                }),
            )),
            clear_selection,
        ))
    }

    /// The page title, with the count of the tags the list shows under it.
    fn title(&self, style: Style) -> El {
        let colors = style.colors;
        col()
            .gap_by(Space::INLINE)
            .child(
                components::page_title("Tags", colors.text)
                    .role("heading")
                    .level(1),
            )
            .child(
                text(self.count_label())
                    .font(theme::text_style(12.0, 400.0))
                    .color(colors.subtext),
            )
    }

    /// How many tags the list holds, and how many the search lets through.
    fn count_label(&self) -> String {
        let total = self.tags.len();
        let (shown, _) = self.visible();
        if total == 0 {
            return String::from("0 tags");
        }
        let noun = if total == 1 { "tag" } else { "tags" };
        if shown == total {
            format!("{total} {noun}")
        } else {
            format!("{shown} of {total} {noun}")
        }
    }

    fn search_field(&self, style: Style) -> El {
        let colors = style.colors;
        components::search_shell(colors, 0.0)
            .focus_within_ring(1.0, -1.0, colors.mauve)
            .child(components::icon(&icons::DECK_SEARCH, 18.0, colors.subtext))
            .child(
                rune::text_input(&self.search, theme::text_style(15.0, 400.0))
                    .key("tags-search")
                    .label("Search tags")
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(colors.text)
                    .placeholder(
                        "Search tags",
                        theme::placeholder_color(style.theme),
                    )
                    .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                    .on_edit(|state: &mut AppState| &mut state.tags.search),
            )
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
    components::toolbar_button(
        style,
        &icons::PLUS_THIN,
        "Add tag",
        "tags-add",
        |state: &mut AppState, tx: &mut Tx| {
            open_add(state, tx);
        },
    )
    .help("Add a tag")
}

/// One tag: its icon and its name over its note count, then its actions. A
/// press on the tile or the name opens Browse on the cards carrying the tag.
fn list_row(state: &AppState, index: usize, count: usize, style: Style) -> El {
    let Some(tag) = state.tags.tag(index) else {
        return el().h(ROW_HEIGHT).w_full();
    };
    let colors = style.colors;
    let selected = state.tags.selection.contains(&tag.name);
    row()
        .key(format!("tags-row-{}", tag.name))
        .w_full()
        .min_w(0.0)
        .h(ROW_HEIGHT)
        .items_center()
        .gap_by(Space::RELATED)
        .pad_x(Space::RELATED)
        .fill(if selected {
            theme::alpha(colors.mauve, 0.16)
        } else {
            theme::alpha(colors.text, 0.0)
        })
        // A rule between rows, never under the last one, so the list reads as
        // one panel.
        .rim_on(last_rule(index, count), colors.surface0)
        .child(open_cell(tag, selected, style))
        .child(rename_action(tag, style))
        .child(remove_action(tag, style))
}

/// The tag's tile and its name over its note count, as one press target.
fn open_cell(tag: &TagUsage, selected: bool, style: Style) -> El {
    let colors = style.colors;
    let name = tag.name.clone();
    let open = name.clone();
    components::pressable(
        row_shades(colors),
        row()
            .key(format!("tags-open-{name}"))
            .role("button")
            .label(format!("Browse cards tagged {name}"))
            .help(format!("Browse cards tagged {name}"))
            .checked(selected)
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap_by(Space::GROUP)
            .pad_x(Space::GROUP)
            .pad_y(Space::INLINE)
            .rounded(Rounding::Control)
            .fill(theme::alpha(colors.text, 0.0))
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                click_tag(state, &open, tx);
            })
            .child(
                row()
                    .size(TILE, TILE)
                    .items_center()
                    .justify_center()
                    .rounded(Rounding::Control)
                    .fill(theme::alpha(colors.mauve, 0.16))
                    .child(components::icon(
                        &icons::TAG_THIN,
                        ACTION_GLYPH,
                        colors.mauve,
                    )),
            )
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
                            .w_full()
                            .min_w(0.0)
                            .help(notes_help(tag.notes)),
                    ),
            ),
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

/// A row's interaction: no fill at rest, a quiet one under the pointer.
fn row_shades(colors: Palette) -> Shades {
    Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: theme::alpha(colors.text, 0.0),
        ink: colors.text,
        hover: colors.surface0,
        press: colors.surface1,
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
    let colors = style.colors;
    col()
        .key(key)
        .w_full()
        .items_center()
        .gap_by(Space::RELATED)
        .pad(Space::SECTION)
        .rounded(Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .child(
            row()
                .size(TILE, TILE)
                .items_center()
                .justify_center()
                .rounded(Rounding::Control)
                .fill(theme::alpha(colors.mauve, 0.16))
                .child(components::icon(&icons::TAG_THIN, 18.0, colors.mauve)),
        )
        .child(
            text(title.to_owned())
                .font(theme::text_style(15.0, 600.0))
                .color(colors.text),
        )
        .child(
            text(detail.to_owned())
                .font(theme::text_style(13.0, 400.0))
                .color(colors.subtext)
                .align(rune::Align::Center)
                .wrap()
                .max_w(420.0)
                .w_full(),
        )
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
    let colors = style.colors;
    components::icon_button(
        key,
        glyph,
        theme::MOBILE_TOUCH_TARGET,
        ACTION_GLYPH,
        colors.subtext,
        colors.surface1,
    )
    .label(label)
    .help(label)
    .on_press_tx(handler)
}

/// A one-line input in its box. The key sits on the text itself, so a press
/// focuses the field.
fn line_input(style: Style, edit: &TextEdit, key: String) -> El {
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
        .rim(colors.surface1)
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
