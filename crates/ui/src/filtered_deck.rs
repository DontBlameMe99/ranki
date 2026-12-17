use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use rune::{Cx, El, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::app::{State as AppState, ToastKind};
use crate::browse::{AfterWrite, Outcome, queue_write};
use crate::components::Tone;
use crate::components::{self, BuildButton as _};
use crate::icons;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{self, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Create,
    Edit(Id),
}

pub struct State {
    pub open: Option<Mode>,
    pub name: TextEdit,
    pub search: TextEdit,
    pub limit: TextEdit,
    pub order: FilteredOrder,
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
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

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

pub fn close(state: &mut AppState) {
    state.filtered_deck = State::default();
}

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
                .update_filtered_deck(deck_id, &definition)
                .map(|cards| (deck_id, cards)),
            _ => store.create_filtered_deck(&name, &definition),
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
                after: AfterWrite::Decks,
                ..Outcome::failed(error, "save the filtered deck")
            },
        }
    });
    state.persist_ui();
}

pub fn rebuild(state: &mut AppState, deck_id: Id) {
    queue_write(state, move |store| {
        match store.rebuild_filtered_deck(deck_id) {
            Ok(cards) => Outcome::toast(
                ToastKind::Success,
                format!("Rebuilt with {cards} cards"),
            ),
            Err(error) => Outcome::failed(error, "rebuild the deck"),
        }
    });
}

pub fn empty(state: &mut AppState, deck_id: Id) {
    queue_write(state, move |store| {
        match store.empty_filtered_deck(deck_id) {
            Ok(cards) => Outcome::toast(
                ToastKind::Success,
                format!("{cards} cards returned to their home decks"),
            ),
            Err(error) => Outcome::failed(error, "empty the deck"),
        }
    });
}
impl State {
    fn fields_body(&self, kit: &kit::Kit, style: Style) -> El {
        let colors = style.colors;
        col()
            .w_full()
            .gap_by(Space::BLOCK)
            .child(
                components::LabelledField::new(kit, "Name", &self.name)
                    .placeholder("Filtered deck name")
                    .on_edit(|state: &mut AppState| {
                        &mut state.filtered_deck.name
                    })
                    .build(),
            )
            .child(primary_search_row(self, kit))
            .child(
                row()
                    .w_full()
                    .gap_by(Space::BLOCK)
                    .child(col().grow(1.0).min_w(0.0).child(
                        components::LabelledField::new(
                            kit,
                            "Second search",
                            &self.second_search,
                        )
                        .help(
                            "A second set of terms for cards the first search \
                             leaves out.",
                        )
                        .placeholder("Leave empty for one filter")
                        .on_edit(|state: &mut AppState| {
                            &mut state.filtered_deck.second_search
                        })
                        .build(),
                    ))
                    .child(col().w(96.0).child(
                        components::LabelledField::new(
                            kit,
                            "Second limit",
                            &self.second_limit,
                        )
                        .help("The most cards the second search gathers.")
                        .placeholder("20")
                        .on_edit(|state: &mut AppState| {
                            &mut state.filtered_deck.second_limit
                        })
                        .build(),
                    )),
            )
            .child(components::toggle_row(components::ToggleRow {
                kit,
                key: String::from(
                    "filtered-deck-toggle-Reschedule cards based on my answers",
                ),
                label: "Reschedule cards based on my answers",
                label_el: text("Reschedule cards based on my answers")
                    .font(theme::text_style(14.0, 400.0))
                    .color(colors.text)
                    .wrap(),
                help: "Whether your answers change the cards' real intervals. Off keeps their schedule.",
                on: self.reschedule,
                toggle: Box::new(|state: &mut AppState, _tx: &mut Tx| {
                    state.filtered_deck.reschedule =
                        !state.filtered_deck.reschedule;
                }),
            }))
    }
}

fn form_title(form: &State) -> &'static str {
    if form.open == Some(Mode::Create) {
        "Filtered deck"
    } else {
        "Edit filter"
    }
}

fn primary_search_row(form: &State, kit: &kit::Kit) -> El {
    row()
        .w_full()
        .gap_by(Space::BLOCK)
        .child(col().grow(1.0).min_w(0.0).child(
            components::LabelledField::new(kit, "Search", &form.search)
                .help("Search terms that pick the cards, as in tag:exam is:due.")
                .placeholder("tag:exam is:due")
                .on_edit(|state: &mut AppState| &mut state.filtered_deck.search)
                .build(),
        ))
        .child(col().w(96.0).child(
            components::LabelledField::new(kit, "Limit", &form.limit)
                .help("The most cards this search gathers.")
                .placeholder("100")
                .on_edit(|state: &mut AppState| &mut state.filtered_deck.limit)
                .build(),
        ))
}

type EditAccess = for<'a> fn(&'a mut AppState) -> &'a mut TextEdit;

#[derive(Clone, Copy)]
enum PreviewDelay {
    Again,
    Hard,
    Good,
}

impl PreviewDelay {
    const fn label(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::Again => {
                "Seconds until a card you failed comes back. Zero ends learning for the card."
            }
            Self::Hard => {
                "Seconds until a card you found hard comes back. Zero ends learning for the card."
            }
            Self::Good => {
                "Seconds until a card you answer Good comes back. Zero ends learning for the card."
            }
        }
    }

    const fn edit(self, form: &State) -> &TextEdit {
        match self {
            Self::Again => &form.preview_again,
            Self::Hard => &form.preview_hard,
            Self::Good => &form.preview_good,
        }
    }

    const fn access(self) -> EditAccess {
        match self {
            Self::Again => again_edit,
            Self::Hard => hard_edit,
            Self::Good => good_edit,
        }
    }
}

const fn again_edit(state: &mut AppState) -> &mut TextEdit {
    &mut state.filtered_deck.preview_again
}

const fn hard_edit(state: &mut AppState) -> &mut TextEdit {
    &mut state.filtered_deck.preview_hard
}

const fn good_edit(state: &mut AppState) -> &mut TextEdit {
    &mut state.filtered_deck.preview_good
}

impl State {
    fn preview_children(&self, kit: &kit::Kit, style: Style) -> [El; 2] {
        [
            text(
                "Answers do not change the real due dates. Each number is \
                 a delay in seconds before the card is due again. Zero \
                 sends it back to its home deck.",
            )
            .font(theme::text_style(12.0, 400.0))
            .color(style.colors.subtext)
            .wrap(),
            row()
                .w_full()
                .gap_by(Space::BLOCK)
                .child(self.preview_field(PreviewDelay::Again, kit))
                .child(self.preview_field(PreviewDelay::Hard, kit))
                .child(self.preview_field(PreviewDelay::Good, kit)),
        ]
    }

    fn preview_field(&self, delay: PreviewDelay, kit: &kit::Kit) -> El {
        col().grow(1.0).min_w(0.0).child(
            components::LabelledField::new(
                kit,
                delay.label(),
                delay.edit(self),
            )
            .help(delay.help())
            .placeholder("0")
            .on_edit(delay.access())
            .build(),
        )
    }
}

fn dialog_footer(style: Style) -> El {
    components::modal_actions(vec![
        components::Button::new(style, Tone::Primary, &icons::PLUS)
            .app("Create deck")
            .key("filtered-deck-create")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                save(state, tx);
            }),
    ])
}

pub fn dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.filtered_deck.is_open() {
        return;
    }
    let mut popups = Vec::new();
    let form = &state.filtered_deck;
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) = components::dialog_size(
        state,
        cx,
        components::DialogBounds {
            max_width: 460.0,
            max_height: 720.0,
        },
    );
    let order_width = cx
        .layout_size("filtered-deck-order-trigger")
        .map_or(0.0, |size| size[0]);
    let options: Vec<&str> = FilteredOrder::ALL
        .iter()
        .map(|order| order.label())
        .collect();
    let select = kit::Select::new("filtered-deck-order", &options)
        .label("Ordering")
        .appearance(kit::SelectAppearance::Field)
        .fill()
        .current(Some(form.order.label()))
        .open(form.order_open)
        .menu_width(order_width)
        .on_toggle(|s: &mut AppState| {
            s.filtered_deck.order_open = !s.filtered_deck.order_open;
        })
        .on_close(|s: &mut AppState| {
            s.filtered_deck.order_open = false;
        })
        .on_choose(|s: &mut AppState, value: &str, _tx: &mut Tx| {
            choose_order(s, value);
        });
    let order_select = kit::Field::new()
        .label("Ordering")
        .control(select.build(&kit, &mut popups))
        .build(&kit);
    let mut body = form.fields_body(&kit, style).child(order_select);
    if !form.reschedule {
        body = body.children(form.preview_children(&kit, style));
    }
    let dialog = components::Modal::new(
        "filtered-deck",
        form_title(form),
        |state: &mut AppState| close(state),
    )
    .size(width, height)
    .body(body)
    .footer(dialog_footer(style))
    .inset_if_mobile(mobile);
    let modal = if let Some(error) = form.error.clone() {
        dialog.error(Some(error))
    } else {
        dialog
    };
    layer.extend(modal.build(style, &kit));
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

fn choose_order(state: &mut AppState, value: &str) {
    if let Some(order) = FilteredOrder::ALL
        .iter()
        .copied()
        .find(|order| order.label() == value)
    {
        state.filtered_deck.order = order;
    }
    state.filtered_deck.order_open = false;
}
