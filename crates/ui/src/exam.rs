//! Exam date dialog: the date, buffer and review cap for one deck.
//!
//! The dialog previews the plan before saving it. Nothing here writes a pace
//! into a preset: the pace is derived from the plan every time it is read.

mod calendar;
mod view;

pub use crate::app::now_secs;

use chrono::Datelike as _;

use ranki_model::ExamPhase;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use ranki_model::StoreError;
use rune::Cx;
use rune::El;
use rune::TextEdit;
use rune_kit::NumberFieldState;

use crate::app::State as AppState;
use crate::app::ToastKind;
use crate::browse::{AfterWrite, Outcome, queue_write};
use crate::components;
use crate::theme::{self};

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
    // The footer disables Save for a plan that cannot fit. Enter reaches
    // this function directly, so the gate lives here as well: recompute the
    // projection from the form as it stands and refuse an infeasible plan.
    if let Ok(status) = preview(state)
        && view::blocked_reason(Some(&status)).is_some()
    {
        state.exam.preview = Some(Ok(status));
        return;
    }
    let plan = match draft(state) {
        Ok(plan) => plan,
        Err(error) => {
            state.exam.error = Some(error);
            return;
        }
    };
    close(state);
    queue_write(state, move |store| {
        // Writes queued ahead of this one land first, so recheck against
        // the collection as it stands now, not as it was at submit time.
        if let Ok(status) = store.exam_preview(&plan, now_secs())
            && let Some(reason) = view::blocked_reason(Some(&status))
        {
            return Outcome {
                error: Some(StoreError::Backend(reason)),
                failed: Some("save the exam date"),
                after: AfterWrite::Decks,
                ..Outcome::default()
            };
        }
        match store.write_exam_plan(&plan) {
            Ok(()) => Outcome {
                after: AfterWrite::Decks,
                toast: Some((
                    ToastKind::Success,
                    String::from("Exam date saved"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("save the exam date"),
                after: AfterWrite::Decks,
                ..Outcome::default()
            },
        }
    });
}

/// Removes the deck's plan and refreshes the deck screen.
pub fn remove(state: &mut AppState) {
    let Some(deck) = state.exam.deck else {
        return;
    };
    close(state);
    queue_write(state, move |store| match store.delete_exam_plan(deck) {
        Ok(_) => Outcome {
            after: AfterWrite::Decks,
            toast: Some((
                ToastKind::Success,
                String::from("Exam date removed"),
            )),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("remove the exam date"),
            after: AfterWrite::Decks,
            ..Outcome::default()
        },
    });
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
    if !state.decks.iter().any(|item| item.id == deck) {
        return;
    }
    queue_write(state, move |store| {
        // The plan and any cram deck already there are read here, behind
        // every write queued before this one, so a second cram refills the
        // deck the first one made instead of colliding with its name.
        let Some(plan) = store
            .exam_plans()
            .unwrap_or_default()
            .into_iter()
            .find(|plan| plan.deck == deck && cram_allowed(plan, today))
        else {
            return Outcome::default();
        };
        // The deck name is read here too, so a rename still owed cannot
        // pair one deck's name with another deck's plan.
        let Some(name) = store
            .decks()
            .unwrap_or_default()
            .into_iter()
            .find(|item| item.id == deck)
            .map(|item| item.name)
        else {
            return Outcome::default();
        };
        let definition = cram_definition(&name, &plan, today);
        let cram = format!("{name} (exam)");
        let existing = store
            .decks()
            .unwrap_or_default()
            .iter()
            .find(|item| item.name == cram)
            .map(|item| item.id)
            .filter(|id| store.filtered_deck(*id).ok().flatten().is_some());
        let result = match existing {
            Some(id) => store.update_filtered_deck(id, &definition, true),
            None => store
                .create_filtered_deck(&cram, &definition, true)
                .map(|(_id, count)| count),
        };
        match result {
            Ok(count) => Outcome {
                after: AfterWrite::Decks,
                toast: Some((
                    ToastKind::Success,
                    format!("{count} cards due by the exam date"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("build the cram deck"),
                after: AfterWrite::Decks,
                ..Outcome::default()
            },
        }
    });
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
    let (mut width, mut height, mobile) =
        components::dialog_size(state, cx, 480.0, 768.0);
    if mobile {
        // A phone width opens as a full width sheet, so the calendar grid
        // gets the window width and its cells reach the touch target.
        // Resizing back to a desktop width returns the card dialog. The
        // sheet also takes the dialog margin back from the height, so the
        // taller calendar still leaves the preview on screen. The bottom
        // inset below keeps the sheet clear of the phone nav bar.
        width = state.width;
        height += 32.0;
    }
    let title = format!("Exam date: {}", state.exam.name);
    let preview = state.exam.preview.as_ref();
    let error = preview
        .and_then(|result| result.as_ref().err())
        .or(state.exam.error.as_ref());
    let status = preview.and_then(|result| result.as_ref().ok());
    let body = view::body(&state.exam, &kit, colors, status, mobile);
    let blocked = view::blocked_reason(status);
    let dialog =
        components::Modal::new("exam", title, width, height, body, close)
            .keys(|app, event, _tx| {
                components::escape_enter(app, event, close, save)
            })
            .footer(view::footer(style, state.exam.stored, blocked.as_ref()))
            .error(error.cloned())
            .inset_if_mobile(mobile)
            .sheet(mobile);
    Some(dialog.build(style, &kit))
}

#[cfg(test)]
mod tests {

    use super::local_day;
    use super::now_secs;

    use super::start_cram;
    use crate::app::Launch;
    use crate::app::State;
    use crate::browse::Queue;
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
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        state.browse.queue = Queue::inline();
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
}
