use std::collections::HashMap;

use fsrs::MemoryState;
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
use crate::fsrs::IntervalPolicy;
use crate::fsrs::clamp_desired_retention;
use crate::fsrs::memory;
use ranki_model::num::f32_from_u32;

const MAX_ROWS: i64 = 366;

const PLANNED_RATING: Rating = Rating::Good;

#[derive(Clone, Copy, Debug)]
pub struct ExamWindow<'a> {
    today: i64,
    plan: &'a ExamPlan,
    state: ExamDeckState,
}

impl<'a> ExamWindow<'a> {
    #[must_use]
    pub const fn new(
        today: i64,
        plan: &'a ExamPlan,
        state: ExamDeckState,
    ) -> Self {
        Self { today, plan, state }
    }

    fn phase(&self) -> ExamPhase {
        self.plan.phase(self.today)
    }

    fn pace(&self, unseen: u32) -> u32 {
        let days = self
            .plan
            .date
            .saturating_sub(self.today)
            .saturating_sub(i64::from(self.plan.buffer_days));
        let planned_days = u32::try_from(days.max(1)).unwrap_or(u32::MAX);
        unseen
            .div_ceil(planned_days)
            .min(self.plan.review_cap)
            .min(MAX_NEW_PER_DAY)
    }

    fn learning_days(&self) -> i64 {
        self.plan
            .date
            .saturating_sub(self.today)
            .saturating_sub(i64::from(self.plan.buffer_days))
            .max(0)
    }

    #[must_use]
    pub fn new_limit(&self) -> Option<u32> {
        let pace = self.pace(
            self.state
                .unseen
                .saturating_add(self.state.introduced_today),
        );
        let manual = self.state.manual_new_limit;
        match self.phase() {
            ExamPhase::Learn { .. } => {
                Some(manual.map_or(pace, |deck_limit| deck_limit.min(pace)))
            }
            ExamPhase::Consolidate { .. } => Some(0),
            ExamPhase::Aftermath { .. } => {
                let ceiling =
                    AFTERMATH_NEW_LIMIT.min(self.state.preset_new_limit);
                Some(
                    manual
                        .map_or(ceiling, |deck_limit| deck_limit.min(ceiling)),
                )
            }
            ExamPhase::ExamDay | ExamPhase::Done => None,
        }
    }
}

#[must_use]
pub fn limit(today: i64, plan: &ExamPlan, state: ExamDeckState) -> Option<u32> {
    ExamWindow::new(today, plan, state).new_limit()
}

#[derive(Clone, Debug)]
pub struct ProjectionPolicy {
    params: FsrsParams,
    interval: IntervalPolicy,
    retention: f32,
    default_new_limit: u32,
}

impl ProjectionPolicy {
    #[must_use]
    pub fn new(preset: &DeckPreset, retention: f32) -> Self {
        let desired = clamp_desired_retention(retention);
        let params =
            FsrsParams::from_slice(preset.fsrs_params()).unwrap_or_default();
        let maximum_interval = i32::try_from(preset.maximum_interval)
            .unwrap_or(i32::MAX)
            .max(1);
        let interval =
            IntervalPolicy::new(desired, params.decay(), maximum_interval);
        Self {
            params,
            interval,
            retention: desired,
            default_new_limit: preset.new_per_day,
        }
    }

    const fn model(&self) -> memory::ReviewModel<'_> {
        memory::ReviewModel::new(&self.params, self.retention)
    }

    #[must_use]
    pub fn project(&self, window: &ExamWindow<'_>) -> Projection {
        let limit = window.new_limit();
        let applied = limit.unwrap_or_else(|| {
            window
                .state
                .manual_new_limit
                .unwrap_or(self.default_new_limit)
        });
        let pace = window.pace(window.state.unseen);
        let mut run = ProjectionRun::new(self, *window);
        run.introduce(limit.unwrap_or(0));
        run.finish(applied, pace)
    }
}

struct Cohort {
    first_day: i64,
    size: u32,
    initial_stability: f32,
    planning_stability: f32,
    difficulty: f32,
    last_day: i64,
    reviews: Vec<(i64, f32)>,
}

impl Cohort {
    const fn new(first_day: i64, size: u32, initial: MemoryState) -> Self {
        Self {
            first_day,
            size,
            initial_stability: initial.stability,
            planning_stability: initial.stability,
            difficulty: initial.difficulty,
            last_day: first_day,
            reviews: Vec::new(),
        }
    }
}

struct ProjectionRun<'p, 'e> {
    policy: &'p ProjectionPolicy,
    window: ExamWindow<'e>,
    cohorts: Vec<Cohort>,
    review_counts: HashMap<i64, u32>,
}

impl<'p, 'e> ProjectionRun<'p, 'e> {
    fn new(policy: &'p ProjectionPolicy, window: ExamWindow<'e>) -> Self {
        Self {
            policy,
            window,
            cohorts: Vec::new(),
            review_counts: HashMap::new(),
        }
    }

    fn introduce(&mut self, applied: u32) {
        if !matches!(self.window.phase(), ExamPhase::Learn { .. })
            || applied == 0
        {
            return;
        }
        let learn_days = self.window.learning_days();
        if learn_days <= 0 {
            return;
        }
        let mut remaining = self.window.state.unseen;
        let today_room =
            applied.saturating_sub(self.window.state.introduced_today);
        let first_size = today_room.min(remaining);
        if first_size > 0 {
            remaining = remaining.saturating_sub(first_size);
            self.add_cohort(0, first_size);
        }
        let later_days = learn_days.saturating_sub(1);
        let full_days =
            i64::from(remaining.div_euclid(applied)).min(later_days);
        for offset in 1..=full_days {
            self.add_cohort(offset, applied);
        }
        let used = u32::try_from(full_days).unwrap_or(u32::MAX);
        let unresolved = remaining.saturating_sub(applied.saturating_mul(used));
        if full_days < later_days && unresolved > 0 {
            let offset = full_days.saturating_add(1);
            self.add_cohort(offset, unresolved.min(applied));
        }
    }

    fn add_cohort(&mut self, offset: i64, size: u32) {
        let initial = self.policy.model().initial_memory(PLANNED_RATING);
        let mut cohort = Cohort::new(
            self.window.today.saturating_add(offset),
            size,
            initial,
        );
        self.schedule_cohort(&mut cohort);
        self.cohorts.push(cohort);
    }

    fn schedule_cohort(&mut self, cohort: &mut Cohort) {
        while self.advance_cohort(cohort) {}
    }

    fn advance_cohort(&mut self, cohort: &mut Cohort) -> bool {
        let model = self.policy.model();
        let interval = self.policy.interval.days(cohort.planning_stability);
        let day = cohort.last_day.saturating_add(i64::from(interval.max(1)));
        if day > self.window.plan.date || day == cohort.last_day {
            return false;
        }
        let counts = self.review_counts.entry(day).or_insert(0);
        *counts = counts.saturating_add(cohort.size);
        let elapsed = u32::try_from(day.saturating_sub(cohort.last_day))
            .unwrap_or(u32::MAX);
        let history = memory::ReviewHistory::new(
            Some(MemoryState {
                stability: cohort.planning_stability,
                difficulty: cohort.difficulty,
            }),
            elapsed,
        );
        let updated = model.update_memory(history, PLANNED_RATING);
        cohort.planning_stability = updated.stability;
        cohort.difficulty = updated.difficulty;
        cohort.reviews.push((day, updated.stability));
        cohort.last_day = day;
        true
    }

    fn coverage(&self, day: i64) -> f32 {
        let mut weighted = 0.0_f32;
        let mut total = 0_u32;
        for cohort in &self.cohorts {
            let (contribution, count) = self.cohort_contribution(cohort, day);
            weighted += contribution;
            total = total.saturating_add(count);
        }
        if total == 0 {
            0.0
        } else {
            weighted / f32_from_u32(total)
        }
    }

    fn cohort_contribution(&self, cohort: &Cohort, day: i64) -> (f32, u32) {
        if cohort.first_day > day {
            return (0.0, 0);
        }
        let model = self.policy.model();
        let (reviewed, stability) = cohort
            .reviews
            .iter()
            .rev()
            .find(|(review_day, _)| *review_day <= day)
            .map_or(
                (cohort.first_day, cohort.initial_stability),
                |(when, after)| (*when, *after),
            );
        let elapsed =
            u32::try_from(day.saturating_sub(reviewed)).unwrap_or(u32::MAX);
        let contribution =
            model.retention(stability, elapsed) * f32_from_u32(cohort.size);
        (contribution, cohort.size)
    }

    fn introduced_on(&self, day: i64) -> u32 {
        self.cohorts
            .iter()
            .filter(|cohort| cohort.first_day == day)
            .map(|cohort| cohort.size)
            .fold(0_u32, u32::saturating_add)
    }

    const fn review_total(&self, day: i64, count: u32) -> u32 {
        if day == self.window.today {
            count.saturating_add(self.window.state.due)
        } else {
            count
        }
    }

    fn build_row(&self, day: i64, row_peak: u32) -> ProjectionRow {
        let introduced = self.introduced_on(day);
        let mut reviews = self.review_counts.get(&day).copied().unwrap_or(0);
        if day == self.window.today {
            reviews = reviews.saturating_add(self.window.state.due);
        }
        let peak = row_peak.max(reviews);
        ProjectionRow {
            day,
            introduced,
            reviews,
            peak,
            coverage: self.coverage(day),
        }
    }

    fn build_rows(&self, today: i64, end: i64) -> Vec<ProjectionRow> {
        let mut rows = Vec::new();
        let mut row_peak = 0_u32;
        for day in today..=end {
            let row = self.build_row(day, row_peak);
            row_peak = row.peak;
            rows.push(row);
        }
        rows
    }

    fn finish(self, applied: u32, planned_pace: u32) -> Projection {
        let today = self.window.today;
        let state = self.window.state;
        let plan = self.window.plan;
        let end = plan
            .date
            .min(today.saturating_add(MAX_ROWS.saturating_sub(1)))
            .max(today);
        let peak = self
            .review_counts
            .iter()
            .map(|(&day, &count)| self.review_total(day, count))
            .max()
            .unwrap_or(state.due)
            .max(state.due);
        let rows = self.build_rows(today, end);
        let coverage = self.coverage(plan.date);
        let introduced = self
            .cohorts
            .iter()
            .map(|cohort| cohort.size)
            .fold(0_u32, u32::saturating_add);
        Projection {
            days_left: plan.date.saturating_sub(today),
            unseen: state.unseen,
            pace: planned_pace,
            applied,
            behind: matches!(self.window.phase(), ExamPhase::Learn { .. })
                && state
                    .manual_new_limit
                    .is_some_and(|deck_limit| deck_limit < planned_pace),
            peak,
            coverage,
            rows,
            shortfall: Shortfall {
                cards: state.unseen.saturating_sub(introduced),
                peak_over: peak.saturating_sub(plan.review_cap),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::DeckPreset;
    use ranki_model::ExamDeckState;
    use ranki_model::ExamPlan;

    use super::ExamWindow;
    use super::ProjectionPolicy;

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
        let window = ExamWindow::new(today, &plan, state);
        let at_preset =
            ProjectionPolicy::new(&preset, preset.desired_retention)
                .project(&window);
        let overridden = ProjectionPolicy::new(&preset, 0.99).project(&window);
        let reviews = |projection: &ranki_model::Projection| {
            projection.rows.iter().map(|row| row.reviews).sum::<u32>()
        };
        assert_ne!(reviews(&at_preset), reviews(&overridden));
    }

    #[test]
    fn shortfall_counts_new_cards_the_manual_limit_leaves_out() {
        let today = 20_000;
        let plan = ExamPlan {
            deck: 1,
            date: today + 10,
            buffer_days: 0,
            review_cap: 200,
            created_at: 0,
        };
        let state = ExamDeckState {
            unseen: 100,
            due: 0,
            manual_new_limit: Some(2),
            preset_new_limit: 20,
            introduced_today: 0,
        };
        let preset = DeckPreset::default();
        let projection =
            ProjectionPolicy::new(&preset, preset.desired_retention)
                .project(&ExamWindow::new(today, &plan, state));
        assert_eq!(projection.applied, 2);
        assert_eq!(projection.shortfall.cards, 80);
    }
}
