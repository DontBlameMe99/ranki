//! Exam pacing: the per-day plan a deck's exam date produces.
//!
//! Pace is derived on every read and never stored, so a missed day, a new card
//! or a moved exam corrects itself the next time the plan is read. The
//! projection reuses the FSRS interval and retrievability formulas, so its
//! review load and coverage match what the scheduler would do with a steady
//! "Good" answer.

use std::collections::HashMap;

use ranki_model::AFTERMATH_NEW_LIMIT;
use ranki_model::DeckPreset;
use ranki_model::ExamDeckState;
use ranki_model::ExamPhase;
use ranki_model::ExamPlan;
use ranki_model::MAX_NEW_PER_DAY;
use ranki_model::Projection;
use ranki_model::ProjectionRow;
use ranki_model::Rating;
use ranki_model::Shortfall;

use crate::fsrs::FsrsParams;
use crate::fsrs::clamp_desired_retention;
use crate::fsrs::interval_days_for_stability;
use crate::fsrs::memory;
use crate::shared::as_f32;
use fsrs::MemoryState;

/// Days a projection draws a row for. Every planned introduction is modelled;
/// only the drawn rows stop here.
const MAX_ROWS: i64 = 366;

/// The answer a planned card is assumed to get.
const PLANNED_RATING: Rating = Rating::Good;

fn weight(value: u32) -> f32 {
    as_f32(i32::try_from(value).unwrap_or(i32::MAX))
}

/// New cards a day this plan applies today, or `None` when the plan leaves
/// the deck's own limits alone.
///
/// A deck override below the pace wins, so a manual lower limit is never
/// raised. A plan may still raise the deck's preset limit: that is the pace.
#[must_use]
pub fn limit(today: i64, plan: &ExamPlan, state: ExamDeckState) -> Option<u32> {
    let pace = pace(
        plan,
        state.unseen.saturating_add(state.introduced_today),
        today,
    );
    let manual = state.manual_new_limit;
    match plan.phase(today) {
        ExamPhase::Learn { .. } => {
            Some(manual.map_or(pace, |deck_limit| deck_limit.min(pace)))
        }
        ExamPhase::Consolidate { .. } => Some(0),
        ExamPhase::Aftermath { .. } => {
            let ceiling = AFTERMATH_NEW_LIMIT.min(state.preset_new_limit);
            Some(manual.map_or(ceiling, |deck_limit| deck_limit.min(ceiling)))
        }
        ExamPhase::ExamDay | ExamPhase::Done => None,
    }
}

/// The pace the plan wants today, before the deck's own limit.
fn pace(plan: &ExamPlan, unseen: u32, today: i64) -> u32 {
    let days = plan
        .date
        .saturating_sub(today)
        .saturating_sub(i64::from(plan.buffer_days));
    let planned_days = u32::try_from(days.max(1)).unwrap_or(u32::MAX);
    unseen
        .div_ceil(planned_days)
        .min(plan.review_cap)
        .min(MAX_NEW_PER_DAY)
}

/// One group of cards introduced on the same day, sharing a schedule.
struct Cohort {
    first_day: i64,
    size: u32,
    stability: f32,
    /// Review day and the stability the card carries afterwards.
    reviews: Vec<(i64, f32)>,
}

struct Plan {
    params: FsrsParams,
    retention: f32,
    maximum_interval: i32,
}

impl Plan {
    fn new(preset: &DeckPreset, retention: f32) -> Self {
        Self {
            params: FsrsParams::from_slice(preset.fsrs_params())
                .unwrap_or_default(),
            retention: clamp_desired_retention(retention),
            maximum_interval: i32::try_from(preset.maximum_interval)
                .unwrap_or(i32::MAX)
                .max(1),
        }
    }

    /// Returns the cohort's reviews and the reviews each day carries.
    #[expect(
        clippy::too_many_arguments,
        reason = "a cohort walk needs the plan, the deck state and its phase"
    )]
    #[expect(
        clippy::excessive_nesting,
        reason = "the walk keeps the intake and its review schedule together"
    )]
    fn introduce(
        &self,
        today: i64,
        plan: &ExamPlan,
        state: ExamDeckState,
        applied: u32,
        phase: ExamPhase,
    ) -> (Vec<Cohort>, HashMap<i64, u32>) {
        let mut review_counts: HashMap<i64, u32> = HashMap::new();
        let mut cohorts = Vec::new();
        if !matches!(phase, ExamPhase::Learn { .. }) || applied == 0 {
            return (cohorts, review_counts);
        }
        let learn_days = plan
            .date
            .saturating_sub(today)
            .saturating_sub(i64::from(plan.buffer_days))
            .max(0);
        let mut remaining = state.unseen;
        for offset in 0..learn_days {
            let today_room = if offset == 0 {
                applied.saturating_sub(state.introduced_today)
            } else {
                applied
            };
            let size = today_room.min(remaining);
            if size == 0 {
                // Today can be out of room while later days are not. Only an
                // exhausted unseen pool ends the walk.
                if offset == 0 && remaining > 0 {
                    continue;
                }
                break;
            }
            remaining = remaining.saturating_sub(size);
            let initial = memory::initial_memory(&self.params, PLANNED_RATING);
            let (stability, mut difficulty) =
                (initial.stability, initial.difficulty);
            let mut cohort = Cohort {
                first_day: today.saturating_add(offset),
                size,
                stability,
                reviews: Vec::new(),
            };
            let mut last = cohort.first_day;
            let mut card_stability = stability;
            loop {
                let interval = interval_days_for_stability(
                    card_stability,
                    self.retention,
                    self.params.decay(),
                    self.maximum_interval,
                );
                let day = last.saturating_add(i64::from(interval.max(1)));
                if day > plan.date || day == last {
                    break;
                }
                let counts = review_counts.entry(day).or_insert(0);
                *counts = counts.saturating_add(size);
                let elapsed =
                    u32::try_from(day.saturating_sub(last)).unwrap_or(u32::MAX);
                let updated = memory::update_memory(
                    &self.params,
                    MemoryState {
                        stability: card_stability,
                        difficulty,
                    },
                    elapsed,
                    PLANNED_RATING,
                );
                let (next_stability, next_difficulty) =
                    (updated.stability, updated.difficulty);
                card_stability = next_stability;
                difficulty = next_difficulty;
                cohort.reviews.push((day, next_stability));
                last = day;
            }
            cohorts.push(cohort);
        }
        (cohorts, review_counts)
    }
}

/// Projects a plan day by day: introductions, reviews, peak and coverage.
///
/// `today` is a local day number, the same unit as `plan.date`. Rows cover the
/// days from today through the exam, capped at a year so a distant date stays
/// cheap to draw. `retention` is the deck effective retention, with any
/// deck override ahead of the preset value, matching the scheduler.
#[expect(
    clippy::too_many_arguments,
    reason = "the projection is today, the plan, the deck state and the preset"
)]
#[must_use]
pub fn project(
    today: i64,
    plan: &ExamPlan,
    state: ExamDeckState,
    preset: &DeckPreset,
    retention: f32,
) -> Projection {
    let planning = Plan::new(preset, retention);
    let phase = plan.phase(today);
    let limit = limit(today, plan, state);
    let applied = limit.unwrap_or_else(|| {
        state.manual_new_limit.unwrap_or(preset.new_per_day)
    });
    let planned_pace = pace(plan, state.unseen, today);
    let (cohorts, review_counts) =
        planning.introduce(today, plan, state, limit.unwrap_or(0), phase);
    let end = plan
        .date
        .min(today.saturating_add(MAX_ROWS.saturating_sub(1)))
        .max(today);
    let peak = review_counts.iter().fold(state.due, |acc, (day, count)| {
        let day_total = if *day == today {
            count.saturating_add(state.due)
        } else {
            *count
        };
        acc.max(day_total)
    });
    let mut rows = Vec::new();
    let mut row_peak = 0_u32;
    let mut day = today;
    while day <= end {
        let introduced = cohorts
            .iter()
            .filter(|cohort| cohort.first_day == day)
            .fold(0_u32, |total, cohort| total.saturating_add(cohort.size));
        let mut reviews = review_counts.get(&day).copied().unwrap_or(0);
        if day == today {
            reviews = reviews.saturating_add(state.due);
        }
        row_peak = row_peak.max(reviews);
        rows.push(ProjectionRow {
            day,
            introduced,
            reviews,
            peak: row_peak,
            coverage: coverage(&planning, &cohorts, day),
        });
        if day == end {
            break;
        }
        day = day.saturating_add(1);
    }
    let coverage = coverage(&planning, &cohorts, plan.date);
    let daily_ceiling = plan.review_cap.min(MAX_NEW_PER_DAY);
    let learn_days = plan
        .date
        .saturating_sub(today)
        .saturating_sub(i64::from(plan.buffer_days))
        .max(0);
    let reachable = u32::try_from(learn_days.max(0))
        .unwrap_or(u32::MAX)
        .saturating_mul(daily_ceiling)
        .min(state.unseen);
    Projection {
        days_left: plan.date.saturating_sub(today),
        unseen: state.unseen,
        pace: planned_pace,
        applied,
        behind: matches!(phase, ExamPhase::Learn { .. })
            && state
                .manual_new_limit
                .is_some_and(|deck_limit| deck_limit < planned_pace),
        peak,
        coverage,
        rows,
        shortfall: Shortfall {
            cards: state.unseen.saturating_sub(reachable),
            peak_over: peak.saturating_sub(plan.review_cap),
        },
    }
}

/// Mean retrievability on `day` of every card introduced so far.
fn coverage(planning: &Plan, cohorts: &[Cohort], day: i64) -> f32 {
    let mut weighted = 0.0_f32;
    let mut total = 0_u32;
    for cohort in cohorts {
        if cohort.first_day > day {
            continue;
        }
        let (reviewed, stability) = cohort
            .reviews
            .iter()
            .rev()
            .find(|(review_day, _)| *review_day <= day)
            .map_or((cohort.first_day, cohort.stability), |(when, after)| {
                (*when, *after)
            });
        let elapsed =
            u32::try_from(day.saturating_sub(reviewed)).unwrap_or(u32::MAX);
        weighted += memory::retention(&planning.params, stability, elapsed)
            * weight(cohort.size);
        total = total.saturating_add(cohort.size);
    }
    if total == 0 {
        0.0
    } else {
        weighted / weight(total)
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::DeckPreset;
    use ranki_model::ExamDeckState;
    use ranki_model::ExamPlan;

    use super::project;

    #[test]
    fn projection_uses_the_given_retention_ahead_of_the_preset() {
        let today = 20_000;
        let plan = ExamPlan {
            deck: 1,
            date: today + 60,
            buffer_days: 0,
            review_cap: 999,
            created_at: 0,
        };
        let state = ExamDeckState {
            unseen: 600,
            due: 0,
            manual_new_limit: None,
            preset_new_limit: 20,
            introduced_today: 0,
        };
        let preset = DeckPreset::default();
        let at_preset =
            project(today, &plan, state, &preset, preset.desired_retention);
        let overridden = project(today, &plan, state, &preset, 0.99);
        let reviews = |projection: &ranki_model::Projection| {
            projection.rows.iter().map(|row| row.reviews).sum::<u32>()
        };
        assert_ne!(reviews(&at_preset), reviews(&overridden));
    }
}
