//! Note-type tabs and the cards that switch the form between them.

use ranki_model::{NoteModel, StockModelKind};
use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit as kit;

use crate::{app::State as AppState, components, icons, theme};

use super::fields::reset_fields;
use super::open::refresh_with;
use super::preview::update_preview;
use super::style as s;

/// Stock types the picker leaves out, so the form offers plain Basic over
/// Basic (type in the answer). A note written with one keeps its type, and
/// review still asks for the typed answer.
const fn is_hidden(kind: StockModelKind) -> bool {
    matches!(kind, StockModelKind::BasicTyping)
}

/// The type the form shows for a model. A hidden type reads as Basic, so a
/// note written with one never names a type the picker leaves out.
fn shown_kind(model: &NoteModel) -> Option<StockModelKind> {
    let kind =
        duplicate_base(&model.name).or_else(|| StockModelKind::of(model))?;
    Some(if is_hidden(kind) {
        StockModelKind::Basic
    } else {
        kind
    })
}

/// Distinct note-type tabs, preferring installed genanki models.
///
/// A note being edited keeps the type it was written with, so `editing`
/// narrows the tabs to that one type.
pub(super) fn note_tabs(
    models: &[NoteModel],
    editing: Option<usize>,
) -> Vec<(String, usize)> {
    if let Some(index) = editing {
        return models
            .get(index)
            .map(|model| vec![(tab_title(model), index)])
            .unwrap_or_default();
    }
    let mut tabs: Vec<(String, usize)> = StockModelKind::ALL
        .iter()
        .filter(|kind| !is_hidden(**kind))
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
            && duplicate_base(&model.name).is_none()
            && !tabs.iter().any(|(_, chosen)| *chosen == index)
        {
            tabs.push((model.name.clone(), index));
        }
    }
    tabs
}

/// Stock type an imported duplicate stands for. Anki renames a stock note type
/// with a trailing underscore when another note type already uses that name.
fn duplicate_base(name: &str) -> Option<StockModelKind> {
    let trimmed = name.trim();
    let base = trimmed.trim_end_matches('_');
    if base == trimmed {
        return None;
    }
    StockModelKind::from_name(base)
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

/// What each stock type asks, for the tab's tooltip.
const fn note_help(kind: StockModelKind) -> &'static str {
    match kind {
        StockModelKind::Basic => "Shows a front, then its back.",
        StockModelKind::BasicAndReversed => {
            "Shows a front and its back, then the back and its front."
        }
        StockModelKind::BasicOptionalReversed => {
            "Adds a back-to-front card when you fill Add Reverse."
        }
        StockModelKind::BasicTyping => {
            "You type the answer and see what you got right."
        }
        StockModelKind::Cloze => {
            "You hide parts of a sentence and fill in the blanks."
        }
        StockModelKind::ImageOcclusion => {
            "You cover parts of an image and name the hidden parts."
        }
    }
}

/// The tooltip for one note-type tab.
fn tab_help(state: &AppState, index: usize) -> String {
    let Some(model) = state.models.get(index) else {
        return String::new();
    };
    shown_kind(model)
        .map_or_else(|| custom_help(model), |kind| note_help(kind).to_owned())
}

/// Imported note types have no known behavior, so the tooltip gives their shape.
/// Templates rather than cards: a cloze model's card count depends on its text.
fn custom_help(model: &NoteModel) -> String {
    format!(
        "Custom note type with {} and {}.",
        counted(model.fields.len(), "field"),
        counted(model.templates.len(), "card template")
    )
}

fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// The tab label for a note type: the stock name, or an imported model's own.
fn tab_title(model: &NoteModel) -> String {
    shown_kind(model)
        .map_or_else(|| model.name.clone(), |kind| note_title(kind).to_owned())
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

/// Columns in the wide type row: one per type, six at most. The edit form
/// offers a single type and keeps one slot of the six rather than filling the
/// row.
#[expect(
    clippy::cast_precision_loss,
    reason = "the column count divides the row width"
)]
fn wide_columns(tabs: usize) -> f32 {
    let columns = if tabs > 1 { tabs.min(6) } else { 6 };
    columns as f32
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
        wide_columns(tabs.len())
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
        let kind = state.models.get(index).and_then(shown_kind);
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
        .help(tab_help(state, index));
        if state.add.edit.is_none() {
            card = card.cursor(rune::Cursor::Pointer).on_press_tx(
                move |s: &mut AppState, tx: &mut Tx| select_model(s, index, tx),
            );
        }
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

/// Switches note type, installing a stock model when it is not yet in the collection.
pub(super) fn select_model(state: &mut AppState, index: usize, tx: &mut Tx) {
    tx.instant();
    if state.add.edit.is_some() {
        return;
    }
    let Some(model) = state.models.get(index).cloned() else {
        return;
    };
    state.add.model_index = index;
    state.add.errors.clear();
    if model.id > 0 {
        reset_fields(state);
        update_preview(state);
        return;
    }
    let Some(kind) = StockModelKind::of(&model) else {
        return;
    };
    match state
        .store
        .ensure_model(kind)
        .map_err(|error| error.to_string())
    {
        Ok(installed) => {
            state.reload_collection();
            if let Some(found) = state.models.iter().position(|item| {
                item.name == installed.name
                    && StockModelKind::of(item) == Some(kind)
            }) {
                state.add.model_index = found;
            }
            refresh_with(state, false);
        }
        Err(error) => {
            state.add.errors.insert(
                "model".to_owned(),
                format!("Could not install {}: {error}", model.name),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{custom_help, shown_kind};
    use ranki_model::StockModelKind;

    #[test]
    fn a_custom_type_tooltip_counts_templates_not_cards() {
        let model = StockModelKind::Cloze.definition();
        assert_eq!(
            custom_help(&model),
            "Custom note type with 2 fields and 1 card template."
        );
    }

    #[test]
    fn a_hidden_or_renamed_stock_type_reads_as_its_stock_name() {
        let typing = StockModelKind::BasicTyping.definition();
        assert_eq!(shown_kind(&typing), Some(StockModelKind::Basic));
        let mut duplicate = StockModelKind::Basic.definition();
        duplicate.name = String::from("Basic_");
        duplicate.original_stock_kind = None;
        assert_eq!(shown_kind(&duplicate), Some(StockModelKind::Basic));
        let mut renamed = StockModelKind::Cloze.definition();
        renamed.name = String::from("Meine Karten");
        assert_eq!(shown_kind(&renamed), Some(StockModelKind::Cloze));
    }
}
