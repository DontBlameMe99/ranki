//! Plans live in collection config, never deck JSON: Anki's deck protobuf drops
//! unknown fields when it saves.

use serde::{Deserialize, Serialize};

use crate::Id;

pub const EXAM_PLANS_KEY: &str = "ranki.exam_plans";

pub const MAX_NEW_PER_DAY: u32 = 60;

pub const AFTERMATH_NEW_LIMIT: u32 = 5;

pub const AFTERMATH_DAYS: i64 = 7;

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

    #[must_use]
    pub fn is_live(&self, today: i64) -> bool {
        !matches!(self.phase(today), ExamPhase::Done)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExamPlanRejection {
    DateNotInFuture,
    BufferOutOfRange,
    ReviewCapOutOfRange,
}

impl ExamPlanRejection {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::DateNotInFuture => "Exam date must be in the future",
            Self::BufferOutOfRange => "Buffer must be from 0 to 14 days",
            Self::ReviewCapOutOfRange => "Review cap must be from 1 to 999",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExamPhase {
    Learn { days: i64 },
    Consolidate { days: i64 },
    ExamDay,
    Aftermath { days_since: i64 },
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExamDeckState {
    pub unseen: u32,
    pub due: u32,
    pub manual_new_limit: Option<u32>,
    pub preset_new_limit: u32,
    pub introduced_today: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectionRow {
    pub day: i64,
    pub introduced: u32,
    pub reviews: u32,
    pub peak: u32,
    pub coverage: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortfall {
    pub cards: u32,
    pub peak_over: u32,
}

impl Shortfall {
    #[must_use]
    pub const fn feasible(&self) -> bool {
        self.cards == 0 && self.peak_over == 0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Projection {
    pub days_left: i64,
    pub unseen: u32,
    pub pace: u32,
    pub applied: u32,
    pub behind: bool,
    pub peak: u32,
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

#[derive(Clone, Debug, PartialEq)]
pub struct ExamStatus {
    pub plan: ExamPlan,
    pub phase: ExamPhase,
    pub projection: Projection,
}
