//! Controls and panels that make up the card form.
use ranki_model::NoteModel;
use rune::{
    El, Key, KeyEvent, Spring, TextEdit, Tx, col, el, row, text, tok::TextStyle,
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, UiAction},
    card_view, components, icons,
    theme::{self, Palette},
};

use super::{
    ColorTarget, State,
    actions::{
        apply_color, choose_tag, select_deck, select_model, sync_tags, tag_key,
        tag_suggestions, update_preview, validation,
    },
    handle,
    occlusion::upload_image,
};
/// Distinct note-type tabs, preferring installed genanki models.
pub(super) fn note_tabs(models: &[NoteModel]) -> Vec<(String, usize)> {
    let order = ["Basic", "Reversed", "Cloze", "Image Occlusion"];
    let mut tabs: Vec<(String, usize)> = Vec::new();
    for (index, model) in models.iter().enumerate() {
        let label = note_name(model);
        let rank = tab_rank(model);
        match tabs.iter_mut().find(|(name, _)| *name == label) {
            Some((_, chosen))
                if models
                    .get(*chosen)
                    .is_none_or(|existing| rank < tab_rank(existing)) =>
            {
                *chosen = index;
            }
            Some(_) => {}
            None => tabs.push((label, index)),
        }
    }
    tabs.sort_by_key(|(label, _)| {
        order
            .iter()
            .position(|name| name == label)
            .unwrap_or(order.len())
    });
    tabs
}

fn note_name(model: &NoteModel) -> String {
    let name = model.name.to_lowercase();
    if model.is_image_occlusion() || name.contains("occlusion") {
        "Image Occlusion".to_owned()
    } else if name.contains("cloze") {
        "Cloze".to_owned()
    } else if name.contains("reversed") {
        "Reversed".to_owned()
    } else if name.starts_with("basic") {
        "Basic".to_owned()
    } else {
        model.name.clone()
    }
}

fn tab_rank(model: &NoteModel) -> (bool, bool) {
    (
        model.id == 0,
        !model.name.to_ascii_lowercase().contains("genanki"),
    )
}

pub(super) fn deck_button(state: &AppState, _kit: &kit::Kit) -> El {
    let colors = state.colors();
    let name = state
        .add
        .deck_id
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map_or_else(
            || "Choose a deck".to_owned(),
            |deck| deck.name.replace("::", "  ›  "),
        );
    col()
        .gap(theme::SPACE_INLINE)
        .w((state.width - 2.0 * theme::PAGE_X).min(340.0))
        .max_w(340.0)
        .padding(theme::SPACE_RELATED)
        .radius(14.0)
        .fill(colors.surface0)
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.deck_anchor = rect;
        })
        .child(
            text("DECK")
                .font(TextStyle::new(11.0, 500.0))
                .color(colors.subtext),
        )
        .child(
            row()
                .key("add-deck-picker")
                .role("button")
                .label("Choose a deck")
                .gap(theme::SPACE_GROUP)
                .items_center()
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                    s.add.deck_picker = !s.add.deck_picker;
                    s.add.deck_filter.replace_text(String::new());
                    tx.instant();
                })
                .child(
                    text(name)
                        .font(TextStyle::new(14.0, 600.0))
                        .color(colors.text)
                        .truncate(),
                )
                .child(components::icon(
                    &icons::CHEVRON_DOWN,
                    16.0,
                    colors.subtext,
                )),
        )
}

pub(super) fn model_tabs(
    state: &AppState,
    tabs: &[(String, usize)],
    spring: Spring,
) -> El {
    let colors = state.colors();
    let add = &state.add;
    let [origin_x, origin_y] = add.note_tab_origin;
    let selected_position = tabs
        .iter()
        .position(|(_, index)| *index == state.add.model_index);
    let highlight = selected_position
        .and_then(|position| add.note_tab_rects.get(position))
        .copied()
        .filter(|[_, _, w, h]| *w > 0.0 && *h > 0.0)
        .map(|[x, y, w, h]| {
            el().key("add-model-tab-highlight")
                .animated_changes()
                .absolute(x - origin_x, y - origin_y)
                .size(w, h)
                .radius(9.0)
                .fill(theme::alpha(colors.mauve, 0.22))
                .motion(spring)
                .frame_motion(spring)
                .a11y_hidden()
        });
    let mut bar = row()
        .gap(theme::SPACE_INLINE)
        .padding(theme::SPACE_INLINE)
        .radius(12.0)
        .fill(colors.surface0)
        .flex_wrap()
        .shrink()
        .items_center()
        .role("radiogroup")
        .label("Note type")
        .on_layout_tx(|s: &mut AppState, [x, y, _, _], _| {
            s.add.note_tab_origin = [x, y];
        })
        .children(highlight);
    for (position, (label, index)) in tabs.iter().enumerate() {
        let index = *index;
        let selected = Some(position) == selected_position;
        let name = label.clone();
        bar = bar.child(
            row()
                .key(format!("add-model-tab-{position}"))
                .h(32.0)
                .px(theme::SPACE_RELATED)
                .items_center()
                .radius(9.0)
                .role("radio")
                .label(name.clone())
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    select_model(s, index);
                    tx.motion(spring);
                    tx.color_motion(rune::Spring::NONE);
                })
                .on_layout_tx(move |s: &mut AppState, rect, _| {
                    record_tab_rect(s, position, rect);
                })
                .child(text(name).font(TextStyle::new(13.0, 600.0)).color(
                    if selected {
                        colors.mauve
                    } else {
                        colors.subtext
                    },
                )),
        );
    }
    bar
}

fn record_tab_rect(state: &mut AppState, position: usize, rect: [f32; 4]) {
    let rects = &mut state.add.note_tab_rects;
    if rects.len() <= position {
        rects.resize(position.saturating_add(1), [0.0; 4]);
    }
    if let Some(slot) = rects.get_mut(position) {
        *slot = rect;
    }
}

/// One labelled note field with its formatting bar.
#[expect(
    clippy::too_many_arguments,
    reason = "field identity and palette belong together"
)]
pub(super) fn field_box(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
    index: usize,
    name: &str,
) -> El {
    let add = &state.add;
    let invalid = add.errors.contains_key("fields")
        || add.errors.contains_key(&format!("field:{index}"));
    let mut box_el = col()
        .key(format!("add-field-{index}"))
        .gap(theme::SPACE_INLINE)
        .px(theme::SPACE_BLOCK)
        .py(theme::SPACE_RELATED)
        .radius(16.0)
        .border(1.0, if invalid { colors.red } else { colors.surface1 })
        .fill(colors.base)
        .child(
            kit::TextArea::new(
                add.fields.get(index).unwrap_or(&add.fallback_field),
            )
            .plain()
            .wrap_anywhere()
            .width(None)
            .rows(2)
            .placeholder(name)
            .label(name)
            .on_edit(move |s: &mut AppState| field_at(&mut s.add, index))
            .on_change(move |s: &mut AppState, _| {
                s.add.errors.clear();
                update_preview(s);
            })
            .build(kit),
        );
    if index == 0 {
        box_el = box_el.child(toolbar(state, kit, colors, index));
    }
    if let Some(error) = add.errors.get(&format!("field:{index}")) {
        box_el = box_el.child(validation(error, colors));
    }
    col()
        .gap(theme::SPACE_GROUP)
        .child(
            text(name)
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.subtext),
        )
        .child(box_el)
}

pub(super) fn field_at(add: &mut State, index: usize) -> &mut TextEdit {
    add.fields.get_mut(index).unwrap_or(&mut add.fallback_field)
}

#[expect(clippy::too_many_arguments, reason = "field and markup pair")]
pub(super) fn wrap_markup(
    state: &mut AppState,
    index: usize,
    open: &str,
    close: &str,
) {
    if let Some(field) = state.add.fields.get_mut(index) {
        let (start, end) = field.range();
        let selected =
            field.text.get(start..end).unwrap_or_default().to_owned();
        field.insert(&format!("{open}{selected}{close}"));
        state.add.errors.clear();
        update_preview(state);
    }
}

/// Formatting buttons that wrap the current selection in Anki markup.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "toolbar identity, palette, and one ordered set of formatting buttons"
)]
fn toolbar(
    state: &AppState,
    _kit: &kit::Kit,
    colors: Palette,
    index: usize,
) -> El {
    let style = theme::Style::new(colors, state.theme());
    let mut row_el = row()
        .mt(theme::SPACE_RELATED)
        .py(theme::SPACE_GROUP)
        .border_sides([0.0, 0.0, 1.0, 0.0], colors.surface1)
        .flex_wrap()
        .gap(theme::SPACE_INLINE);
    for (label, tip, open, close) in [
        ("B", "Bold", "<b>", "</b>"),
        ("I", "Italic", "<i>", "</i>"),
        ("U", "Underline", "<u>", "</u>"),
        ("Code", "Code block", "<pre><code>", "</code></pre>"),
        ("Math", "Inline math", "\\(", "\\)"),
    ] {
        let glyph = match label {
            "Code" => Some(&icons::CODE),
            "Math" => Some(&icons::MATH),
            _ => None,
        };
        row_el = row_el.child(tool_button(
            style,
            colors,
            label,
            tip,
            glyph,
            move |s, _| {
                wrap_markup(s, index, open, close);
            },
        ));
    }
    row_el = row_el.child(tool_button(
        style,
        colors,
        "Image",
        "Insert image",
        Some(&icons::IMAGE),
        move |s: &mut AppState, tx: &mut Tx| upload_image(s, index, tx, false),
    ));
    for (label, tip, glyph, target) in [
        (
            "Text color",
            "Change text color",
            &icons::TEXT_COLOR,
            ColorTarget::Text,
        ),
        (
            "Highlight",
            "Highlight text",
            &icons::HIGHLIGHT,
            ColorTarget::Background,
        ),
    ] {
        row_el = row_el.child(
            tool_button(
                style,
                colors,
                label,
                tip,
                Some(glyph),
                move |s: &mut AppState, tx: &mut Tx| {
                    s.add.color_picker = Some((target, index));
                    s.add.color_hex.replace_text(String::new());
                    tx.instant();
                },
            )
            .on_layout_tx(move |s: &mut AppState, rect, _| {
                let slot = match target {
                    ColorTarget::Text => 0,
                    ColorTarget::Background => 1,
                };
                set_color_anchor(s, slot, rect);
            }),
        );
    }
    if state
        .models
        .get(state.add.model_index)
        .is_some_and(NoteModel::is_cloze)
    {
        for number in 1..=3 {
            let (open, close) = (format!("{{{{c{number}::"), "}}".to_owned());
            row_el = row_el.child(tool_button(
                style,
                colors,
                &format!("New c{number}"),
                format!("Insert cloze {number}"),
                None,
                move |s, _| wrap_markup(s, index, &open, &close),
            ));
        }
    }
    row_el
}

fn set_color_anchor(state: &mut AppState, slot: usize, rect: [f32; 4]) {
    if let Some(anchor) = state.add.color_anchors.get_mut(slot) {
        *anchor = rect;
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one button's visual and handler"
)]
fn tool_button(
    style: theme::Style,
    colors: Palette,
    label: &str,
    tip: impl Into<String>,
    glyph: Option<&'static rune::Icon>,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let content = glyph.map_or_else(
        || text(label.to_owned()),
        |icon| components::icon(icon, 16.0, colors.subtext),
    );
    components::interaction(
        components::tone_shades(components::ButtonTone::Neutral, style),
        row()
            .h(30.0)
            .px(theme::SPACE_RELATED)
            .radius(8.0)
            .items_center()
            .justify_center()
            .help(tip.into())
            .on_press_tx(on_press)
            .child(content),
    )
}

/// Tag chips and the entry field.
pub(super) fn tags_group(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
) -> El {
    let add = &state.add;
    let mut chips = row().flex_wrap().gap(theme::SPACE_GROUP).items_center();
    for (index, tag) in add.tag_chips.iter().enumerate() {
        chips = chips.child(
            row()
                .gap(theme::SPACE_INLINE)
                .px(10.0)
                .py(4.0)
                .radius(8.0)
                .fill(colors.surface0)
                .child(
                    text(tag.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(colors.text),
                )
                .child(
                    text("×")
                        .color(colors.overlay)
                        .role("button")
                        .label(format!("Remove {tag}"))
                        .on_press_tx(move |s: &mut AppState, _| {
                            let _ = s.add.tag_chips.remove(index);
                        }),
                ),
        );
    }
    let tags_input = col()
        .key("add-tags-input")
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.tag_anchor = rect;
        })
        .w(140.0)
        .child(
            kit::TextInput::new(&add.tags)
                .width(None)
                .placeholder("Add a tag")
                .label("Tags")
                .on_edit(|s: &mut AppState| &mut s.add.tags)
                .on_change(|s: &mut AppState, _| {
                    sync_tags(s);
                    s.add.errors.clear();
                })
                .on_key(|s: &mut AppState, event: &KeyEvent, _tx: &mut Tx| {
                    tag_key(s, event)
                })
                .build(kit),
        );
    let tags_row = chips.child(
        row()
            .min_w(140.0)
            .gap(theme::SPACE_GROUP)
            .items_center()
            .child(components::icon(&icons::TAG, 14.0, colors.mauve))
            .child(tags_input),
    );
    col()
        .gap(theme::SPACE_GROUP)
        .child(
            text("Tags")
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.subtext),
        )
        .child(
            col()
                .min_h(46.0)
                .px(theme::SPACE_RELATED)
                .py(theme::SPACE_GROUP)
                .radius(12.0)
                .border(1.0, colors.surface1)
                .child(tags_row),
        )
        .children(
            add.errors
                .get("tags")
                .map(|error| validation(error, colors)),
        )
}

/// Suggestions for the tag being typed, anchored to the tag input.
pub(super) fn tag_popup(state: &AppState) -> Option<El> {
    let suggestions = tag_suggestions(state);
    if suggestions.is_empty() {
        return None;
    }
    let colors = state.colors();
    let selected = state
        .add
        .tag_suggestion
        .min(suggestions.len().saturating_sub(1));
    let mut list = col().gap(theme::SPACE_INLINE);
    for (index, tag) in suggestions.iter().enumerate() {
        let label = tag.clone();
        list = list.child(
            row()
                .h(32.0)
                .px(theme::SPACE_RELATED)
                .items_center()
                .radius(8.0)
                .fill(if index == selected {
                    theme::alpha(colors.mauve, 0.2)
                } else {
                    colors.base
                })
                .color(if index == selected {
                    colors.mauve
                } else {
                    colors.text
                })
                .role("button")
                .label(label.clone())
                .on_press_tx(move |s: &mut AppState, _| {
                    choose_tag(s, index);
                })
                .child(text(label).color(if index == selected {
                    colors.mauve
                } else {
                    colors.text
                })),
        );
    }
    let [anchor_x, y, _w, h] = state.add.tag_anchor;
    let width = 280.0;
    let x = anchor_x.min(state.width - theme::PAGE_X - width).max(0.0);
    Some(
        col()
            .key("add-tag-popup")
            .absolute(x, y + h + theme::SPACE_GROUP)
            .w(width)
            .padding(theme::SPACE_INLINE)
            .radius(12.0)
            .border(1.0, colors.surface1)
            .fill(colors.mantle)
            .on_background_press_tx(|s: &mut AppState, _tx: &mut Tx| {
                s.add.tag_suggestions_dismissed = true;
            })
            .child(list),
    )
}

pub(super) fn preview_panel(state: &AppState, colors: Palette) -> El {
    let panel = col()
        .gap(theme::SPACE_BLOCK)
        .padding(theme::SPACE_SECTION)
        .min_h(300.0)
        .radius(24.0)
        .fill(colors.surface0);
    let Some(preview) = state.add.preview.as_ref() else {
        return panel
            .items_center()
            .justify_center()
            .child(text("Preview appears as you type").color(colors.overlay));
    };
    let max_width = theme::PREVIEW_WIDTH - 2.0 * theme::SPACE_SECTION;
    panel
        .items_center()
        .justify_center()
        .gap(theme::SPACE_GROUP)
        .child(
            text(preview.question.text.clone())
                .font(TextStyle::new(40.0, 400.0))
                .color(colors.text)
                .wrap_anywhere()
                .w_full(),
        )
        .child(card_view::media_column(
            state,
            &preview.question.media,
            colors,
            120.0,
            max_width,
        ))
        .child(el().w_full().h(1.0).fill(colors.surface1))
        .child(
            text(preview.answer.text.clone())
                .font(TextStyle::new(26.0, 700.0))
                .color(colors.mauve)
                .wrap_anywhere()
                .w_full(),
        )
        .child(card_view::media_column(
            state,
            &preview.answer.media,
            colors,
            120.0,
            max_width,
        ))
}

#[expect(clippy::too_many_arguments, reason = "footer style and label state")]
pub(super) fn footer(
    _state: &AppState,
    style: theme::Style,
    colors: Palette,
    editing: bool,
) -> El {
    row()
        .mt(theme::SPACE_SECTION)
        .mb(theme::SPACE_SECTION)
        .pt(theme::SPACE_BLOCK)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface1)
        .w_full()
        .items_center()
        .child(el().grow(1.0))
        .child(components::interaction(
            components::tone_shades(components::ButtonTone::Primary, style),
            row()
                .key("add-save")
                .role("button")
                .label("Add card")
                .h(48.0)
                .px(theme::SPACE_SECTION)
                .gap(theme::SPACE_GROUP)
                .items_center()
                .radius(14.0)
                .fill(colors.mauve)
                .color(style.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                    handle(s, UiAction::SaveNote, tx);
                })
                .child(components::icon(&icons::PLUS, 18.0, style.ink()))
                .child(
                    text(if editing { "Save" } else { "Add card" })
                        .color(style.ink()),
                )
                .child(components::keycap(colors, true, "Ctrl+Enter")),
        ))
}

/// Searchable deck list, anchored under the deck button.
pub(super) fn deck_popup(state: &AppState, kit: &kit::Kit) -> El {
    let colors = state.colors();
    let query = state.add.deck_filter.text.trim().to_lowercase();
    let mut list = col()
        .gap(theme::SPACE_INLINE)
        .max_h(220.0)
        .scroll(rune::ScrollSpec::default());
    let mut visible: usize = 0;
    for (index, deck) in state.decks.iter().enumerate() {
        if !query.is_empty() && !deck.name.to_lowercase().contains(&query) {
            continue;
        }
        visible = visible.saturating_add(1);
        let selected = state.add.deck_id == Some(deck.id);
        let name = deck.name.replace("::", "  ›  ");
        list =
            list.child(
                row()
                    .key(format!("add-deck-{index}"))
                    .role("button")
                    .label(name.clone())
                    .h(38.0)
                    .px(theme::SPACE_RELATED)
                    .gap(theme::SPACE_GROUP)
                    .items_center()
                    .radius(10.0)
                    .fill(if selected {
                        theme::alpha(colors.mauve, 0.18)
                    } else {
                        colors.base
                    })
                    .color(if selected { colors.mauve } else { colors.text })
                    .cursor(rune::Cursor::Pointer)
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        select_deck(s, index);
                        tx.instant();
                    })
                    .child(components::icon(&icons::BOOK, 16.0, colors.subtext))
                    .child(text(name).grow(1.0).truncate().color(
                        if selected { colors.mauve } else { colors.text },
                    )),
            );
    }
    if visible == 0 {
        list = list.child(
            text("No decks match")
                .color(colors.overlay)
                .padding(theme::SPACE_RELATED),
        );
    }
    let [x, y, w, h] = state.add.deck_anchor;
    col()
        .key("add-deck-popup")
        .absolute(x, y + h + theme::SPACE_INLINE)
        .w(w.max(320.0))
        .gap(theme::SPACE_INLINE)
        .padding(theme::SPACE_RELATED)
        .radius(16.0)
        .border(1.0, colors.surface1)
        .fill(colors.mantle)
        .shadow(4.0, 16.0, colors.crust)
        .child(
            kit::TextInput::new(&state.add.deck_filter)
                .width(None)
                .placeholder("Search decks")
                .label("Search decks")
                .on_edit(|s: &mut AppState| &mut s.add.deck_filter)
                .build(kit),
        )
        .child(list)
}

/// Swatch grid and hex entry for card markup colors.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "swatch grid and hex entry form one picker"
)]
pub(super) fn color_popup(
    state: &AppState,
    kit: &kit::Kit,
    target: ColorTarget,
    index: usize,
) -> El {
    let colors = state.colors();
    let theme = state.theme();
    let mut grid = row().flex_wrap().gap(theme::SPACE_INLINE);
    for (number, swatch) in theme::card_colors(theme).iter().enumerate() {
        let value = swatch.hex.to_owned();
        let preview = row()
            .size(30.0, 30.0)
            .radius(8.0)
            .border(1.0, theme::alpha(colors.text, 0.16))
            .fill(swatch.color.unwrap_or(colors.base));
        grid = grid.child(
            col()
                .key(format!("add-color-{number}"))
                .w(60.0)
                .gap(4.0)
                .items_center()
                .role("button")
                .label(swatch.name)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    apply_color(s, index, target, &value);
                    tx.instant();
                })
                .child(preview)
                .child(
                    text(swatch.name)
                        .font(TextStyle::new(10.0, 400.0))
                        .color(colors.subtext),
                ),
        );
    }
    let slot = match target {
        ColorTarget::Text => 0,
        ColorTarget::Background => 1,
    };
    let [anchor_x, y, _w, h] = state
        .add
        .color_anchors
        .get(slot)
        .copied()
        .unwrap_or_default();
    let width = 300.0;
    let x = anchor_x.min(state.width - width).max(0.0);
    col()
        .key("add-color-popup")
        .absolute(x, y + h)
        .w(width)
        .padding(theme::SPACE_RELATED)
        .gap(theme::SPACE_GROUP)
        .radius(16.0)
        .border(1.0, colors.surface1)
        .fill(colors.mantle)
        .shadow(4.0, 16.0, colors.crust)
        .child(
            text(target.label())
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text),
        )
        .child(grid)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .pt(theme::SPACE_GROUP)
                .gap(theme::SPACE_INLINE)
                .items_center()
                .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface1)
                .child(
                    kit::TextInput::new(&state.add.color_hex)
                        .width(None)
                        .placeholder("#cba6f7")
                        .label("Hex color")
                        .on_edit(|s: &mut AppState| &mut s.add.color_hex)
                        .on_key(
                            move |s: &mut AppState,
                                  event: &KeyEvent,
                                  tx: &mut Tx| {
                                if matches!(event.key, Key::Enter) {
                                    let value = s.add.color_hex.text.clone();
                                    if theme::parse_hex_color(&value).is_some()
                                    {
                                        apply_color(s, index, target, &value);
                                        tx.instant();
                                    }
                                    true
                                } else {
                                    false
                                }
                            },
                        )
                        .build(kit)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    components::button(
                        theme::Style::new(colors, state.theme()),
                        components::ButtonTone::Primary,
                        "Apply",
                    )
                    .h(30.0)
                    .px(theme::SPACE_RELATED)
                    .radius(8.0)
                    .on_press_tx(
                        move |s: &mut AppState, tx: &mut Tx| {
                            let value = s.add.color_hex.text.clone();
                            if theme::parse_hex_color(&value).is_some() {
                                apply_color(s, index, target, &value);
                                tx.instant();
                            }
                        },
                    ),
                ),
        )
}
