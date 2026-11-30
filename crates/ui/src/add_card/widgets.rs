//! Controls and panels that make up the card form.
use ranki_model::{MathSyntax, NoteModel, StockModelKind};
use rune::{
    Color, El, Icon, Key, KeyEvent, Span, TextEdit, Tx, col, el, rich, row,
    text,
    tok::{Family, TextStyle},
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, UiAction},
    card_view::{self, TextRun},
    components, icons,
    theme::{self, Palette},
};

use super::style as s;
use super::{
    ColorTarget, State,
    actions::{
        apply_color, choose_tag, select_deck, select_model, sync_tags, tag_key,
        tag_suggestions, update_preview, validation,
    },
    handle,
    occlusion::upload_image,
};

const fn text_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named("Inter, Liberation Sans"))
}

/// Distinct note-type tabs, preferring installed genanki models.
pub(super) fn note_tabs(models: &[NoteModel]) -> Vec<(String, usize)> {
    let mut tabs: Vec<(String, usize)> = StockModelKind::ALL
        .iter()
        .filter(|kind| **kind != StockModelKind::BasicTyping)
        .filter_map(|kind| {
            let (index, _) = models
                .iter()
                .enumerate()
                .filter(|(_, model)| StockModelKind::of(model) == Some(*kind))
                .min_by_key(|(_, model)| tab_rank(model))?;
            Some((note_title(*kind).to_owned(), index))
        })
        .collect();
    for (index, model) in models.iter().enumerate() {
        if StockModelKind::from_name(&model.name).is_none()
            && !is_imported_duplicate(&model.name)
            && !tabs.iter().any(|(_, chosen)| *chosen == index)
        {
            tabs.push((model.name.clone(), index));
        }
    }
    tabs
}

/// Anki renames an imported stock note type with a trailing underscore when
/// another note type already uses that name.
fn is_imported_duplicate(name: &str) -> bool {
    let trimmed = name.trim();
    let base = trimmed.trim_end_matches('_');
    base != trimmed && StockModelKind::from_name(base).is_some()
}

fn tab_rank(model: &NoteModel) -> (bool, bool) {
    (
        model.id == 0,
        !model.name.to_ascii_lowercase().contains("genanki"),
    )
}

const fn note_title(kind: StockModelKind) -> &'static str {
    match kind {
        StockModelKind::Basic => "Basic",
        StockModelKind::BasicAndReversed => "Basic + reversed",
        StockModelKind::BasicOptionalReversed => "Optional reversed",
        StockModelKind::BasicTyping => "Type the answer",
        StockModelKind::Cloze => "Cloze",
        StockModelKind::ImageOcclusion => "Image occlusion",
    }
}

fn note_name(label: &str, ink: Color, wide: bool) -> El {
    let name = text(label).font(s::type_title()).color(ink);
    if wide {
        name
    } else {
        name.wrap_anywhere().grow(1.0).min_w(0.0)
    }
}

fn note_icon(kind: StockModelKind) -> &'static Icon {
    match kind {
        StockModelKind::Basic => &icons::CARD_BASIC,
        StockModelKind::BasicAndReversed => &icons::CARD_BASIC_REVERSED,
        StockModelKind::BasicOptionalReversed => &icons::CARD_OPTIONAL_REVERSED,
        StockModelKind::BasicTyping => &icons::CARD_TYPE_ANSWER,
        StockModelKind::Cloze => &icons::CARD_CLOZE,
        StockModelKind::ImageOcclusion => &icons::CARD_OCCLUSION,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the card grid view contract includes content width"
)]
pub(super) fn note_cards(
    state: &AppState,
    _kit: &kit::Kit,
    tabs: &[(String, usize)],
    content_width: f32,
) -> El {
    let colors = state.colors();
    let wide = content_width >= s::NARROW_WIDTH;
    let tile_min = if wide { s::TYPE_MIN_W } else { 130.0 };
    let columns = if wide {
        6.0
    } else if content_width >= 3.0 * tile_min + 2.0 * s::TYPE_GAP {
        3.0
    } else if content_width >= 2.0 * tile_min + s::TYPE_GAP {
        2.0
    } else {
        1.0
    };
    let width = (content_width - s::TYPE_GAP * (columns - 1.0)) / columns;
    let min_width = if wide { width } else { tile_min };
    let card_height = if wide { s::TYPE_CARD_H } else { 68.0 };
    let mut bar = row()
        .key("add-types")
        .w_full()
        .gap(s::TYPE_GAP)
        .flex_wrap()
        .items_start()
        .role("radiogroup")
        .label("Note type");
    for (label, index) in tabs {
        let index = *index;
        let selected = index == state.add.model_index;
        let kind = state.models.get(index).and_then(StockModelKind::of);
        let icon = kind.map_or(&icons::CARD_BASIC, note_icon);
        let ink = if selected { colors.mauve } else { colors.text };
        let mut card = if wide {
            col()
        } else {
            row().items_center().gap(8.0)
        }
        .key(format!("add-model-tab-{index}"))
        .w(width)
        .min_w(min_width)
        .min_h(card_height)
        .h(card_height)
        .gap(6.0)
        .padding(s::TYPE_PAD)
        .radius(s::TYPE_RADIUS)
        .border(
            1.0,
            if selected {
                colors.mauve
            } else {
                colors.surface0
            },
        )
        .fill(if selected {
            theme::alpha(colors.mauve, 0.12)
        } else {
            colors.base
        })
        .role("radio")
        .label(label.clone())
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
            select_model(s, index);
            tx.instant();
        });
        if !selected {
            card = card.hover_border(colors.surface1);
        }
        bar = bar.child(
            card.child(components::icon(
                icon,
                20.0,
                if selected {
                    colors.mauve
                } else {
                    colors.subtext
                },
            ))
            .child(note_name(label, ink, wide)),
        );
    }
    bar
}

pub(super) fn deck_button(state: &AppState, _kit: &kit::Kit) -> El {
    let colors = state.colors();
    let name = state
        .add
        .deck_id
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map_or_else(
            || "Choose a deck".to_owned(),
            |deck| deck.name.replace("::", " › "),
        );
    let mut name_row = row().gap(4.0).items_center();
    let mut parts = name.split(" › ");
    if let Some(root) = parts.next() {
        name_row = name_row.child(
            text(root.to_owned())
                .font(s::deck_name())
                .color(colors.text),
        );
    }
    for part in parts {
        name_row = name_row
            .child(
                text("›")
                    .font(
                        TextStyle::new(15.0, 400.0)
                            .family(Family::Named("Inter, Liberation Sans")),
                    )
                    .color(colors.subtext),
            )
            .child(
                text(part.to_owned())
                    .font(s::deck_name())
                    .color(colors.text),
            );
    }
    row()
        .key("add-deck-picker")
        .role("button")
        .label("Choose a deck")
        .min_w(s::DECK_MIN_W)
        .min_h(s::DECK_MIN_H)
        .px(s::DECK_PAD_X)
        .py(s::DECK_PAD_Y)
        .gap(s::HEADER_GAP)
        .items_center()
        .justify_between()
        .radius(s::DECK_RADIUS)
        .fill(colors.surface0)
        .cursor(rune::Cursor::Pointer)
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.deck_anchor = rect;
        })
        .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
            s.add.deck_picker = !s.add.deck_picker;
            s.add.deck_filter.replace_text(String::new());
            tx.instant();
        })
        .child(
            col()
                .child(
                    text("DECK").font(s::deck_eyebrow()).color(colors.subtext),
                )
                .child(name_row),
        )
        .child(components::icon(&icons::CHEVRON_THIN, 20.0, colors.text))
}

/// One labelled note field with its formatting bar.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "field identity, palette, and editor styling belong together"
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
        || add.errors.contains_key(&format!("field:{index}"))
        || add.errors.contains_key(&format!("math:{index}"));
    let focused = add.fields.get(index).is_some_and(|field| field.focused);
    let model = state.models.get(add.model_index);
    let cloze = model.is_some_and(NoteModel::is_cloze);
    let occlusion = model.is_some_and(NoteModel::is_image_occlusion);
    let occlusion_field = occlusion && (index == 2 || index == 3);
    let back_extra = name.eq_ignore_ascii_case("Back Extra");
    let display_name = if back_extra { "Back extra" } else { name };
    let placeholder = if back_extra {
        "Notes shown on the back of every card"
    } else {
        name
    };
    let hint = if occlusion {
        None
    } else if index == 0 && cloze {
        Some("Wrap a word in {{c1::…}}")
    } else if name.eq_ignore_ascii_case("Back Extra") {
        Some("Optional")
    } else {
        None
    };
    let mut field_kit = kit.clone();
    field_kit.metrics.text_area = Some(rune_kit::TextAreaMetrics {
        style: if occlusion_field {
            s::occlusion_text()
        } else {
            s::field_text()
        },
        padding: s::FIELD_PAD,
    });
    field_kit.metrics.text_area_min_height = Some(0.0);
    if occlusion_field {
        field_kit.c.text_base = colors.subtext;
    }
    let min_height = if occlusion_field {
        s::OCCLUSION_TEXT_MIN_H
    } else if name.eq_ignore_ascii_case("Back Extra") {
        s::BACK_MIN_H
    } else {
        s::FIELD_MIN_H
    };
    let mut editor = kit::TextArea::new(
        add.fields.get(index).unwrap_or(&add.fallback_field),
    )
    .plain()
    .wrap_anywhere()
    .width(None)
    .rows(2)
    .placeholder(placeholder.to_owned())
    .label(display_name.to_owned())
    .on_edit(move |s: &mut AppState| field_at(&mut s.add, index))
    .on_change(move |s: &mut AppState, _| {
        s.add.errors.clear();
        update_preview(s);
    });
    if cloze && !occlusion {
        let field = add.fields.get(index).unwrap_or(&add.fallback_field);
        editor = editor.spans(cloze_marker_spans(&field.text, colors));
    }
    let mut editor_el = editor.build(&field_kit).h(min_height);
    if occlusion_field {
        editor_el = editor_el.color(colors.subtext);
    }
    let outline = if invalid {
        colors.red
    } else if focused {
        colors.mauve
    } else {
        colors.surface0
    };
    let mut box_el = col()
        .key(format!("add-field-{index}"))
        .min_h(min_height)
        .radius(s::EDITOR_RADIUS)
        .clip_rounded(s::EDITOR_RADIUS)
        .border(1.0, outline)
        .fill(colors.base);
    if index == 0 {
        box_el = box_el.child(toolbar(state, colors, index));
    }
    box_el = box_el.child(editor_el);
    let field_error = add
        .errors
        .get(&format!("field:{index}"))
        .or_else(|| add.errors.get(&format!("math:{index}")));
    if let Some(error) = field_error {
        box_el = box_el.child(validation(error, colors).px(16.0).pb(6.0));
    }
    box_el = box_el.child(
        el().absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .radius(s::EDITOR_RADIUS)
            .border(1.0, outline)
            .a11y_hidden(),
    );
    col()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_between()
                .flex_wrap()
                .items_center()
                .child(
                    text(display_name.to_owned())
                        .font(s::field_label())
                        .color(colors.subtext),
                )
                .children(hint.map(|value| {
                    text(value.to_owned())
                        .font(text_style(13.0, 400.0))
                        .color(colors.subtext)
                })),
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

fn cloze_marker_spans(content: &str, colors: Palette) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(found) =
        content.get(cursor..).and_then(|rest| rest.find("{{c"))
    {
        let start = cursor.saturating_add(found);
        let digits_start = start.saturating_add(3);
        let digits = content.get(digits_start..).map_or(0, |rest| {
            rest.bytes().take_while(u8::is_ascii_digit).count()
        });
        if digits == 0 {
            cursor = digits_start;
            continue;
        }
        let digits_end = digits_start.saturating_add(digits);
        if !content
            .get(digits_end..)
            .is_some_and(|rest| rest.starts_with("::"))
        {
            cursor = digits_end;
            continue;
        }
        let body_start = digits_end.saturating_add(2);
        let Some(close) =
            content.get(body_start..).and_then(|rest| rest.find("}}"))
        else {
            break;
        };
        let end = body_start.saturating_add(close).saturating_add(2);
        let ordinal = content[digits_start..digits_end]
            .parse::<usize>()
            .unwrap_or(1);
        let fill = if ordinal == 1 {
            theme::alpha(colors.mauve, 0.2)
        } else {
            theme::alpha(colors.blue, 0.2)
        };
        spans.push(Span::new(start, end).bg(fill, s::CLOZE_SPAN_PAD_X).color(
            if ordinal == 1 {
                colors.mauve
            } else {
                colors.blue
            },
        ));
        cursor = end;
    }
    spans
}

/// Formatting buttons that wrap the current selection in Anki markup.
fn toolbar(state: &AppState, colors: Palette, index: usize) -> El {
    let mut row_el = row()
        .py(s::TOOLBAR_PAD_Y)
        .px(s::TOOLBAR_PAD_X)
        .gap(s::TOOLBAR_GAP)
        .flex_wrap()
        .items_center()
        .fill(colors.mantle)
        .border_sides([0.0, 0.0, 1.0, 0.0], colors.surface0);
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    let (math_open, math_close) = if syntax == MathSyntax::Typst {
        ("$", "$")
    } else {
        ("\\(", "\\)")
    };
    for (label, tip, open, close) in [
        ("B", "Bold", "<b>", "</b>"),
        ("I", "Italic", "<i>", "</i>"),
        ("U", "Underline", "<u>", "</u>"),
        ("Code", "Code block", "<pre><code>", "</code></pre>"),
        ("Math", "Inline math", math_open, math_close),
    ] {
        row_el =
            row_el.child(tool_button(colors, label, tip, None, move |s, _| {
                wrap_markup(s, index, open, close);
            }));
    }
    row_el = row_el.child(tool_button(
        colors,
        "Image",
        "Insert image",
        Some((&icons::TOOL_IMAGE, 20.0)),
        move |s: &mut AppState, tx: &mut Tx| upload_image(s, index, tx, false),
    ));
    if state
        .models
        .get(state.add.model_index)
        .is_some_and(NoteModel::is_cloze)
        && !state
            .models
            .get(state.add.model_index)
            .is_some_and(NoteModel::is_image_occlusion)
    {
        row_el = row_el
            .child(el().grow(1.0))
            .child(cloze_button(colors, index));
    }
    row_el
}

#[expect(
    dead_code,
    reason = "color buttons stay available to the color picker"
)]
fn color_buttons(colors: Palette, index: usize) -> Vec<El> {
    [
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
    ]
    .into_iter()
    .map(|(label, tip, glyph, target)| {
        tool_button(
            colors,
            label,
            tip,
            Some((glyph, 16.0)),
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
        })
    })
    .collect()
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
    colors: Palette,
    label: &str,
    tip: impl Into<String>,
    glyph: Option<(&'static Icon, f32)>,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let content = match label {
        "I" => text(label.to_owned())
            .font(s::toolbar_button().italic())
            .color(colors.text),
        "U" => rich(
            label.to_owned(),
            vec![Span::new(0, label.len()).underline(colors.text)],
        )
        .font(s::toolbar_button())
        .color(colors.text),
        "Code" => text("</>".to_owned())
            .font(s::toolbar_button())
            .color(colors.text),
        "Math" => text("Σ".to_owned())
            .font(s::toolbar_button())
            .color(colors.text),
        _ => glyph.map_or_else(
            || {
                text(label.to_owned())
                    .font(s::toolbar_button())
                    .color(colors.text)
            },
            |(icon, size)| components::icon(icon, size, colors.text),
        ),
    };
    components::interaction(
        components::Shades {
            border: colors.surface0,
            fill: Color::TRANSPARENT,
            ink: colors.text,
            hover: theme::blend(colors.surface0, colors.surface1, 0.5),
            press: colors.surface1,
            focus: colors.mauve,
        },
        row()
            .min_w(s::TOOLBAR_BUTTON_H)
            .min_h(s::TOOLBAR_BUTTON_H)
            .px(10.0)
            .radius(s::TOOLBAR_RADIUS)
            .border(1.0, colors.surface0)
            .fill(Color::TRANSPARENT)
            .color(colors.text)
            .items_center()
            .justify_center()
            .gap(6.0)
            .help(tip.into())
            .on_press_tx(on_press)
            .child(content),
    )
}

fn cloze_button(colors: Palette, index: usize) -> El {
    components::interaction(
        components::Shades {
            border: colors.mauve,
            fill: colors.mauve,
            ink: colors.crust,
            hover: colors.mauve,
            press: colors.mauve,
            focus: colors.crust,
        },
        row()
            .min_w(s::TOOLBAR_BUTTON_H)
            .min_h(s::TOOLBAR_BUTTON_H)
            .px(10.0)
            .radius(s::TOOLBAR_RADIUS)
            .border(1.0, colors.mauve)
            .fill(colors.mauve)
            .color(colors.crust)
            .items_center()
            .justify_center()
            .gap(6.0)
            .help("Cloze")
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| {
                wrap_markup(s, index, "{{c1::", "}}");
            })
            .child(text("Cloze").font(s::toolbar_button()).color(colors.crust))
            .child(
                row()
                    .px(8.0)
                    .py(3.0)
                    .radius(6.0)
                    .fill(colors.surface0)
                    .child(
                        text("Ctrl+Shift+C")
                            .font(s::keycap())
                            .color(colors.subtext),
                    ),
            ),
    )
}

fn accent_keycap(colors: Palette, label: impl Into<String>) -> El {
    row()
        .px(8.0)
        .py(3.0)
        .radius(6.0)
        .fill(theme::alpha(colors.crust, 0.18))
        .color(colors.crust)
        .child(text(label.into()).font(s::keycap()).color(colors.crust))
}

fn tag_chip(tag: &str, index: usize, colors: Palette) -> El {
    let remove = row()
        .size(28.0, 28.0)
        .radius(8.0)
        .items_center()
        .justify_center()
        .role("button")
        .label(format!("Remove {tag}"))
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |s: &mut AppState, _| {
            let _ = s.add.tag_chips.remove(index);
        })
        .child(text("×").font(s::chip_remove()).color(colors.subtext));
    row()
        .min_h(s::CHIP_H)
        .px(6.0)
        .pl(12.0)
        .gap(6.0)
        .items_center()
        .radius(s::CHIP_RADIUS)
        .fill(colors.surface0)
        .child(
            text(tag.to_owned())
                .font(text_style(14.0, 400.0))
                .color(colors.text),
        )
        .child(remove)
}

/// Tag chips and the entry field.
pub(super) fn tags_group(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
) -> El {
    let add = &state.add;
    let mut tags = row()
        .flex_wrap()
        .gap(theme::SPACE_GROUP)
        .items_center()
        .child(components::icon(&icons::TAG_THIN, 18.0, colors.mauve));
    for (index, tag) in add.tag_chips.iter().enumerate() {
        tags = tags.child(tag_chip(tag, index, colors));
    }
    let tags_input = col()
        .key("add-tags-input")
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.tag_anchor = rect;
        })
        .grow(1.0)
        .min_w(s::TAG_INPUT_MIN_W)
        .child(
            kit::TextInput::new(&add.tags)
                .plain()
                .width(None)
                .text_style(text_style(15.0, 400.0))
                .height(s::CHIP_H)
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
                .build(kit)
                .min_w(120.0)
                .fill(Color::TRANSPARENT),
        );
    let tags_row = tags.child(tags_input);
    col()
        .gap(8.0)
        .child(text("Tags").font(s::field_label()).color(colors.subtext))
        .child(
            col()
                .min_h(s::TAG_MIN_H)
                .px(s::TAG_PAD_X)
                .py(s::TAG_PAD_Y)
                .radius(16.0)
                .border(1.0, colors.surface0)
                .fill(colors.base)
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
    let x = anchor_x
        .min(
            state.width
                - theme::page_padding(theme::compact_content(state.width)).0
                - width,
        )
        .max(0.0);
    Some(
        components::popup(
            colors,
            "add-tag-popup",
            x,
            y + h + theme::SPACE_GROUP,
            width,
        )
        .padding(theme::SPACE_INLINE)
        .radius(12.0)
        .on_background_press_tx(|s: &mut AppState, _tx: &mut Tx| {
            s.add.tag_suggestions_dismissed = true;
        })
        .child(list),
    )
}
#[expect(
    clippy::too_many_lines,
    reason = "preview panel composes the two card sides and their media"
)]
pub(super) fn preview_panel(state: &AppState, colors: Palette) -> El {
    let fields: Vec<String> = state
        .add
        .fields
        .iter()
        .map(|field| field.text.clone())
        .collect();
    let cards = state
        .models
        .get(state.add.model_index)
        .map_or(0, |model| model.card_ordinals(&fields).len());
    let mut panel = col()
        .key("add-preview")
        .gap(s::PREVIEW_GAP)
        .padding(s::PREVIEW_PAD)
        .radius(s::PREVIEW_RADIUS)
        .fill(colors.surface0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .justify_between()
                .child(
                    text("Preview")
                        .font(s::preview_heading())
                        .color(colors.text),
                )
                .child(
                    text(format!(
                        "{cards} {}",
                        if cards == 1 { "card" } else { "cards" }
                    ))
                    .font(s::footer_muted())
                    .color(colors.subtext),
                ),
        );
    let Some(preview) = state.add.preview.as_ref() else {
        let blocked = state
            .add
            .errors
            .iter()
            .find(|(key, _)| {
                key.starts_with("field:") || key.starts_with("math:")
            })
            .map(|(_, message)| message.clone());
        let (message, color) = blocked.map_or_else(
            || (String::from("Preview appears as you type"), colors.subtext),
            |message| (message, colors.red),
        );
        return panel.child(
            text(message)
                .font(s::footer_muted())
                .color(color)
                .wrap_anywhere()
                .w_full(),
        );
    };
    let max_width = s::PREVIEW_W - 2.0 * s::PREVIEW_PAD;
    let mut question_spans =
        run_spans(&preview.question.text, &preview.question.runs);
    for span in bracket_spans(&preview.question.text, colors.mauve) {
        question_spans.push(span);
    }
    question_spans.sort_by_key(|span| span.start);
    panel = panel.child(preview_body(
        &preview.question.text,
        question_spans,
        colors.text,
        s::PREVIEW_QUESTION_MIN_H,
    ));
    if !preview.question.media.is_empty() {
        panel = panel.child(card_view::media_column(
            state,
            &preview.question.media,
            colors,
            120.0,
            max_width,
        ));
    }
    panel =
        panel
            .child(components::divider(colors.surface1))
            .child(preview_body(
                &preview.answer.text,
                answer_spans(
                    &preview.question.text,
                    &preview.answer.text,
                    colors.mauve,
                ),
                colors.text,
                0.0,
            ));
    if !preview.answer.media.is_empty() {
        panel = panel.child(card_view::media_column(
            state,
            &preview.answer.media,
            colors,
            120.0,
            max_width,
        ));
    }
    panel
}
#[expect(
    clippy::too_many_arguments,
    reason = "preview text, spans, ink, and height belong together"
)]
fn preview_body(
    content: &str,
    spans: Vec<Span>,
    base: Color,
    min_height: f32,
) -> El {
    rich(content.to_owned(), spans)
        .font(s::preview_body())
        .color(base)
        .wrap_anywhere()
        .w_full()
        .min_h(min_height)
}

fn run_spans(content: &str, runs: &[TextRun]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    for run in runs {
        let start = cursor;
        cursor = cursor.saturating_add(run.text.len());
        if start >= content.len() {
            break;
        }
        if let Some(color) = run.foreground {
            spans
                .push(Span::new(start, cursor.min(content.len())).color(color));
        }
    }
    spans
}

fn bracket_spans(content: &str, ink: Color) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) =
        content.get(cursor..).and_then(|rest| rest.find('['))
    {
        let open = cursor.saturating_add(relative);
        let Some(close) = content
            .get(open..)
            .and_then(|rest| rest.find(']'))
            .map(|at| open.saturating_add(at).saturating_add(1))
        else {
            break;
        };
        spans.push(Span::new(open, close).color(ink).weight(600.0));
        cursor = close;
    }
    spans
}

fn answer_spans(question: &str, answer: &str, ink: Color) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut q = 0usize;
    let mut a = 0usize;
    while let Some(relative) = question.get(q..).and_then(|rest| rest.find('['))
    {
        let open = q.saturating_add(relative);
        let Some(close) = question
            .get(open..)
            .and_then(|rest| rest.find(']'))
            .map(|at| open.saturating_add(at).saturating_add(1))
        else {
            break;
        };
        let before = question.get(q..open).unwrap_or("");
        a = after_text(answer, before, a);
        let next = question
            .get(close..)
            .and_then(|rest| rest.find('['))
            .map_or(question.len(), |at| close.saturating_add(at));
        let after = question.get(close..next).unwrap_or("");
        let end = if after.is_empty() {
            answer.len()
        } else {
            find_text(answer, after, a).unwrap_or(answer.len())
        };
        if a < end {
            spans.push(Span::new(a, end).color(ink).weight(700.0));
        }
        a = end;
        q = next;
    }
    spans
}

fn find_text(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from);
    }
    haystack
        .get(from..)
        .and_then(|rest| rest.find(needle))
        .map(|at| from.saturating_add(at))
}

fn after_text(haystack: &str, needle: &str, from: usize) -> usize {
    find_text(haystack, needle, from).map_or(from, |at| {
        at.saturating_add(needle.len()).min(haystack.len())
    })
}

#[expect(clippy::too_many_arguments, reason = "footer style and label state")]
pub(super) fn footer(
    _state: &AppState,
    style: theme::Style,
    colors: Palette,
    editing: bool,
) -> El {
    row()
        .pt(s::FOOTER_PAD_TOP)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .w_full()
        .gap(16.0)
        .flex_wrap()
        .items_center()
        .child(el().grow(1.0))
        .child(components::interaction(
            components::tone_shades(components::ButtonTone::Primary, style),
            row()
                .key("add-save")
                .role("button")
                .label("Add card")
                .min_h(s::PRIMARY_H)
                .px(s::PRIMARY_PAD_X)
                .gap(8.0)
                .items_center()
                .radius(s::PRIMARY_RADIUS)
                .fill(colors.mauve)
                .color(style.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                    handle(s, UiAction::SaveNote, tx);
                })
                .child(components::icon(&icons::PLUS_THIN, 20.0, style.ink()))
                .child(
                    text(if editing { "Save" } else { "Add card" })
                        .font(s::type_title())
                        .color(style.ink()),
                )
                .child(accent_keycap(colors, "Ctrl+Enter")),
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
                    .h(theme::COMPACT_BUTTON_HEIGHT)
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
    components::popup(
        colors,
        "add-deck-popup",
        x,
        y + h + theme::SPACE_INLINE,
        w.max(320.0),
    )
    .gap(theme::SPACE_INLINE)
    .padding(theme::SPACE_RELATED)
    .radius(16.0)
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
    components::popup(colors, "add-color-popup", x, y + h, width)
        .padding(theme::SPACE_RELATED)
        .gap(theme::SPACE_GROUP)
        .radius(16.0)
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
                    .h(theme::COMPACT_BUTTON_HEIGHT)
                    .px(theme::SPACE_RELATED)
                    .radius(theme::CONTROL_RADIUS)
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
