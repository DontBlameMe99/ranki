//! Exam date dialog: the date, buffer and review cap for one deck.
//!
//! The dialog previews the plan before saving it. Nothing here writes a pace
//! into a preset: the pace is derived from the plan every time it is read.

mod calendar;
mod view;

use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use chrono::Datelike as _;

use ranki_model::ExamPhase;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use rune::Cx;
use rune::El;
use rune::ScrollSpec;
use rune::TextEdit;
use rune_kit::NumberFieldState;
use rune_kit::ScrollBar;

use crate::app::State as AppState;
use crate::app::ToastKind;
use crate::components;
use crate::decks;
use crate::theme;

/// Days a new plan starts with.
const DEFAULT_DAYS: i64 = 30;

/// What the dialog says when the buffer field holds no usable number.
const BUFFER_MESSAGE: &str = "Buffer days must be a whole number from 0 to 14";

/// A term limit high enough to take everything due; Anki's own field stops at
/// 99999.
const CRAM_LIMIT: u32 = 99_999;

/// Open dialog state. Closed while `deck` is `None`.
///
/// `date` is the chosen local day number and `month` the first day of the
/// month the picker shows. `buffer` is the buffer days field.
#[derive(Default)]
pub struct State {
    pub deck: Option<Id>,
    pub(super) name: String,
    pub date: i64,
    pub month: i64,
    pub buffer: NumberFieldState,
    pub review_cap: TextEdit,
    pub(super) stored: bool,
    pub preview: Option<Result<ExamStatus, String>>,
    pub error: Option<String>,
}

/// One month of the picker: its first day, length and weekday offset.
pub struct Month {
    pub first: i64,
    pub len: i64,
    /// Days from Monday to the first day.
    pub lead: i64,
    pub label: String,
}

/// Seconds since the epoch.
#[must_use]
pub fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX)
}

/// The local calendar day number of `now_secs`.
///
/// An exam date is a calendar day, while the queue counts Anki days from the
/// collection's creation, so plans are stored in this unit.
#[must_use]
pub fn local_day(now_secs: i64) -> i64 {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1);
    chrono::DateTime::from_timestamp(now_secs, 0)
        .zip(epoch)
        .map_or(0, |(stamp, day_zero)| {
            stamp
                .with_timezone(&chrono::Local)
                .date_naive()
                .signed_duration_since(day_zero)
                .num_days()
        })
}

/// The calendar date of a day number.
pub fn date_of(day: i64) -> Option<chrono::NaiveDate> {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?;
    epoch.checked_add_signed(chrono::Duration::days(day))
}

const fn day_of(date: chrono::NaiveDate) -> i64 {
    let Some(epoch) = chrono::NaiveDate::from_ymd_opt(1970, 1, 1) else {
        return 0;
    };
    date.signed_duration_since(epoch).num_days()
}

/// The month that contains `day`.
pub fn month_of(day: i64) -> Month {
    let Some(date) = date_of(day) else {
        return Month {
            first: day,
            len: 31,
            lead: 0,
            label: String::new(),
        };
    };
    let first = date.with_day(1).unwrap_or(date);
    let next = first
        .checked_add_months(chrono::Months::new(1))
        .unwrap_or(first);
    Month {
        first: day_of(first),
        len: next.signed_duration_since(first).num_days(),
        lead: i64::from(first.weekday().num_days_from_monday()),
        label: first.format("%B %Y").to_string(),
    }
}

/// A calendar date for display, for example `Fri 25 Dec 2026`.
pub fn date_label(day: i64) -> String {
    date_of(day)
        .map_or_else(String::new, |date| date.format("%a %d %b %Y").to_string())
}

/// Shows the month `step` months after the picker's month.
pub fn shift_month(state: &mut AppState, step: i32) {
    let Some(date) = date_of(state.exam.month) else {
        return;
    };
    let shifted = if step < 0 {
        date.checked_sub_months(chrono::Months::new(step.unsigned_abs()))
    } else {
        date.checked_add_months(chrono::Months::new(step.unsigned_abs()))
    };
    if let Some(month) = shifted {
        state.exam.month = day_of(month);
    }
}

/// Chooses a day in the picker and reprojects the plan.
pub fn pick(state: &mut AppState, day: i64) {
    state.exam.date = day;
    state.exam.month = month_of(day).first;
    refresh_preview(state);
}

/// Opens the dialog for one deck, seeded from its plan or from defaults.
pub fn open(state: &mut AppState, deck: Id) {
    let now = now_secs();
    let today = local_day(now);
    let stored = state
        .store
        .exam_plans()
        .unwrap_or_default()
        .into_iter()
        .find(|plan| plan.deck == deck && plan.is_live(today));
    let cap = state
        .store
        .deck_settings(deck)
        .ok()
        .flatten()
        .map_or(200, |settings| settings.reviews_per_day);
    let plan = stored.unwrap_or_else(|| ExamPlan {
        deck,
        date: today.saturating_add(DEFAULT_DAYS),
        review_cap: cap,
        created_at: now,
        ..ExamPlan::default()
    });
    let name = state
        .decks
        .iter()
        .find(|item| item.id == deck)
        .map_or_else(|| String::from("Deck"), |item| item.name.clone());
    let ui = &mut state.exam;
    ui.deck = Some(deck);
    ui.name = name;
    ui.date = plan.date;
    ui.month = month_of(plan.date).first;
    ui.buffer = NumberFieldState::new(Some(f64::from(plan.buffer_days)));
    ui.review_cap = TextEdit::new(plan.review_cap.to_string());
    ui.stored = stored.is_some();
    ui.error = None;
    ui.preview = None;
    refresh_preview(state);
}

pub const fn close(state: &mut AppState) {
    state.exam.deck = None;
}

/// Recomputes the dialog's projection from the form's current values.
pub fn refresh_preview(state: &mut AppState) {
    let preview = preview(state);
    state.exam.error = None;
    state.exam.preview = Some(preview);
}

/// Builds and validates the plan the form describes.
pub fn draft(state: &AppState) -> Result<ExamPlan, String> {
    let deck = state
        .exam
        .deck
        .ok_or_else(|| String::from("Choose a deck first"))?;
    let review_cap = state
        .exam
        .review_cap
        .text
        .trim()
        .parse::<u32>()
        .map_err(|_| String::from("Review cap must be a whole number"))?;
    // Enter saves without leaving the field, so text the stepper would clamp
    // on blur is refused here instead.
    let buffer_days = if state.exam.buffer.is_invalid() {
        None
    } else {
        state
            .exam
            .buffer
            .as_i64()
            .and_then(|days| u8::try_from(days).ok())
    }
    .ok_or_else(|| String::from(BUFFER_MESSAGE))?;
    let plan = ExamPlan {
        deck,
        date: state.exam.date,
        buffer_days,
        review_cap,
        created_at: now_secs(),
    };
    plan.rejection(local_day(now_secs()))
        .map_or(Ok(plan), |rejection| Err(rejection.message().to_owned()))
}

/// Projects the form's plan, so the dialog previews before saving.
pub fn preview(state: &AppState) -> Result<ExamStatus, String> {
    let plan = draft(state)?;
    state
        .store
        .exam_preview(&plan, now_secs())
        .map_err(|error| error.to_string())
}

/// Stores the form's plan and refreshes the deck screen.
pub fn save(state: &mut AppState) {
    let plan = match draft(state) {
        Ok(plan) => plan,
        Err(error) => {
            state.exam.error = Some(error);
            return;
        }
    };
    if let Err(error) = state.store.write_exam_plan(&plan) {
        state.exam.error =
            Some(format!("Could not save the exam date: {error}"));
        return;
    }
    close(state);
    state.reload_collection();
    decks::refresh(state);
    state.toast(ToastKind::Success, "Exam date saved");
}

/// Removes the deck's plan and refreshes the deck screen.
pub fn remove(state: &mut AppState) {
    let Some(deck) = state.exam.deck else {
        return;
    };
    match state.store.delete_exam_plan(deck) {
        Ok(_) => {
            close(state);
            state.reload_collection();
            decks::refresh(state);
            state.toast(ToastKind::Success, "Exam date removed");
        }
        Err(error) => {
            state.exam.error =
                Some(format!("Could not remove the exam date: {error}"));
        }
    }
}

/// The plan that governs a deck path: its own, or the closest parent's.
///
/// Live plans are rare and deck rows are not, so this walks the plans outward
/// from the row's own path instead of mapping every deck for every row.
fn status_for<'a>(state: &'a AppState, path: &str) -> Option<&'a ExamStatus> {
    let mut name = path;
    loop {
        let status = state.decks_ui.exam.iter().find(|status| {
            state
                .decks
                .iter()
                .any(|deck| deck.id == status.plan.deck && deck.name == name)
        });
        if status.is_some() {
            return status;
        }
        let (parent, _) = name.rsplit_once("::")?;
        name = parent;
    }
}

/// The chip a deck row shows, or `None` when no plan is live.
#[must_use]
pub fn chip_label(state: &AppState, path: &str) -> Option<String> {
    let status = status_for(state, path)?;
    let projection = &status.projection;
    let days = projection.days_left;
    Some(match status.phase {
        ExamPhase::Learn { .. } => {
            if projection.behind {
                format!("{days}d - behind plan")
            } else if projection.applied == 0 {
                format!("{days}d - no new cards")
            } else {
                format!("{days}d - {} new/day", projection.applied)
            }
        }
        ExamPhase::Consolidate { .. } => format!("{days}d - no new cards"),
        ExamPhase::ExamDay => String::from("Exam today"),
        ExamPhase::Aftermath { .. } => String::from("Exam done"),
        ExamPhase::Done => return None,
    })
}

/// Everything in one deck due by the exam, gathered into a filtered deck.
///
/// An ordinary filtered deck, not a tag or a saved search. The `deck:` term
/// keeps the gather inside `name` and its subdecks, because a filtered deck's
/// terms are collection wide. `prop:due` counts days from today, so `today`
/// is a local day number. A deck name containing `*` still behaves as a
/// wildcard: the search language has no escape for it.
#[must_use]
pub fn cram_definition(
    name: &str,
    plan: &ExamPlan,
    today: i64,
) -> FilteredDeck {
    FilteredDeck {
        reschedule: false,
        terms: vec![FilteredSearchTerm {
            search: format!(
                "deck:\"{}\" prop:due<={}",
                quoted(name),
                plan.date.saturating_sub(today)
            ),
            limit: CRAM_LIMIT,
            order: FilteredOrder::Due,
        }],
        ..FilteredDeck::default()
    }
}

/// Escapes a deck name for a quoted search term.
fn quoted(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for character in name.chars() {
        if matches!(character, '\\' | '"') {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// Whether a plan still has cards worth cramming: before the exam, or on it.
#[must_use]
pub fn cram_allowed(plan: &ExamPlan, today: i64) -> bool {
    matches!(
        plan.phase(today),
        ExamPhase::Learn { .. }
            | ExamPhase::Consolidate { .. }
            | ExamPhase::ExamDay
    )
}

/// Builds the cram deck for a live plan, or refills the one already there.
///
/// Answers in it are previews: `reschedule` is off, so the card's real
/// scheduling is untouched and the plan keeps its pace.
pub fn start_cram(state: &mut AppState, deck: Id) {
    let today = local_day(now_secs());
    let Some(plan) = state
        .store
        .exam_plans()
        .unwrap_or_default()
        .into_iter()
        .find(|plan| plan.deck == deck && cram_allowed(plan, today))
    else {
        return;
    };
    let Some(name) = state
        .decks
        .iter()
        .find(|item| item.id == deck)
        .map(|item| item.name.clone())
    else {
        return;
    };
    let definition = cram_definition(&name, &plan, today);
    let cram = format!("{name} (exam)");
    let existing = state
        .decks
        .iter()
        .find(|item| item.name == cram)
        .filter(|item| {
            state.store.filtered_deck(item.id).ok().flatten().is_some()
        })
        .map(|item| item.id);
    let result = match existing {
        Some(id) => state.store.update_filtered_deck(id, &definition, true),
        None => state
            .store
            .create_filtered_deck(&cram, &definition, true)
            .map(|(_id, count)| count),
    };
    match result {
        Ok(count) => {
            state.reload_collection();
            decks::refresh(state);
            state.toast(
                ToastKind::Success,
                format!("{count} cards due by the exam date"),
            );
        }
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not build the cram deck: {error}"),
        ),
    }
}

/// The dialog, mounted above the shell, or `None` while closed.
#[expect(
    clippy::needless_pass_by_ref_mut,
    reason = "the module contract receives the view context"
)]
pub fn dialog(state: &AppState, cx: &mut Cx<AppState>) -> Option<El> {
    let _deck = state.exam.deck?;
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let width = (state.width - 32.0).clamp(0.0, 480.0);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let height = (viewport - 32.0 - reserved).clamp(0.0, 752.0);
    let title = format!("Exam date: {}", state.exam.name);
    let preview = state.exam.preview.as_ref();
    let error = preview
        .and_then(|result| result.as_ref().err())
        .or(state.exam.error.as_ref());
    let mut panel = rune::col()
        .key("exam-modal")
        .role("dialog")
        .label(title.clone())
        .w(width)
        .h(height)
        .min_w(0.0)
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(24.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .on_key_preview(view::key_preview)
        .modal(true, close)
        .child(
            rune::text(title)
                .font(theme::text_style(20.0, 700.0))
                .color(colors.text),
        )
        .child(ScrollBar::scroll_bar(
            rune::col()
                .key("exam-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec::default())
                .child(view::body(
                    &state.exam,
                    &kit,
                    colors,
                    preview.and_then(|result| result.as_ref().ok()),
                )),
            &kit,
        ));
    if let Some(message) = error {
        panel = panel.child(
            rune::text(message.clone())
                .font(theme::text_style(13.0, 400.0))
                .color(colors.red),
        );
    }
    if mobile {
        panel = panel.mb(theme::MOBILE_NAV_HEIGHT);
    }
    panel = panel.child(view::footer(style, width < 420.0, state.exam.stored));

    let backdrop = components::modal_scrim("exam-backdrop", colors);
    Some(components::modal_layer("exam-layer", backdrop, panel))
}

#[cfg(test)]
mod tests {
    use super::chip_label;
    use super::cram_allowed;
    use super::cram_definition;
    use super::draft;
    use super::local_day;
    use super::now_secs;
    use super::save;
    use super::start_cram;
    use crate::app::Launch;
    use crate::app::State;
    use crate::decks;
    use ranki_model::ExamPlan;
    use ranki_model::NewNote;
    use ranki_model::StockModelKind;
    use ranki_model::Store;
    use std::sync::Arc;
    use std::sync::Mutex;

    fn seeded() -> (tempfile::TempDir, State, i64) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Midterms").expect("deck");
        for index in 0..3 {
            let note = NewNote {
                model_id: model.id,
                deck_id: deck.id,
                fields: vec![
                    format!("Question {index}?"),
                    format!("Answer {index}!"),
                ],
                tags: Vec::new(),
            };
            store.add_note(&note).expect("note");
        }
        let state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        (dir, state, deck.id)
    }

    fn plan(deck: i64, days: i64, buffer: u8) -> ExamPlan {
        ExamPlan {
            deck,
            date: local_day(now_secs()).saturating_add(days),
            buffer_days: buffer,
            review_cap: 200,
            created_at: now_secs(),
        }
    }

    fn day(year: i32, month: u32, day: u32) -> i64 {
        super::day_of(
            chrono::NaiveDate::from_ymd_opt(year, month, day).expect("date"),
        )
    }

    #[test]
    fn a_month_reports_its_first_day_length_and_lead() {
        let april = super::month_of(day(2026, 4, 12));
        assert_eq!(april.first, day(2026, 4, 1));
        assert_eq!(april.len, 30);
        assert_eq!(april.lead, 2, "April 2026 starts on a Wednesday");
        assert_eq!(april.label, "April 2026");
        assert_eq!(super::month_of(day(2024, 2, 29)).len, 29);
    }

    #[test]
    fn a_day_number_reads_back_as_a_calendar_date() {
        assert_eq!(super::date_label(day(2026, 4, 12)), "Sun 12 Apr 2026");
        assert_eq!(
            super::date_of(day(2026, 4, 12)).map(|date| date.to_string()),
            Some(String::from("2026-04-12"))
        );
    }

    #[test]
    fn picking_a_day_sets_the_month_and_the_date() {
        let (_dir, mut state, deck) = seeded();
        super::open(&mut state, deck);
        let chosen = local_day(now_secs()).saturating_add(90);
        let month = super::month_of(chosen);
        super::pick(&mut state, chosen);
        assert_eq!(state.exam.date, chosen);
        assert_eq!(state.exam.month, month.first);
        assert!(
            state.exam.preview.as_ref().is_some_and(Result::is_ok),
            "a future day reprojects the plan"
        );
        super::shift_month(&mut state, -1);
        assert!(state.exam.month < month.first);
        super::shift_month(&mut state, 1);
        assert_eq!(state.exam.month, month.first);
    }

    #[test]
    fn opening_seeds_defaults_and_a_stored_plan() {
        let (_dir, mut state, deck) = seeded();
        super::open(&mut state, deck);
        let today = local_day(now_secs());
        assert_eq!(state.exam.deck, Some(deck));
        assert_eq!(state.exam.buffer.value(), Some(3.0));
        assert_eq!(state.exam.date, today + 30);
        assert!(!state.exam.stored);

        state
            .store
            .write_exam_plan(&plan(deck, 12, 7))
            .expect("write");
        super::open(&mut state, deck);
        assert_eq!(state.exam.buffer.value(), Some(7.0));
        assert_eq!(state.exam.review_cap.text, "200");
        assert!(state.exam.stored);
        assert_eq!(state.exam.date, today + 12);
        assert!(state.exam.preview.as_ref().is_some_and(Result::is_ok));
    }

    #[test]
    fn saving_stores_the_form_plan() {
        let (_dir, mut state, deck) = seeded();
        super::open(&mut state, deck);
        state.exam.date = local_day(now_secs()) + 40;
        state.exam.buffer.set_value(Some(7.0));
        state.exam.review_cap = rune::TextEdit::new("25");
        assert_eq!(draft(&state).expect("draft").buffer_days, 7);
        save(&mut state);
        assert_eq!(state.exam.deck, None);
        let stored = state.store.exam_plans().expect("plans");
        assert_eq!(stored.first().map(|plan| plan.review_cap), Some(25));
    }

    #[test]
    fn saving_reports_a_past_date() {
        let (_dir, mut state, deck) = seeded();
        super::open(&mut state, deck);
        state.exam.date = local_day(now_secs()) - 1;
        save(&mut state);
        assert_eq!(state.exam.deck, Some(deck), "the dialog stays open");
        assert!(
            state
                .exam
                .error
                .as_deref()
                .is_some_and(|error| error.contains("future"))
        );
        assert_eq!(state.store.exam_plans().expect("plans").len(), 0);
    }

    #[test]
    fn the_chip_reads_the_pace_and_consolidation() {
        let (_dir, mut state, deck) = seeded();
        state
            .store
            .write_exam_plan(&plan(deck, 24, 3))
            .expect("write");
        decks::refresh(&mut state);
        assert_eq!(
            chip_label(&state, "Midterms").as_deref(),
            Some("24d - 1 new/day")
        );
        assert_eq!(chip_label(&state, "Other"), None);

        state
            .store
            .write_exam_plan(&plan(deck, 2, 3))
            .expect("write");
        decks::refresh(&mut state);
        assert_eq!(
            chip_label(&state, "Midterms").as_deref(),
            Some("2d - no new cards")
        );
    }

    #[test]
    fn the_cram_deck_searches_due_cards_and_previews_them() {
        let plan = plan(7, 24, 3);
        let definition =
            cram_definition("Midterms", &plan, local_day(now_secs()));
        assert!(!definition.reschedule, "answers must not reschedule");
        let term = definition.terms.first().expect("one term");
        assert_eq!(term.search, "deck:\"Midterms\" prop:due<=24");
        assert_eq!(term.limit, 99_999);
        assert!(term.order.is_supported());
        assert_eq!(definition.preview_good_secs, 0, "Good sends cards home");

        let quoted =
            cram_definition("Bio 2::\"x\"", &plan, local_day(now_secs()));
        assert_eq!(
            quoted.terms.first().map(|term| term.search.as_str()),
            Some("deck:\"Bio 2::\\\"x\\\"\" prop:due<=24")
        );
    }

    #[test]
    fn cramming_creates_one_deck_and_refills_it() {
        let (_dir, mut state, deck) = seeded();
        state
            .store
            .write_exam_plan(&plan(deck, 24, 3))
            .expect("write");
        decks::refresh(&mut state);
        start_cram(&mut state, deck);
        let cram: Vec<_> = state
            .decks
            .iter()
            .filter(|item| item.name.ends_with("(exam)"))
            .collect();
        assert_eq!(cram.len(), 1, "one cram deck");
        let created = cram.first().map(|item| item.id).expect("id");
        let definition = state
            .store
            .filtered_deck(created)
            .expect("read")
            .expect("a filtered deck");
        assert_eq!(
            definition.terms.first().map(|term| term.search.as_str()),
            Some("deck:\"Midterms\" prop:due<=24")
        );

        start_cram(&mut state, deck);
        let again = state
            .decks
            .iter()
            .filter(|item| item.name.ends_with("(exam)"))
            .count();
        assert_eq!(again, 1, "a second request refills the same deck");
    }

    #[test]
    fn cramming_stops_once_the_exam_is_over() {
        let today = local_day(now_secs());
        assert!(cram_allowed(&plan(7, 24, 3), today), "before the exam");
        assert!(cram_allowed(&plan(7, 0, 3), today), "on the exam day");
        assert!(!cram_allowed(&plan(7, -3, 3), today), "after the exam");
    }
}
