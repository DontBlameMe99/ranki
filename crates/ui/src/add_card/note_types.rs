//! Note-type tabs and the cards that switch the form between them.

use crate::components::Tip;
use ranki_model::{NoteModel, StockModelKind};
use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Rounding},
};

use super::fields::reset_fields;
use super::open::refresh_with;
use super::preview::update_preview;
use super::style as s;
use crate::theme::Pad;

use crate::theme::Space;
/// Short name a stock kind shows as before the collection installs it.
const fn short_name(kind: StockModelKind) -> &'static str {
    match kind {
        StockModelKind::Basic => "Basic",
        StockModelKind::BasicAndReversed => "Basic + reversed",
        StockModelKind::BasicOptionalReversed => "Optional reversed",
        StockModelKind::BasicTyping => "Type the answer",
        StockModelKind::Cloze => "Cloze",
        StockModelKind::ImageOcclusion => "Image occlusion",
    }
}

/// Distinct note-type tabs, one per stored note type.
///
/// A stock type the collection has not installed yet keeps its short name, so
/// picking it installs the stock definition. Every stored type shows the name
/// it is stored under.
pub(super) fn note_tabs(models: &[NoteModel]) -> Vec<(String, usize)> {
    let mut tabs: Vec<(String, usize)> = StockModelKind::ALL
        .iter()
        .filter_map(|kind| {
            let (index, model) = models
                .iter()
                .enumerate()
                .filter(|(_, model)| StockModelKind::of(model) == Some(*kind))
                .min_by_key(|(_, model)| tab_rank(model, *kind))?;
            let label = if model.id == 0 {
                short_name(*kind).to_owned()
            } else {
                model.name.clone()
            };
            Some((label, index))
        })
        .collect();
    for (index, model) in models.iter().enumerate() {
        if !tabs.iter().any(|(_, chosen)| *chosen == index) {
            tabs.push((model.name.clone(), index));
        }
    }
    tabs
}

/// Ranks the models that read as one stock kind: an installed type before the
/// placeholder, and one whose own name is the stock name before a type that
/// only inherited the stock kind, so a clone never takes the stock tab.
fn tab_rank(model: &NoteModel, kind: StockModelKind) -> (bool, bool) {
    (
        model.id == 0,
        StockModelKind::from_name(&model.name) != Some(kind),
    )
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

/// The tooltip for one note-type tab. Its first words are the type's whole
/// name, since the tab cuts that name to fit and the tooltip is the only place
/// the rest of it shows.
fn tab_help(state: &AppState, index: usize) -> String {
    let Some(model) = state.models.get(index) else {
        return String::new();
    };
    let detail = StockModelKind::of(model)
        .map_or_else(|| custom_help(model), |kind| note_help(kind).to_owned());
    format!("{}: {detail}", model.name)
}

/// Imported note types have no known behavior, so the tooltip gives their shape.
/// Templates rather than cards: a cloze model's card count depends on its text.
fn custom_help(model: &NoteModel) -> String {
    format!(
        "{} and {}.",
        theme::counted(model.fields.len(), "field"),
        theme::counted(model.templates.len(), "card template")
    )
}

/// The type's name on its card: one line, cut with an ellipsis. The tab's own
/// tooltip names the type in full, so a cut name is still readable there.
fn note_name(label: &str, ink: Color) -> El {
    text(label)
        .font(s::type_title())
        .color(ink)
        .truncate()
        .grow(1.0)
        .min_w(0.0)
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

/// Columns in the wide type row: one per type, six at most.
#[expect(
    clippy::cast_precision_loss,
    reason = "the column count divides the row width"
)]
fn wide_columns(tabs: usize) -> f32 {
    tabs.clamp(1, 6) as f32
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
    } else if content_width >= 3.0 * tile_min + 2.0 * s::TYPE_GAP.px() {
        3.0
    } else if content_width >= 2.0 * tile_min + s::TYPE_GAP.px() {
        2.0
    } else {
        1.0
    };
    let width = (content_width - s::TYPE_GAP.px() * (columns - 1.0)) / columns;
    let min_width = if wide { width } else { tile_min };
    let card_height = if wide { s::TYPE_CARD_H } else { 68.0 };
    let mut bar = row()
        .key("add-types")
        .w_full()
        .gap_by(s::TYPE_GAP)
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
            row().items_center().gap_by(Space::GROUP)
        }
        .key(format!("add-model-tab-{index}"))
        .w(width)
        .min_w(min_width)
        .min_h(card_height)
        .h(card_height)
        .gap_by(Space::GROUP)
        .pad_y(s::TYPE_PAD)
        .pad_x(s::TYPE_SIDE_PAD)
        .rounded(Rounding::Panel)
        .rim(if selected {
            colors.mauve
        } else {
            colors.surface0
        })
        .fill(if selected {
            theme::alpha(colors.mauve, 0.12)
        } else {
            colors.base
        })
        .role("radio")
        .label(label.clone())
        .focus_selected(selected)
        .tip(tab_help(state, index))
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
            select_model(s, index, tx);
        });
        if !selected {
            card = card.hover_border(colors.surface1);
        }
        card = card
            .child(components::icon(
                icon,
                20.0,
                if selected {
                    colors.mauve
                } else {
                    colors.subtext
                },
            ))
            .child(note_name(label, ink));
        card = tile_help(card, colors, index, tab_help(state, index));
        bar = bar.child(card);
    }
    bar
}
/// A tile with its help target in its corner, where help shows: a finger
/// cannot hover the tile, so the same words its tooltip shows sit in a
/// target a tap opens.
#[expect(
    clippy::too_many_arguments,
    reason = "a tile takes its card, palette, tab index, and words"
)]
fn tile_help(
    card: El,
    colors: theme::Palette,
    index: usize,
    words: String,
) -> El {
    if !components::pointer::shows_help() {
        return card;
    }
    card.child(
        components::help_target(
            colors,
            format!("add-model-tab-{index}-help"),
            words,
        )
        .pin(None, Some(6.0), Some(6.0), None),
    )
}

/// Switches note type, installing a stock model when it is not yet in the collection.
///
/// Fields carry over by position, so a note that moves to a type with fewer
/// fields loses the text past the last one.
pub(super) fn select_model(state: &mut AppState, index: usize, tx: &mut Tx) {
    tx.instant();
    let Some(model) = state.models.get(index).cloned() else {
        return;
    };
    state.add.model_index = index;
    state.add.model_id = Some(model.id);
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
            // Point at the installed model before the reload re-resolves
            // by id. The placeholder id 0 resolves nowhere, and the
            // fallback in sync_model_index would drop the carried text.
            state.add.model_id = Some(installed.id);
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
