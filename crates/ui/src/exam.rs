mod calendar;
mod view;

use crate::app::now_secs;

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

const DEFAULT_DAYS: i64 = 30;

const BUFFER_MESSAGE: &str = "Buffer days must be a whole number from 0 to 14";

const CRAM_LIMIT: u32 = 99_999;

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

pub struct Month {
    pub first: i64,
    pub len: i64,
    pub lead: i64,
    pub label: String,
}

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

pub fn date_label(day: i64) -> String {
    date_of(day)
        .map_or_else(String::new, |date| date.format("%a %d %b %Y").to_string())
}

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

pub fn pick(state: &mut AppState, day: i64) {
    state.exam.date = day;
    state.exam.month = month_of(day).first;
    refresh_preview(state);
}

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

pub fn refresh_preview(state: &mut AppState) {
    let preview = preview(state);
    state.exam.error = None;
    state.exam.preview = Some(preview);
}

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

pub fn preview(state: &AppState) -> Result<ExamStatus, String> {
    let plan = draft(state)?;
    state
        .store
        .exam_preview(&plan, now_secs())
        .map_err(|error| error.to_string())
}

pub fn save(state: &mut AppState) {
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
        if let Ok(status) = store.exam_preview(&plan, now_secs())
            && let Some(reason) = view::blocked_reason(Some(&status))
        {
            return Outcome {
                after: AfterWrite::Decks,
                ..Outcome::failed(
                    StoreError::Backend(reason),
                    "save the exam date",
                )
            };
        }
        match store.write_exam_plan(&plan) {
            Ok(()) => Outcome {
                after: AfterWrite::Decks,
                ..Outcome::toast(
                    ToastKind::Success,
                    String::from("Exam date saved"),
                )
            },
            Err(error) => Outcome {
                after: AfterWrite::Decks,
                ..Outcome::failed(error, "save the exam date")
            },
        }
    });
}

pub fn remove(state: &mut AppState) {
    let Some(deck) = state.exam.deck else {
        return;
    };
    close(state);
    queue_write(state, move |store| match store.delete_exam_plan(deck) {
        Ok(_) => Outcome {
            after: AfterWrite::Decks,
            ..Outcome::toast(
                ToastKind::Success,
                String::from("Exam date removed"),
            )
        },
        Err(error) => Outcome {
            after: AfterWrite::Decks,
            ..Outcome::failed(error, "remove the exam date")
        },
    });
}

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

#[must_use]
pub fn cram_allowed(plan: &ExamPlan, today: i64) -> bool {
    matches!(
        plan.phase(today),
        ExamPhase::Learn { .. }
            | ExamPhase::Consolidate { .. }
            | ExamPhase::ExamDay
    )
}

pub fn start_cram(state: &mut AppState, deck: Id) {
    let today = local_day(now_secs());
    if !state.decks.iter().any(|item| item.id == deck) {
        return;
    }
    queue_write(state, move |store| {
        let Some(plan) = store
            .exam_plans()
            .unwrap_or_default()
            .into_iter()
            .find(|plan| plan.deck == deck && cram_allowed(plan, today))
        else {
            return Outcome::default();
        };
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
                ..Outcome::toast(
                    ToastKind::Success,
                    format!("{count} cards due by the exam date"),
                )
            },
            Err(error) => Outcome {
                after: AfterWrite::Decks,
                ..Outcome::failed(error, "build the cram deck")
            },
        }
    });
}

#[expect(
    clippy::needless_pass_by_ref_mut,
    reason = "the module contract receives the view context"
)]
pub fn dialog(state: &AppState, cx: &mut Cx<AppState>, layer: &mut Vec<El>) {
    let Some(_deck) = state.exam.deck else {
        return;
    };
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let (mut width, mut height, mobile) =
        components::dialog_size(state, cx, 480.0, 768.0);
    if mobile {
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
    dialog.build(style, &kit, layer);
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
