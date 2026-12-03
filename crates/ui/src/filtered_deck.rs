//! The filtered deck dialog: saved searches, limits, order and preview delays.

use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use rune::{Cursor, Cx, El, ScrollSpec, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::app::{State as AppState, ToastKind};
use crate::components;
use crate::components::ButtonTone;
use crate::decks;
use crate::theme::{self, Style};

/// The dialog's editable form.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent Anki filtered deck option"
)]
pub struct State {
    /// Whether the dialog is on screen, creating or editing.
    pub creating: bool,
    /// The deck being edited, or `None` while creating one.
    pub deck: Option<Id>,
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
            creating: false,
            deck: None,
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
        self.creating || self.deck.is_some()
    }
}

/// Opens the dialog for a new filtered deck, seeded from the current deck name.
pub fn open_create(state: &mut AppState) {
    let hint = state
        .selected
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map_or_else(String::new, |deck| deck.name.clone());
    state.filtered_deck = State {
        creating: true,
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
        deck: Some(deck_id),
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
    let result = match state.filtered_deck.deck {
        Some(deck_id) => state
            .store
            .update_filtered_deck(deck_id, &definition, false)
            .map(|cards| (deck_id, cards)),
        None => state.store.create_filtered_deck(&name, &definition, false),
    };
    match result {
        Ok((deck_id, cards)) => {
            state.filtered_deck = State::default();
            state.selected = Some(deck_id);
            state.reload_collection();
            decks::refresh(state);
            state.toast(
                ToastKind::Success,
                format!("Filtered deck ready with {cards} cards"),
            );
            state.persist_ui();
        }
        Err(error) => {
            state.filtered_deck.error = Some(error.to_string());
        }
    }
}

/// Refills a filtered deck and reports how many cards it holds.
pub fn rebuild(state: &mut AppState, deck_id: Id) {
    match state.store.rebuild_filtered_deck(deck_id) {
        Ok(cards) => {
            state.reload_collection();
            state.toast(
                ToastKind::Success,
                format!("Rebuilt with {cards} cards"),
            );
        }
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not rebuild the deck: {error}"),
        ),
    }
}

/// Puts every card in a filtered deck back in its home deck.
pub fn empty(state: &mut AppState, deck_id: Id) {
    match state.store.empty_filtered_deck(deck_id) {
        Ok(cards) => {
            state.reload_collection();
            state.toast(
                ToastKind::Success,
                format!("{cards} cards returned to their home decks"),
            );
        }
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not empty the deck: {error}"),
        ),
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
    let width = (state.width - 32.0).clamp(0.0, 460.0);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let order_width = cx
        .layout_size("filtered-deck-order-trigger")
        .map_or(0.0, |size| size[0]);
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let height = (viewport - 32.0 - reserved).clamp(0.0, 720.0);
    let title = if form.creating {
        "Filtered deck"
    } else {
        "Edit filter"
    };

    let mut body = col()
        .w_full()
        .gap(theme::SPACE_BLOCK)
        .child(field(
            &kit,
            "Name",
            "What this filtered deck is called in the deck list.",
            &form.name,
            "Filtered deck name",
            |state: &mut AppState| &mut state.filtered_deck.name,
        ))
        .child(
            row()
                .w_full()
                .gap(theme::SPACE_BLOCK)
                .child(col().grow(1.0).min_w(0.0).child(field(
                    &kit,
                    "Search",
                    "Search terms that pick the cards, as in tag:exam is:due.",
                    &form.search,
                    "tag:exam is:due",
                    |state: &mut AppState| &mut state.filtered_deck.search,
                )))
                .child(col().w(96.0).child(field(
                    &kit,
                    "Limit",
                    "The most cards this search gathers.",
                    &form.limit,
                    "100",
                    |state: &mut AppState| &mut state.filtered_deck.limit,
                ))),
        )
        .child(
            row()
                .w_full()
                .gap(theme::SPACE_BLOCK)
                .child(col().grow(1.0).min_w(0.0).child(field(
                    &kit,
                    "Second search",
                    "A second set of terms for cards the first search leaves out.",
                    &form.second_search,
                    "Leave empty for one filter",
                    |state: &mut AppState| {
                        &mut state.filtered_deck.second_search
                    },
                )))
                .child(col().w(96.0).child(field(
                    &kit,
                    "Second limit",
                    "The most cards the second search gathers.",
                    &form.second_limit,
                    "20",
                    |state: &mut AppState| {
                        &mut state.filtered_deck.second_limit
                    },
                ))),
        )
        .child(order_select(state, &kit, &mut popups, order_width))
        .child(toggle_row(
            &kit,
            style,
            "Reschedule cards based on my answers",
            "Whether your answers change the cards' real intervals. Off leaves their schedule alone.",
            form.reschedule,
            |state: &mut AppState| {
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
            .child(
                row()
                    .w_full()
                    .gap(theme::SPACE_BLOCK)
                    .child(preview_field(
                        &kit,
                        "Again",
                        &form.preview_again,
                        |state: &mut AppState| {
                            &mut state.filtered_deck.preview_again
                        },
                    ))
                    .child(preview_field(
                        &kit,
                        "Hard",
                        &form.preview_hard,
                        |state: &mut AppState| {
                            &mut state.filtered_deck.preview_hard
                        },
                    ))
                    .child(preview_field(
                        &kit,
                        "Good",
                        &form.preview_good,
                        |state: &mut AppState| {
                            &mut state.filtered_deck.preview_good
                        },
                    )),
            );
    }
    if let Some(error) = &form.error {
        body = body.child(
            text(error.clone())
                .font(theme::text_style(12.0, 400.0))
                .color(colors.red),
        );
    }

    let mut panel = col()
        .key("filtered-deck-modal")
        .role("dialog")
        .label(title)
        .w(width)
        .h(height)
        .min_w(0.0)
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(24.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .modal(true, |state: &mut AppState| close(state))
        .child(
            text(title)
                .font(theme::text_style(20.0, 700.0))
                .color(colors.text),
        )
        .child(kit::ScrollBar::scroll_bar(
            col()
                .key("filtered-deck-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .gap(theme::SPACE_BLOCK)
                .scroll(ScrollSpec::default())
                .child(body),
            &kit,
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(theme::SPACE_RELATED)
                .child(
                    components::button(style, ButtonTone::Neutral, "Cancel")
                        .key("filtered-deck-cancel")
                        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                            close(state);
                        }),
                )
                .child(
                    components::button(
                        style,
                        ButtonTone::Primary,
                        "Create deck",
                    )
                    .key("filtered-deck-create")
                    .on_press_tx(
                        |state: &mut AppState, tx: &mut Tx| {
                            save(state, tx);
                        },
                    ),
                ),
        );
    if mobile {
        panel = panel.mb(theme::MOBILE_NAV_HEIGHT);
    }
    layer.push(components::modal_layer(
        "filtered-deck-layer",
        components::modal_scrim("filtered-deck-backdrop", colors),
        panel,
    ));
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
    })
}

fn parse_count(text: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| format!("not a number: {text}"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a labelled text field is its kit, label, help, edit, hint and accessor"
)]
fn field<'a, F>(
    kit: &kit::Kit,
    label: &'static str,
    help: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    access: F,
) -> El
where
    F: for<'s> Fn(&'s mut AppState) -> &'s mut TextEdit + 'static,
{
    kit::Field::new()
        .label(label)
        .control(
            kit::TextInput::new(edit)
                .label(label)
                .placeholder(placeholder)
                .width(None)
                .on_edit(access)
                .build(kit),
        )
        .build(kit)
        .help(help)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a preview delay field is its kit, label, help, edit and accessor"
)]
fn preview_field<'a, F>(
    kit: &kit::Kit,
    label: &'static str,
    edit: &TextEdit,
    access: F,
) -> El
where
    F: for<'s> Fn(&'s mut AppState) -> &'s mut TextEdit + 'static,
{
    col().grow(1.0).min_w(0.0).child(field(
        kit,
        label,
        delay_help(label),
        edit,
        "0",
        access,
    ))
}

/// What one preview delay does to a card answered at that rating.
fn delay_help(label: &'static str) -> &'static str {
    match label {
        "Again" => {
            "Seconds until a card you failed comes back. Zero sends it home."
        }
        "Hard" => {
            "Seconds until a card you found hard comes back. Zero sends it home."
        }
        _ => "Seconds until a card you knew comes back. Zero sends it home.",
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
        .help("The order the gathered cards come back in.")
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
    F: Fn(&mut AppState) + 'static,
{
    let colors = style.colors;
    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap(theme::SPACE_BLOCK)
        .help(help)
        .child(
            col().grow(1.0).min_w(0.0).child(
                text(label)
                    .font(theme::text_style(14.0, 400.0))
                    .color(colors.text)
                    .wrap(),
            ),
        )
        .child(
            kit::Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle(toggle)
                .build(kit)
                .cursor(Cursor::Pointer)
                .key(format!("filtered-deck-toggle-{label}")),
        )
}
