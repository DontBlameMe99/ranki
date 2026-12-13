use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use ranki_model::Store;
use rune::{Cx, El, TextEdit, TextStyle, Tx, col, el, row, text};
use rune_kit as kit;

use crate::app::{State as AppState, ToastKind};
use crate::browse::{Outcome, queue_write};
use crate::components::Tip;
use crate::components::{self, Tone};
use crate::icons;
use crate::review;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{self, Bordered, Rounding, Style};

const DEFAULT_DAYS: u32 = 7;
const MAX_DAYS: u32 = 365;
const MAX_LIMIT: u32 = 9_999;
const MAX_DAYS_SHOWN: u32 = 8;
const CHART_HEIGHT: f32 = 148.0;
const CHART_PEAK_HEIGHT: f32 = 92.0;
const CHART_MIN_BAR_HEIGHT: f32 = 6.0;
const CHART_BAR_WIDTH: f32 = 28.0;
const CHART_VALUE_HEIGHT: f32 = 16.0;
const CHART_LABEL_HEIGHT: f32 = 14.0;

#[derive(Default)]
pub struct State {
    deck: Option<Id>,
    name: String,
    days: TextEdit,
    limit: TextEdit,
    reschedule: bool,
    preview: Preview,
    error: Option<String>,
}

impl State {
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.deck.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Preview {
    days: u32,
    per_day: Vec<usize>,
    matched: usize,
}

impl Preview {
    fn gathered(&self, limit: usize) -> usize {
        self.matched.min(limit)
    }
}

fn kept_days(per_day: &[usize], limit: usize) -> Vec<usize> {
    let mut left = limit;
    per_day
        .iter()
        .map(|count| {
            let take = (*count).min(left);
            left = left.saturating_sub(take);
            take
        })
        .collect()
}

pub fn open(state: &mut AppState, deck: Id) {
    let Some(name) = state
        .decks
        .iter()
        .find(|item| item.id == deck)
        .map(|item| item.name.clone())
    else {
        return;
    };
    let limit = state
        .store
        .deck_settings(deck)
        .ok()
        .flatten()
        .map_or(200, |settings| settings.reviews_per_day)
        .max(1);
    state.study_ahead = State {
        deck: Some(deck),
        name,
        days: TextEdit::new(DEFAULT_DAYS.to_string()),
        limit: TextEdit::new(limit.to_string()),
        reschedule: false,
        preview: Preview::default(),
        error: None,
    };
    reload_preview(state);
}

pub fn close(state: &mut AppState) {
    state.study_ahead = State::default();
}

fn deck_name(store: &dyn Store, deck: Id) -> Option<String> {
    store
        .decks()
        .ok()?
        .into_iter()
        .find(|item| item.id == deck)
        .map(|item| item.name)
}
pub fn offer(state: &AppState) -> Option<Id> {
    if state.review.scope_all {
        return None;
    }
    let deck = state.selected?;
    let name = deck_name(state.store.as_ref(), deck)?;
    if state.store.filtered_deck(deck).ok().flatten().is_some() {
        return None;
    }
    let query = format!("deck:{} prop:due>0", quoted(&name));
    state
        .store
        .find_cards(&query)
        .is_ok_and(|cards| !cards.is_empty())
        .then_some(deck)
}

pub fn reload_preview(state: &mut AppState) {
    let (days, _limit) = match settings(state) {
        Ok(values) => values,
        Err(error) => {
            state.study_ahead.preview = Preview::default();
            state.study_ahead.error = Some(error);
            return;
        }
    };
    let Some(deck) = state.study_ahead.deck else {
        return;
    };
    let Some(name) = deck_name(state.store.as_ref(), deck) else {
        state.study_ahead.preview = Preview::default();
        state.study_ahead.error =
            Some(String::from("This deck no longer exists"));
        return;
    };
    match preview(state.store.as_ref(), &name, days) {
        Ok(preview) => {
            state.study_ahead.preview = preview;
            state.study_ahead.error = None;
        }
        Err(error) => {
            state.study_ahead.preview = Preview::default();
            state.study_ahead.error = Some(error);
        }
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

fn search(name: &str, days: u32) -> String {
    format!("deck:{} prop:due<={days}", quoted(name))
}

fn settings(state: &AppState) -> Result<(u32, u32), String> {
    let days = match state.study_ahead.days.text.trim().parse::<u32>() {
        Ok(days) if (1..=MAX_DAYS).contains(&days) => days,
        _ => {
            return Err(format!("Days ahead must be between 1 and {MAX_DAYS}"));
        }
    };
    let limit = match state.study_ahead.limit.text.trim().parse::<u32>() {
        Ok(limit) if (1..=MAX_LIMIT).contains(&limit) => limit,
        _ => {
            return Err(format!(
                "Card limit must be between 1 and {MAX_LIMIT}"
            ));
        }
    };
    Ok((days, limit))
}

fn preview(
    store: &dyn Store,
    name: &str,
    days: u32,
) -> Result<Preview, String> {
    let shown = days.min(MAX_DAYS_SHOWN.saturating_sub(1));
    let mut per_day = Vec::with_capacity(
        usize::try_from(shown).unwrap_or_default().saturating_add(1),
    );
    for day in 0..=shown {
        let query = format!("deck:{} prop:due={day}", quoted(name));
        let count = store
            .find_cards(&query)
            .map_err(|error| error.to_string())?;
        per_day.push(count.len());
    }
    let matched = if shown < days {
        store
            .find_cards(&format!("deck:{} prop:due<={days}", quoted(name)))
            .map_err(|error| error.to_string())?
            .len()
    } else {
        per_day.iter().sum()
    };
    Ok(Preview {
        days,
        per_day,
        matched,
    })
}

pub fn submit(state: &mut AppState, tx: &mut Tx) {
    let (days, limit) = match settings(state) {
        Ok(values) => values,
        Err(error) => {
            state.study_ahead.error = Some(error);
            return;
        }
    };
    if !state.study_ahead.is_open() {
        return;
    }
    let Some(deck) = state.study_ahead.deck else {
        return;
    };
    let generation = state.review.generation;
    let gathered = state
        .study_ahead
        .preview
        .gathered(usize::try_from(limit).unwrap_or(usize::MAX));
    if gathered == 0 {
        state.study_ahead.error =
            Some(String::from("No cards match those settings"));
        return;
    }
    let reschedule = state.study_ahead.reschedule;
    close(state);
    let started = queue_write(state, move |store| {
        let Some(name) = deck_name(store, deck) else {
            return Outcome::failed(
                ranki_model::StoreError::NotFound(format!("deck {deck}")),
                "gather the study ahead deck",
            );
        };
        let deck_name = format!("Study ahead: {name}");
        let search = search(&name, days);
        let request = CreateRequest {
            name: &deck_name,
            search: &search,
            limit,
            reschedule,
        };
        match create_deck(store, &request) {
            Ok((created, cards)) => Outcome {
                study: Some((created, generation)),
                toast: Some((
                    ToastKind::Success,
                    format!("Gathered {cards} cards for study ahead"),
                )),
                ..Outcome::default()
            },
            Err(message) => Outcome::failed(
                ranki_model::StoreError::Backend(message),
                "gather the study ahead deck",
            ),
        }
    });
    if let Some((created, started_generation)) = started
        && started_generation == state.review.generation
    {
        review::start(state, Some(created), tx);
    }
}

struct CreateRequest<'a> {
    name: &'a str,
    search: &'a str,
    limit: u32,
    reschedule: bool,
}

fn create_deck(
    store: &mut dyn Store,
    request: &CreateRequest<'_>,
) -> Result<(Id, usize), String> {
    let definition = FilteredDeck {
        reschedule: request.reschedule,
        terms: vec![FilteredSearchTerm {
            search: request.search.to_owned(),
            limit: request.limit,
            order: FilteredOrder::Due,
        }],
        ..FilteredDeck::default()
    };
    let existing = store
        .decks()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|deck| deck.name == request.name)
        .map(|deck| deck.id);
    let Some(deck) = existing else {
        return store
            .create_filtered_deck(request.name, &definition, false)
            .map_err(|error| error.to_string());
    };
    let filtered = store
        .filtered_deck(deck)
        .map_err(|error| error.to_string())?
        .is_some();
    if !filtered {
        return Err(format!("A deck named {} already exists", request.name));
    }
    store
        .update_filtered_deck(deck, &definition, false)
        .map(|cards| (deck, cards))
        .map_err(|error| error.to_string())
}

#[expect(
    clippy::too_many_arguments,
    reason = "the scene fixture passes the deck and the counts it draws"
)]
pub fn seed_scene(
    state: &mut AppState,
    deck: Id,
    per_day: Vec<usize>,
    matched: usize,
) {
    open(state, deck);
    if state.study_ahead.is_open() {
        state.study_ahead.preview = Preview {
            days: DEFAULT_DAYS,
            per_day,
            matched,
        };
    }
}

pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.study_ahead.is_open() {
        return;
    }
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) =
        components::dialog_size(state, cx, 460.0, 720.0);
    let title = format!("Study ahead: {}", state.study_ahead.name);

    let mut body = col()
        .w_full()
        .gap_by(Space::SECTION)
        .child(
            text(format!(
                "Nothing is due in {} today. Gather the cards coming up.",
                state.study_ahead.name
            ))
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .wrap(),
        )
        .child(fields(state, &kit))
        .child(chart(state, style))
        .child(toggle(state, &kit, colors));
    if let Some(error) = &state.study_ahead.error {
        body = body.child(
            text(error.clone())
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.red)
                .wrap(),
        );
    }
    let dialog = components::Modal::new(
        "study-ahead",
        title,
        width,
        height,
        body,
        close,
    )
    .fit()
    .footer(footer(state, style))
    .inset_if_mobile(mobile);
    layer.push(dialog.build(style, &kit));
}

fn fields(app: &AppState, kit: &kit::Kit) -> El {
    row()
        .w_full()
        .items_start()
        .gap_by(Space::BLOCK)
        .child(
            col().grow(1.0).min_w(0.0).child(
                components::LabelledField::new(
                    kit,
                    "Days ahead",
                    &app.study_ahead.days,
                )
                .placeholder(DEFAULT_DAYS.to_string())
                .on_edit(|state: &mut AppState| &mut state.study_ahead.days)
                .on_change(|state: &mut AppState, _tx| reload_preview(state))
                .build(),
            ),
        )
        .child(
            col().grow(1.0).min_w(0.0).child(
                components::LabelledField::new(
                    kit,
                    "Card limit",
                    &app.study_ahead.limit,
                )
                .help("The most cards to pull into the session.")
                .placeholder("200")
                .on_edit(|state: &mut AppState| &mut state.study_ahead.limit)
                .on_change(|state: &mut AppState, _tx| reload_preview(state))
                .build(),
            ),
        )
}

fn chart(state: &AppState, style: Style) -> El {
    let colors = style.colors;
    let Preview {
        days,
        per_day,
        matched,
    } = &state.study_ahead.preview;
    let limit = state
        .study_ahead
        .limit
        .text
        .trim()
        .parse::<usize>()
        .unwrap_or(MAX_LIMIT as usize);
    let kept = kept_days(per_day, limit);
    let mut buckets: Vec<(String, String, usize)> = kept
        .iter()
        .enumerate()
        .map(|(index, count)| {
            let day = u32::try_from(index).unwrap_or(u32::MAX);
            (format!("study-ahead-day-{day}"), day_label(day), *count)
        })
        .collect();
    let shown: usize = kept.iter().sum();
    let later = matched.saturating_sub(shown);
    if later > 0 {
        buckets.push((
            String::from("study-ahead-day-later"),
            String::from("Later"),
            later,
        ));
    }
    let peak = buckets
        .iter()
        .map(|(_, _, count)| *count)
        .max()
        .unwrap_or_default();
    let mut bars = row()
        .key("study-ahead-chart")
        .w_full()
        .h(CHART_HEIGHT)
        .items_end()
        .gap_by(Space::RELATED);
    for (key, label, count) in buckets {
        bars = bars.child(count_bar(colors, key, &label, count, peak));
    }
    let summary = if *matched == 0 {
        String::from("Nothing matches in those days")
    } else if *matched > limit {
        format!(
            "Limit {limit} keeps the first {} of {matched} cards",
            (*matched).min(limit)
        )
    } else {
        format!("{matched} cards match in the next {days} days")
    };
    col().w_full().gap_by(Space::RELATED).child(bars).child(
        text(summary)
            .font(TextStyle::new(12.0, 400.0))
            .color(colors.subtext)
            .wrap(),
    )
}

fn day_label(day: u32) -> String {
    match day {
        0 => String::from("Now"),
        day => format!("+{day}d"),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a bar is its colors, key, label, count, and the row's peak"
)]
fn count_bar(
    colors: theme::Palette,
    key: String,
    label: &str,
    count: usize,
    peak: usize,
) -> El {
    let tip = if label == "Later" {
        format!(
            "{} due after the shown days.",
            theme::counted(count, "card")
        )
    } else if label == "Now" {
        format!("{} due now.", theme::counted(count, "card"))
    } else {
        match label.trim_start_matches('+').trim_end_matches('d') {
            "1" => format!("{} due in 1 day.", theme::counted(count, "card")),
            day => {
                format!("{} due in {day} days.", theme::counted(count, "card"))
            }
        }
    };
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_end()
        .gap_by(Space::GROUP)
        .tip(tip)
        .child(
            col()
                .h(CHART_VALUE_HEIGHT)
                .items_center()
                .justify_end()
                .child(
                    text(count.to_string())
                        .font(theme::text_style(12.0, 600.0))
                        .color(if count == 0 {
                            colors.overlay
                        } else {
                            colors.text
                        }),
                ),
        )
        .child(
            el().w_full()
                .max_w(CHART_BAR_WIDTH)
                .h(theme::bar_height(
                    count,
                    peak,
                    CHART_PEAK_HEIGHT,
                    CHART_MIN_BAR_HEIGHT,
                ))
                .rounded(Rounding::Chip)
                .fill(if count == 0 {
                    colors.surface0
                } else {
                    colors.green
                }),
        )
        .child(
            col()
                .h(CHART_LABEL_HEIGHT)
                .items_center()
                .justify_end()
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(colors.subtext)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
}

fn toggle(app: &AppState, kit: &kit::Kit, colors: theme::Palette) -> El {
    col()
        .w_full()
        .gap_by(Space::INLINE)
        .child(
            row()
                .min_h(44.0)
                .on_press_tx(|state: &mut AppState, _tx| {
                    state.study_ahead.reschedule =
                        !state.study_ahead.reschedule;
                })
                .w_full()
                .items_center()
                .justify_between()
                .gap_by(Space::BLOCK)
                .child(
                    text("Count answers toward scheduling")
                        .font(theme::text_style(13.0, 500.0))
                        .color(colors.text)
                        .wrap()
                        .grow(1.0),
                )
                .child(
                    kit::Switch::new(app.study_ahead.reschedule)
                        .label("Count answers toward scheduling")
                        .hide_label()
                        .on_toggle(|state: &mut AppState| {
                            state.study_ahead.reschedule =
                                !state.study_ahead.reschedule;
                        })
                        .build(kit),
                ),
        )
        .child(
            text(if app.study_ahead.reschedule {
                "Answers change the real due dates."
            } else {
                "Answers do not change the real due dates."
            })
            .font(TextStyle::new(11.0, 400.0))
            .color(colors.subtext)
            .wrap(),
        )
}

fn footer(state: &AppState, style: Style) -> El {
    let limit = state
        .study_ahead
        .limit
        .text
        .trim()
        .parse::<usize>()
        .unwrap_or(MAX_LIMIT as usize);
    let gathered = state.study_ahead.preview.gathered(limit);
    let label = match gathered {
        0 => String::from("Study ahead"),
        1 => String::from("Study 1 card"),
        gathered => format!("Study {gathered} cards"),
    };
    row().w_full().justify_end().gap_by(Space::RELATED).child(
        components::dialog_button(
            style,
            Tone::Primary,
            &icons::PLAY,
            "study-ahead-start",
            label,
            None,
        )
        .disabled(gathered == 0)
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            submit(state, tx);
        }),
    )
}
