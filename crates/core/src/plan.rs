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
use crate::fsrs::initial_memory;
use crate::fsrs::interval_days_for_stability;
use crate::fsrs::retrievability;
use crate::fsrs::review_memory;
use crate::shared::as_f32;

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
    fn new(preset: &DeckPreset) -> Self {
        Self {
            params: FsrsParams::from_slice(preset.fsrs_params())
                .unwrap_or_default(),
            retention: clamp_desired_retention(preset.desired_retention),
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
                break;
            }
            remaining = remaining.saturating_sub(size);
            let (stability, mut difficulty) =
                initial_memory(&self.params, PLANNED_RATING);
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
                if day > plan.date {
                    break;
                }
                let counts = review_counts.entry(day).or_insert(0);
                *counts = counts.saturating_add(size);
                let elapsed =
                    u32::try_from(day.saturating_sub(last)).unwrap_or(u32::MAX);
                let (next_stability, next_difficulty) = review_memory(
                    &self.params,
                    card_stability,
                    difficulty,
                    elapsed,
                    PLANNED_RATING,
                );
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
/// cheap to draw.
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
) -> Projection {
    let planning = Plan::new(preset);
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
        weighted += retrievability(&planning.params, stability, elapsed)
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
    use ranki_model::ExamPhase;
    use ranki_model::ExamPlan;

    use super::project;

    const TODAY: i64 = 20_000;

    fn plan(days: i64, buffer: u8, cap: u32) -> ExamPlan {
        ExamPlan {
            deck: 1,
            date: TODAY.saturating_add(days),
            buffer_days: buffer,
            review_cap: cap,
            created_at: 0,
        }
    }

    fn deck(unseen: u32, manual: Option<u32>) -> ExamDeckState {
        deck_with_preset(unseen, manual, DeckPreset::default().new_per_day)
    }

    fn deck_with_preset(
        unseen: u32,
        manual: Option<u32>,
        preset_limit: u32,
    ) -> ExamDeckState {
        ExamDeckState {
            unseen,
            due: 0,
            manual_new_limit: manual,
            preset_new_limit: preset_limit,
            introduced_today: 0,
        }
    }

    fn preset() -> DeckPreset {
        DeckPreset::default()
    }

    #[test]
    fn pace_spreads_unseen_cards_over_the_learning_days() {
        let projection =
            project(TODAY, &plan(30, 3, 999), deck(100, Some(20)), &preset());
        assert_eq!(projection.days_left, 30);
        assert_eq!(projection.pace, 100_u32.div_ceil(27));
        assert_eq!(projection.applied, 4, "the pace is below the deck limit");
        assert!(!projection.behind);
        assert_eq!(projection.rows.len(), 31);
        assert_eq!(projection.rows.first().map(|row| row.introduced), Some(4));
    }

    #[test]
    fn a_lower_deck_limit_reports_behind_instead_of_raising_it() {
        let projection =
            project(TODAY, &plan(10, 0, 999), deck(100, Some(3)), &preset());
        assert_eq!(projection.pace, 10);
        assert_eq!(projection.applied, 3);
        assert!(projection.behind);
    }

    #[test]
    fn pace_clamps_to_the_review_cap_and_the_hard_ceiling() {
        let tight =
            project(TODAY, &plan(30, 3, 4), deck(100, Some(20)), &preset());
        assert_eq!(tight.pace, 4);
        assert_eq!(tight.applied, 4);
        assert!(!tight.behind);
        let wide = project(
            TODAY,
            &plan(30, 3, 999),
            deck(5_000, Some(200)),
            &preset(),
        );
        assert_eq!(wide.pace, 60);
        assert!(!wide.feasible(), "60 a day cannot reach 5000 in 27 days");
        assert_eq!(wide.shortfall.cards, 5_000 - 27 * 60);
    }

    #[test]
    fn consolidate_introduces_nothing_and_keeps_reviews() {
        let projection =
            project(TODAY, &plan(2, 3, 200), deck(100, Some(20)), &preset());
        assert!(matches!(
            plan(2, 3, 200).phase(TODAY),
            ExamPhase::Consolidate { days: 2 }
        ));
        assert_eq!(projection.applied, 0);
        assert!(projection.rows.iter().all(|row| row.introduced == 0));
        assert_eq!(projection.shortfall.cards, 100);
    }

    #[test]
    fn a_long_plan_models_every_introduction() {
        let projection =
            project(TODAY, &plan(300, 3, 999), deck(300, None), &preset());
        let introduced: u32 = projection
            .rows
            .iter()
            .map(|row| row.introduced)
            .fold(0, u32::saturating_add);
        assert_eq!(introduced, 300, "every card is introduced");
        assert!(
            projection.coverage > 0.0,
            "coverage counts the late cohorts too"
        );
    }

    #[test]
    fn reviews_run_to_the_exam_date() {
        let mut short = preset();
        short.maximum_interval = 1;
        let projection =
            project(TODAY, &plan(40, 0, 999), deck(1, None), &short);
        let reviews: u32 = projection
            .rows
            .iter()
            .map(|row| row.reviews)
            .fold(0, u32::saturating_add);
        assert!(
            reviews >= 30,
            "a daily review card is reviewed daily, got {reviews}"
        );
    }

    #[test]
    fn exam_day_reports_the_limit_the_deck_keeps() {
        let projection =
            project(TODAY, &plan(0, 3, 999), deck(10, Some(3)), &preset());
        assert_eq!(projection.applied, 3, "the deck's own limit still applies");
    }

    #[test]
    fn today_s_introductions_do_not_shrink_the_pace() {
        let mut state = deck(4, None);
        state.introduced_today = 3;
        let projection = project(TODAY, &plan(1, 0, 999), state, &preset());
        assert_eq!(projection.applied, 7, "the queue subtracts today's three");
        assert_eq!(projection.rows.first().map(|row| row.introduced), Some(4));
    }

    #[test]
    fn aftermath_keeps_a_low_ceiling() {
        let projection =
            project(TODAY, &plan(-2, 3, 200), deck(100, Some(20)), &preset());
        assert_eq!(projection.applied, 5);
        assert_eq!(projection.rows.len(), 1);
        let quiet = project(
            TODAY,
            &plan(-2, 3, 200),
            deck_with_preset(100, None, 2),
            &preset(),
        );
        assert_eq!(quiet.applied, 2, "a low preset stays low");
    }

    #[test]
    fn peak_reviews_stay_under_the_cap_when_the_plan_is_loose() {
        let projection =
            project(TODAY, &plan(120, 3, 999), deck(120, Some(200)), &preset());
        assert_eq!(projection.pace, 2);
        assert!(
            projection.feasible(),
            "shortfall: {:?}",
            projection.shortfall
        );
        assert!(
            projection.peak <= projection.pace.max(1) * 4,
            "peak {} with {} new a day",
            projection.peak,
            projection.pace
        );
        assert!(
            (0.0..=1.0).contains(&projection.coverage),
            "coverage {}",
            projection.coverage
        );
        assert!(
            projection.coverage > 0.7,
            "coverage {} is too low at 90% retention",
            projection.coverage
        );
    }

    #[test]
    fn a_heavy_push_reports_the_cards_it_cannot_reach() {
        let projection =
            project(TODAY, &plan(30, 3, 20), deck(800, Some(200)), &preset());
        assert_eq!(projection.pace, 20);
        assert!(!projection.feasible());
        assert_eq!(projection.shortfall.cards, 800 - 27 * 20);
        assert!(projection.peak > 20, "peak {}", projection.peak);
    }

    #[test]
    fn a_tight_review_cap_reports_the_peak_it_cannot_hold() {
        let projection =
            project(TODAY, &plan(60, 0, 3), deck(120, Some(200)), &preset());
        assert_eq!(projection.pace, 2);
        assert!(projection.peak > 3, "peak {}", projection.peak);
        assert!(!projection.feasible());
        assert_eq!(
            projection.shortfall.peak_over,
            projection.peak - 3,
            "the cap is the shortfall"
        );
        assert_eq!(projection.shortfall.cards, 0);
    }

    #[test]
    fn rows_cover_every_day_up_to_the_exam() {
        let projection =
            project(TODAY, &plan(10, 0, 200), deck(10, Some(20)), &preset());
        let first = projection.rows.first().map(|row| row.day);
        let last = projection.rows.last().map(|row| row.day);
        assert_eq!(first, Some(TODAY));
        assert_eq!(last, Some(TODAY + 10));
        let introduced: u32 =
            projection.rows.iter().map(|row| row.introduced).sum();
        assert_eq!(introduced, 10);
        let peak = projection.rows.last().map(|row| row.peak);
        assert_eq!(peak, Some(projection.peak));
    }
}
