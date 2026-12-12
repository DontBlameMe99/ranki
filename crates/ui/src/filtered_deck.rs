//! The filtered deck dialog: saved searches, limits, order and preview delays.

use crate::components::Tip;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use rune::{Cursor, Cx, El, TextEdit, Tx, col, row, text};
use rune_kit as kit;
use std::sync::Arc;

use crate::app::{State as AppState, ToastKind};
use crate::browse::{AfterWrite, Outcome, queue_write};
use crate::components;
use crate::components::Tone;
use crate::icons;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{self, Style};

/// Whether the dialog is closed, creating a deck, or editing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Create,
    Edit(Id),
}

/// The dialog's editable form.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent Anki filtered deck option"
)]
pub struct State {
    /// The dialog's mode, or `None` while it is closed.
    pub open: Option<Mode>,
    pub name: TextEdit,
    pub search: TextEdit,
    pub limit: TextEdit,
    pub order: FilteredOrder,
    /// Whether the ordering listbox is open.
    pub order_open: bool,
    pub second_search: TextEdit,
    pub second_limit: TextEdit,
    pub reschedule: bool,
    pub preview_again: TextEdit,
    pub preview_hard: TextEdit,
    pub preview_good: TextEdit,
    pub error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            name: TextEdit::new(""),
            search: TextEdit::new(""),
            limit: TextEdit::new("100"),
            order: FilteredOrder::Due,
            order_open: false,
            second_search: TextEdit::new(""),
            second_limit: TextEdit::new("20"),
            reschedule: true,
            preview_again: TextEdit::new("60"),
            preview_hard: TextEdit::new("600"),
            preview_good: TextEdit::new("0"),
            error: None,
        }
    }
}

impl State {
    /// Whether the dialog is on screen.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// Opens the dialog for a new filtered deck, seeded from the current deck name.
pub fn open_create(state: &mut AppState) {
    let hint = state
        .selected
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map_or_else(String::new, |deck| deck.name.clone());
    state.filtered_deck = State {
        open: Some(Mode::Create),
        name: TextEdit::new(format!("Filtered: {hint}")),
        search: TextEdit::new(format!("deck:\"{hint}\"")),
        ..State::default()
    };
}

/// Opens the dialog to edit an existing filtered deck.
pub fn open_edit(state: &mut AppState, deck_id: Id) {
    let Ok(Some(definition)) = state.store.filtered_deck(deck_id) else {
        return;
    };
    let name = state
        .decks
        .iter()
        .find(|deck| deck.id == deck_id)
        .map_or_else(String::new, |deck| deck.name.clone());
    let first = definition.terms.first();
    let second = definition.terms.get(1);
    state.filtered_deck = State {
        open: Some(Mode::Edit(deck_id)),
        name: TextEdit::new(name),
        search: TextEdit::new(first.map_or("", |term| term.search.as_str())),
        limit: TextEdit::new(first.map_or(100, |term| term.limit).to_string()),
        order: first.map_or(FilteredOrder::Due, |term| term.order),
        second_search: TextEdit::new(
            second.map_or("", |term| term.search.as_str()),
        ),
        second_limit: TextEdit::new(
            second.map_or(20, |term| term.limit).to_string(),
        ),
        reschedule: definition.reschedule,
        preview_again: TextEdit::new(definition.preview_again_secs.to_string()),
        preview_hard: TextEdit::new(definition.preview_hard_secs.to_string()),
        preview_good: TextEdit::new(definition.preview_good_secs.to_string()),
        ..State::default()
    };
}

/// Closes the dialog without writing anything.
pub fn close(state: &mut AppState) {
    state.filtered_deck = State::default();
}

/// Validates the form, builds or updates the deck, and closes on success.
pub fn save(state: &mut AppState, _tx: &mut Tx) {
    let definition = match read_form(state) {
        Ok(definition) => definition,
        Err(error) => {
            state.filtered_deck.error = Some(error);
            return;
        }
    };
    let name = state.filtered_deck.name.text.trim().to_owned();
    if name.is_empty() {
        state.filtered_deck.error =
            Some(String::from("Deck name cannot be empty"));
        return;
    }
    let mode = state.filtered_deck.open;
    state.filtered_deck = State::default();
    queue_write(state, move |store| {
        let result = match mode {
            Some(Mode::Edit(deck_id)) => store
                .update_filtered_deck(deck_id, &definition, false)
                .map(|cards| (deck_id, cards)),
            _ => store.create_filtered_deck(&name, &definition, false),
        };
        match result {
            Ok((deck_id, cards)) => Outcome {
                select_deck: Some(deck_id),
                after: AfterWrite::Decks,
                toast: Some((
                    ToastKind::Success,
                    format!("Filtered deck ready with {cards} cards"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("save the filtered deck"),
                after: AfterWrite::Decks,
                ..Outcome::default()
            },
        }
    });
    state.persist_ui();
}

/// Refills a filtered deck and reports how many cards it holds.
pub fn rebuild(state: &mut AppState, deck_id: Id) {
    queue_write(state, move |store| {
        match store.rebuild_filtered_deck(deck_id) {
            Ok(cards) => Outcome {
                toast: Some((
                    ToastKind::Success,
                    format!("Rebuilt with {cards} cards"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("rebuild the deck"),
                ..Outcome::default()
            },
        }
    });
}

/// Puts every card in a filtered deck back in its home deck.
pub fn empty(state: &mut AppState, deck_id: Id) {
    queue_write(state, move |store| {
        match store.empty_filtered_deck(deck_id) {
            Ok(cards) => Outcome {
                toast: Some((
                    ToastKind::Success,
                    format!("{cards} cards returned to their home decks"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("empty the deck"),
                ..Outcome::default()
            },
        }
    });
}

/// A row of form fields, or the same fields stacked full width where help
/// shows: beside a help target a narrow field cuts its label off, so on
/// touch each field takes the row's width and its target sits at its end.
fn field_row(fields: Vec<El>) -> El {
    if components::pointer::shows_help() {
        col()
            .w_full()
            .gap_by(Space::BLOCK)
            .children(fields.into_iter().map(|field| field.w_full().grow(0.0)))
    } else {
        row().w_full().gap_by(Space::BLOCK).children(fields)
    }
}
/// The dialog, mounted above the shell, or nothing while closed.
///
/// The ordering field's listbox is a layer overlay of its own, so it is pushed
/// after the panel: mounted before it, the listbox would take the panel's place
/// in the layer, and Rune would read the moved panel as a new element and
/// remount the whole dialog on every open.
#[expect(
    clippy::too_many_lines,
    reason = "the form is one layout sequence, as in the deck options dialog"
)]
#[expect(
    clippy::needless_pass_by_ref_mut,
    reason = "the module contract receives the view context"
)]
pub fn dialog(state: &AppState, cx: &mut Cx<AppState>, layer: &mut Vec<El>) {
    if !state.filtered_deck.is_open() {
        return;
    }
    let mut popups = Vec::new();
    let form = &state.filtered_deck;
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) =
        components::dialog_size(state, cx, 460.0, 720.0);
    let order_width = cx
        .layout_size("filtered-deck-order-trigger")
        .map_or(0.0, |size| size[0]);
    let title = if form.open == Some(Mode::Create) {
        "Filtered deck"
    } else {
        "Edit filter"
    };

    let mut body = col()
        .w_full()
        .gap_by(Space::BLOCK)
        .child(
            components::LabelledField::new(&kit, "Name", &form.name)
                .placeholder("Filtered deck name")
                .on_edit(|state: &mut AppState| &mut state.filtered_deck.name)
                .build(),
        )
        .child(field_row(vec![
            col().grow(1.0).min_w(0.0).child(
                components::LabelledField::new(&kit, "Search", &form.search)
                    .colors(colors)
                    .help("Search terms that pick the cards, as in tag:exam is:due.")
                    .placeholder("tag:exam is:due")
                    .on_edit(|state: &mut AppState| &mut state.filtered_deck.search)
                    .build(),
            ),
            col().w(124.0).child(
                components::LabelledField::new(&kit, "Limit", &form.limit)
                    .colors(colors)
                    .help("The most cards this search gathers.")
                    .placeholder("100")
                    .on_edit(|state: &mut AppState| &mut state.filtered_deck.limit)
                    .build(),
            ),
        ]))
        .child(field_row(vec![
            col().grow(1.0).min_w(0.0).child(
                components::LabelledField::new(&kit, "Second search", &form.second_search)
                    .colors(colors)
                    .help(
                        "A second set of terms for cards the first search \
                         leaves out.",
                    )
                    .placeholder("Leave empty for one filter")
                    .on_edit(|state: &mut AppState| {
                        &mut state.filtered_deck.second_search
                    })
                    .build(),
            ),
            col().w(124.0).child(
                components::LabelledField::new(&kit, "Second limit", &form.second_limit)
                    .colors(colors)
                    .help("The most cards the second search gathers.")
                    .placeholder("20")
                    .on_edit(|state: &mut AppState| {
                        &mut state.filtered_deck.second_limit
                    })
                    .build(),
            ),
        ]))
        .child(order_select(state, &kit, &mut popups, order_width))
        .child(toggle_row(
            &kit,
            style,
            "Reschedule cards based on my answers",
            "Whether your answers change the cards' real intervals. Off keeps their schedule.",
            form.reschedule,
            |state: &mut AppState, _tx: &mut Tx| {
                state.filtered_deck.reschedule =
                    !state.filtered_deck.reschedule;
            },
        ));
    if !form.reschedule {
        body = body
            .child(
                text(
                    "Answers do not change the real due dates. Each number is \
                     a delay in seconds before the card is due again. Zero \
                     sends it back to its home deck.",
                )
                .font(theme::text_style(12.0, 400.0))
                .color(colors.subtext)
                .wrap(),
            )
            .child(field_row(vec![
                preview_field(
                    &kit,
                    colors,
                    "Again",
                    &form.preview_again,
                    |state: &mut AppState| {
                        &mut state.filtered_deck.preview_again
                    },
                ),
                preview_field(
                    &kit,
                    colors,
                    "Hard",
                    &form.preview_hard,
                    |state: &mut AppState| {
                        &mut state.filtered_deck.preview_hard
                    },
                ),
                preview_field(
                    &kit,
                    colors,
                    "Good",
                    &form.preview_good,
                    |state: &mut AppState| {
                        &mut state.filtered_deck.preview_good
                    },
                ),
            ]));
    }
    let footer = components::modal_actions(vec![
        components::button(style, Tone::Primary, &icons::PLUS, "Create deck")
            .key("filtered-deck-create")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                save(state, tx);
            }),
    ]);
    let mut dialog =
        components::Modal::new("filtered-deck", title, width, height, body, {
            |state: &mut AppState| close(state)
        })
        .footer(footer)
        .inset_if_mobile(mobile);
    if let Some(error) = form.error.clone() {
        dialog = dialog.error(Some(error));
    }
    layer.push(dialog.build(style, &kit));
    layer.append(&mut popups);
}

fn read_form(state: &AppState) -> Result<FilteredDeck, String> {
    let form = &state.filtered_deck;
    let mut terms = vec![FilteredSearchTerm {
        search: form.search.text.trim().to_owned(),
        limit: parse_count(&form.limit.text)?,
        order: form.order,
    }];
    let second = form.second_search.text.trim();
    if !second.is_empty() {
        terms.push(FilteredSearchTerm {
            search: second.to_owned(),
            limit: parse_count(&form.second_limit.text)?,
            order: form.order,
        });
    }
    let mut preview_again_secs = 60;
    let mut preview_hard_secs = 600;
    let mut preview_good_secs = 0;
    if !form.reschedule {
        preview_again_secs = parse_count(&form.preview_again.text)?;
        preview_hard_secs = parse_count(&form.preview_hard.text)?;
        preview_good_secs = parse_count(&form.preview_good.text)?;
    }
    Ok(FilteredDeck {
        reschedule: form.reschedule,
        terms,
        preview_again_secs,
        preview_hard_secs,
        preview_good_secs,
        unknown_fields: Vec::new(),
    })
}

fn parse_count(text: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| format!("not a number: {text}"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a preview delay field is its kit, label, help, edit and accessor"
)]
fn preview_field<'a, F>(
    kit: &kit::Kit,
    colors: theme::Palette,
    label: &'static str,
    edit: &TextEdit,
    access: F,
) -> El
where
    F: for<'s> Fn(&'s mut AppState) -> &'s mut TextEdit + 'static,
{
    col().grow(1.0).min_w(0.0).child(
        components::LabelledField::new(kit, label, edit)
            .colors(colors)
            .help(delay_help(label))
            .placeholder("0")
            .on_edit(access)
            .build(),
    )
}

/// What one preview delay does to a card answered at that rating.
fn delay_help(label: &'static str) -> &'static str {
    match label {
        "Again" => {
            "Seconds until a card you failed comes back. Zero ends learning for the card."
        }
        "Hard" => {
            "Seconds until a card you found hard comes back. Zero ends learning for the card."
        }
        _ => {
            "Seconds until a card you answer Good comes back. Zero ends learning for the card."
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the listbox needs the form state, kit, popup layer and field width"
)]
fn order_select(
    state: &AppState,
    kit: &kit::Kit,
    popups: &mut Vec<El>,
    width: f32,
) -> El {
    let options: Vec<&str> = FilteredOrder::SUPPORTED
        .iter()
        .map(|order| order.label())
        .collect();
    // The listbox opens at least as wide as the field it hangs under.
    let select = kit::Select::new("filtered-deck-order", &options)
        .label("Ordering")
        .appearance(kit::SelectAppearance::Field)
        .fill()
        .current(Some(state.filtered_deck.order.label()))
        .open(state.filtered_deck.order_open)
        .menu_width(width)
        .on_toggle(|s: &mut AppState| {
            s.filtered_deck.order_open = !s.filtered_deck.order_open;
        })
        .on_close(|s: &mut AppState| {
            s.filtered_deck.order_open = false;
        })
        .on_choose(|s: &mut AppState, value: &str, _tx: &mut Tx| {
            if let Some(order) = FilteredOrder::SUPPORTED
                .iter()
                .copied()
                .find(|order| order.label() == value)
            {
                s.filtered_deck.order = order;
            }
            s.filtered_deck.order_open = false;
        });
    kit::Field::new()
        .label("Ordering")
        .control(select.build(kit, popups))
        .build(kit)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a toggle row is its kit, style, label, help, state and action"
)]
fn toggle_row<F>(
    kit: &kit::Kit,
    style: Style,
    label: &'static str,
    help: &'static str,
    on: bool,
    toggle: F,
) -> El
where
    F: Fn(&mut AppState, &mut Tx) + 'static,
{
    let colors = style.colors;
    let shared = Arc::new(toggle);
    let row_toggle = Arc::clone(&shared);
    row()
        .on_press_tx(move |state, tx| row_toggle(state, tx))
        .min_h(44.0)
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap_by(Space::BLOCK)
        .tip(help)
        .child(
            col().grow(1.0).min_w(0.0).child(
                text(label)
                    .font(theme::text_style(14.0, 400.0))
                    .color(colors.text)
                    .wrap(),
            ),
        )
        .child(toggle_row_switch(
            kit,
            colors,
            label,
            help,
            on,
            Arc::clone(&shared),
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a toggle row is its kit, palette, label, help, state and action"
)]
fn toggle_row_switch<F>(
    kit: &kit::Kit,
    colors: theme::Palette,
    label: &'static str,
    help: &'static str,
    on: bool,
    toggle: Arc<F>,
) -> El
where
    F: Fn(&mut AppState, &mut Tx) + 'static,
{
    let switch = kit::Switch::new(on)
        .label(label)
        .hide_label()
        .on_toggle_tx(move |state, tx| toggle(state, tx))
        .build(kit)
        .cursor(Cursor::Pointer)
        .key(format!("filtered-deck-toggle-{label}"));
    if components::pointer::shows_help() {
        // A finger cannot hover the row, so its words sit beside the switch
        // in a target a tap opens.
        row()
            .items_center()
            .gap_by(Space::GROUP)
            .child(switch)
            .child(components::help_target(
                colors,
                format!("filtered-deck-toggle-{label}-help"),
                help,
            ))
    } else {
        switch
    }
}
