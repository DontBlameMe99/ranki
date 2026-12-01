//! Exam date plans: a deck's target date, buffer and review cap.
//!
//! Plans live in collection config and never in deck JSON. Anki decodes a deck
//! with a protobuf schema that drops unknown fields, so a plan written there
//! would vanish the next time Anki saves the collection.

use serde::{Deserialize, Serialize};

use crate::Id;

/// The config key holding every plan as a JSON array.
pub const EXAM_PLANS_KEY: &str = "ranki.exam_plans";

/// Hard ceiling on new cards a day, whatever a plan asks for.
pub const MAX_NEW_PER_DAY: u32 = 60;

/// New-card ceiling kept for the week after an exam, while the review debt
/// from the push lands.
pub const AFTERMATH_NEW_LIMIT: u32 = 5;

/// Days an exam keeps its aftermath ceiling.
pub const AFTERMATH_DAYS: i64 = 7;

/// One deck's exam plan.
///
/// `date` is a local calendar day number: days since 1970-01-01 in the
/// machine's time zone. `review_cap` is the busiest review day the plan may
/// reach: it clamps the new-card pace, and a projection that still exceeds it
/// reports a shortfall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExamPlan {
    pub deck: Id,
    pub date: i64,
    pub buffer_days: u8,
    pub review_cap: u32,
    pub created_at: i64,
}

impl Default for ExamPlan {
    fn default() -> Self {
        Self {
            deck: 0,
            date: 0,
            buffer_days: Self::DEFAULT_BUFFER_DAYS,
            review_cap: 200,
            created_at: 0,
        }
    }
}

impl ExamPlan {
    pub const DEFAULT_BUFFER_DAYS: u8 = 3;
    pub const MAX_BUFFER_DAYS: u8 = 14;
    pub const MIN_REVIEW_CAP: u32 = 1;
    pub const MAX_REVIEW_CAP: u32 = 999;

    /// Why the plan cannot be stored as of `today`, or `None` when it can.
    #[must_use]
    pub const fn rejection(&self, today: i64) -> Option<ExamPlanRejection> {
        if self.date <= today {
            Some(ExamPlanRejection::DateNotInFuture)
        } else if self.buffer_days > Self::MAX_BUFFER_DAYS {
            Some(ExamPlanRejection::BufferOutOfRange)
        } else if self.review_cap < Self::MIN_REVIEW_CAP
            || self.review_cap > Self::MAX_REVIEW_CAP
        {
            Some(ExamPlanRejection::ReviewCapOutOfRange)
        } else {
            None
        }
    }

    /// Which phase of the plan `today` falls in.
    #[must_use]
    pub fn phase(&self, today: i64) -> ExamPhase {
        let days = self.date.saturating_sub(today);
        let buffer = i64::from(self.buffer_days);
        if days > buffer {
            ExamPhase::Learn {
                days: days.saturating_sub(buffer),
            }
        } else if days > 0 {
            ExamPhase::Consolidate { days }
        } else if days == 0 {
            ExamPhase::ExamDay
        } else if days.saturating_abs() <= AFTERMATH_DAYS {
            ExamPhase::Aftermath {
                days_since: days.saturating_abs(),
            }
        } else {
            ExamPhase::Done
        }
    }

    /// Whether the plan still changes anything as of `today`.
    #[must_use]
    pub fn is_live(&self, today: i64) -> bool {
        !matches!(self.phase(today), ExamPhase::Done)
    }
}

/// Why a plan cannot be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExamPlanRejection {
    DateNotInFuture,
    BufferOutOfRange,
    ReviewCapOutOfRange,
}

impl ExamPlanRejection {
    /// The message the dialog and the store report.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::DateNotInFuture => "Exam date must be in the future",
            Self::BufferOutOfRange => "Buffer must be from 0 to 14 days",
            Self::ReviewCapOutOfRange => "Review cap must be from 1 to 999",
        }
    }
}

/// Where a plan stands today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExamPhase {
    /// New cards still go out. `days` counts the introduction days left.
    Learn { days: i64 },
    /// The buffer before the exam: no new cards, reviews only.
    Consolidate { days: i64 },
    /// The exam itself: normal limits return.
    ExamDay,
    /// Up to a week after the exam, with a low new-card ceiling.
    Aftermath { days_since: i64 },
    /// Longer ago than the aftermath window.
    Done,
}

/// What a plan sees of a deck today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExamDeckState {
    /// Cards in the deck subtree that were never introduced.
    pub unseen: u32,
    /// Reviews already due today.
    pub due: u32,
    /// The user's own new-card limit for the deck, set as an override.
    pub manual_new_limit: Option<u32>,
    /// The deck preset's new-card limit, which the plan may raise while it is
    /// introducing cards.
    pub preset_new_limit: u32,
    /// Cards this deck already introduced today. The queue subtracts them
    /// from the day's limit, so the pace has to count them back in.
    pub introduced_today: u32,
}

/// One day of a projection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectionRow {
    pub day: i64,
    pub introduced: u32,
    pub reviews: u32,
    /// The busiest review day from today through this day.
    pub peak: u32,
    /// Mean retrievability of every introduced card on this day.
    pub coverage: f32,
}

/// What a plan cannot reach before the exam.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortfall {
    /// Cards the new-card ceiling cannot introduce in time.
    pub cards: u32,
    /// Reviews on the busiest day above the plan's cap.
    pub peak_over: u32,
}

impl Shortfall {
    #[must_use]
    pub const fn feasible(&self) -> bool {
        self.cards == 0 && self.peak_over == 0
    }
}

/// The per-day plan a deck's exam pace produces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Projection {
    /// Whole days from today to the exam.
    pub days_left: i64,
    pub unseen: u32,
    /// New cards a day the plan wants.
    pub pace: u32,
    /// New cards a day the queue actually uses today.
    pub applied: u32,
    /// The deck's own limit is below the pace, so the plan falls behind.
    pub behind: bool,
    /// The busiest review day.
    pub peak: u32,
    /// Mean retrievability on the exam day.
    pub coverage: f32,
    pub rows: Vec<ProjectionRow>,
    pub shortfall: Shortfall,
}

impl Projection {
    #[must_use]
    pub const fn feasible(&self) -> bool {
        self.shortfall.feasible()
    }
}

/// A stored plan with today's phase and projection.
#[derive(Clone, Debug, PartialEq)]
pub struct ExamStatus {
    pub plan: ExamPlan,
    pub phase: ExamPhase,
    pub projection: Projection,
}

#[cfg(test)]
mod tests {
    use super::{ExamPhase, ExamPlan, ExamPlanRejection};

    fn plan(date: i64) -> ExamPlan {
        ExamPlan {
            deck: 1,
            date,
            ..ExamPlan::default()
        }
    }

    #[test]
    fn defaults_use_a_three_day_buffer() {
        let plan = ExamPlan::default();
        assert_eq!(plan.buffer_days, 3);
        assert_eq!(plan.review_cap, 200);
    }

    #[test]
    fn rejection_covers_date_buffer_and_cap() {
        let today = 20_000;
        assert_eq!(
            plan(today).rejection(today),
            Some(ExamPlanRejection::DateNotInFuture)
        );
        assert_eq!(
            ExamPlan {
                date: today + 10,
                buffer_days: 15,
                ..ExamPlan::default()
            }
            .rejection(today),
            Some(ExamPlanRejection::BufferOutOfRange)
        );
        assert_eq!(
            ExamPlan {
                date: today + 10,
                review_cap: 0,
                ..ExamPlan::default()
            }
            .rejection(today),
            Some(ExamPlanRejection::ReviewCapOutOfRange)
        );
        assert_eq!(plan(today + 10).rejection(today), None);
    }

    #[test]
    fn phases_walk_from_learn_to_done() {
        let exam = plan(20_010);
        assert_eq!(exam.phase(19_990), ExamPhase::Learn { days: 17 });
        assert_eq!(exam.phase(20_007), ExamPhase::Consolidate { days: 3 });
        assert_eq!(exam.phase(20_009), ExamPhase::Consolidate { days: 1 });
        assert_eq!(exam.phase(20_010), ExamPhase::ExamDay);
        assert_eq!(exam.phase(20_011), ExamPhase::Aftermath { days_since: 1 });
        assert_eq!(exam.phase(20_017), ExamPhase::Aftermath { days_since: 7 });
        assert_eq!(exam.phase(20_018), ExamPhase::Done);
        assert!(exam.is_live(20_017));
        assert!(!exam.is_live(20_018));
    }
}
