//! Tags screen: the page header beside the tag list, and the dialog above it.
#![expect(
    clippy::too_many_arguments,
    clippy::unused_self,
    reason = "the screen renders one tree of builder elements"
)]

use ranki_model::TagUsage;
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::{Confirmation, State as AppState},
    components::{self, ButtonTone},
    icons,
    theme::{self, Bordered, Style},
};

use super::actions::{close_dialog, open_add, open_rename, submit};
use super::state::{State, is_child_of};

/// Width of the search field in the wide header.
const SEARCH_WIDTH: f32 = 280.0;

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
                        .gap(theme::SPACE_SECTION)
                        .px(px)
                        .pt(pt)
                        .pb(pb)
                        .child(self.header(state, style))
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
            .padding(theme::SPACE_SECTION)
            .pt(0.0)
            .gap(theme::SPACE_BLOCK)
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
                .gap(theme::SPACE_RELATED)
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
        let add = components::button(style, ButtonTone::Primary, "Add tag")
            .key("tags-add")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                open_add(state, tx);
            });
        if compact {
            col()
                .w_full()
                .gap(theme::SPACE_RELATED)
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(theme::SPACE_BLOCK)
                        .child(page_title(style))
                        .child(add),
                )
                .child(self.search_field(style).w_full())
        } else {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(theme::SPACE_BLOCK)
                .child(page_title(style))
                .child(
                    row()
                        .items_center()
                        .gap(theme::SPACE_RELATED)
                        .child(self.search_field(style).w(SEARCH_WIDTH))
                        .child(add),
                )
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
        let visible = self.visible();
        if visible.is_empty() {
            return empty_state(
                "tags-no-matches",
                "No matching tag",
                &format!("No tag matches \"{}\".", self.search.text.trim()),
                style,
            );
        }
        let colors = style.colors;
        let mut panel = col()
            .key("tags-list")
            .w_full()
            .min_w(0.0)
            .gap(theme::SPACE_INLINE)
            .padding(theme::SPACE_GROUP)
            .rounded(theme::Rounding::Panel)
            .fill(colors.base)
            .rim(colors.surface0);
        for tag in &visible {
            panel = panel.child(self.list_row(style, tag));
        }
        panel
    }

    fn list_row(&self, style: Style, tag: &TagUsage) -> El {
        let colors = style.colors;
        let name = tag.name.clone();
        let rename = name.clone();
        let remove = name.clone();
        let notes = tag.notes;
        row()
            .key(format!("tags-row-{name}"))
            .w_full()
            .min_w(0.0)
            .min_h(theme::MOBILE_TOUCH_TARGET)
            .items_center()
            .gap(theme::SPACE_RELATED)
            .padding(theme::SPACE_RELATED)
            .rounded(theme::Rounding::Control)
            .fill(colors.mantle)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(theme::SPACE_INLINE)
                    .child(
                        text(name.clone())
                            .font(theme::text_style(15.0, 600.0))
                            .color(colors.text)
                            .truncate()
                            .w_full()
                            .min_w(0.0)
                            .help_when_truncated(name.clone()),
                    )
                    .child(
                        text(notes_label(notes))
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.subtext)
                            .truncate()
                            .w_full()
                            .min_w(0.0),
                    ),
            )
            .child(icon_action(
                style,
                format!("tags-rename-{name}"),
                &icons::PENCIL,
                "Rename tag",
                move |state: &mut AppState, tx: &mut Tx| {
                    open_rename(state, &rename, tx);
                },
            ))
            .child(icon_action(
                style,
                format!("tags-delete-{name}"),
                &icons::TRASH,
                "Remove tag",
                move |state: &mut AppState, _tx: &mut Tx| {
                    let children = state
                        .tags
                        .tags
                        .iter()
                        .filter(|tag| is_child_of(&tag.name, &remove))
                        .count();
                    state.confirmation = Some(Confirmation::RemoveTag {
                        name: remove.clone(),
                        notes,
                        children,
                    });
                },
            ))
    }
}

/// The page's own title.
fn page_title(style: Style) -> El {
    components::page_title("Tags", style.colors.text)
        .role("heading")
        .level(1)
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
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .rounded(theme::Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .child(
            text(title.to_owned())
                .font(theme::text_style(15.0, 600.0))
                .color(colors.text),
        )
        .child(
            text(detail.to_owned())
                .font(theme::text_style(13.0, 400.0))
                .color(colors.subtext)
                .wrap()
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
fn line_input(style: Style, edit: &TextEdit, key: String) -> El {
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .h(theme::BUTTON_HEIGHT)
        .items_center()
        .px(theme::SPACE_RELATED)
        .gap(theme::SPACE_GROUP)
        .rounded(theme::Rounding::Control)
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
