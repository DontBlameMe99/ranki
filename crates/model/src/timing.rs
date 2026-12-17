#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub now: i64,
    pub days_elapsed: u32,
    pub next_day_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulerClock {
    rollover_hour: Option<u8>,
    creation_offset_minutes_west: Option<i32>,
    current_offset_minutes_west: i32,
}

impl SchedulerClock {
    #[must_use]
    pub const fn v1() -> Self {
        Self {
            rollover_hour: None,
            creation_offset_minutes_west: None,
            current_offset_minutes_west: 0,
        }
    }

    #[must_use]
    pub const fn from_offsets(
        creation_offset_minutes_west: Option<i32>,
        current_offset_minutes_west: i32,
        rollover_hour: Option<u8>,
    ) -> Self {
        let clamped = match rollover_hour {
            Some(hour) => Some(if hour > 23 { 23 } else { hour }),
            None => None,
        };
        Self {
            rollover_hour: clamped,
            creation_offset_minutes_west,
            current_offset_minutes_west,
        }
    }

    fn timing(self, now: i64, collection_created: i64) -> Timing {
        let Some(hour) = self.rollover_hour else {
            return Timing::v1(now, collection_created);
        };
        let offset = offset_secs(self.current_offset_minutes_west);
        let now_local = now.saturating_sub(offset);
        let now_day = now_local.div_euclid(SECONDS_PER_DAY);
        let rollover_secs = i64::from(hour).saturating_mul(3_600);
        let today_rollover = now_day
            .saturating_mul(SECONDS_PER_DAY)
            .saturating_add(rollover_secs)
            .saturating_add(offset);
        let next_day_at = if today_rollover <= now {
            today_rollover.saturating_add(SECONDS_PER_DAY)
        } else {
            today_rollover
        };
        let rolled_over = now_local
            .saturating_sub(now_day.saturating_mul(SECONDS_PER_DAY))
            >= rollover_secs;
        let days = self.creation_offset_minutes_west.map_or_else(
            || {
                let created_day = now_local
                    .saturating_sub(now.saturating_sub(collection_created))
                    .div_euclid(SECONDS_PER_DAY);
                let created_rollover = created_day
                    .saturating_mul(SECONDS_PER_DAY)
                    .saturating_add(rollover_secs)
                    .saturating_add(offset);
                now.saturating_sub(created_rollover)
                    .max(0)
                    .div_euclid(SECONDS_PER_DAY)
            },
            |creation_minutes| {
                let created_local = collection_created
                    .saturating_sub(offset_secs(creation_minutes));
                let created_day = created_local.div_euclid(SECONDS_PER_DAY);
                now_day
                    .saturating_sub(created_day)
                    .saturating_sub(i64::from(!rolled_over))
            },
        );
        Timing {
            now,
            days_elapsed: u32::try_from(days.max(0)).unwrap_or(u32::MAX),
            next_day_at,
        }
    }
}

impl Timing {
    #[must_use]
    pub fn new(
        now: i64,
        collection_created: i64,
        clock: SchedulerClock,
    ) -> Self {
        clock.timing(now, collection_created)
    }

    #[must_use]
    pub fn v1(now: i64, collection_created: i64) -> Self {
        let days = now
            .saturating_sub(collection_created)
            .max(0)
            .div_euclid(SECONDS_PER_DAY);
        Self {
            now,
            days_elapsed: u32::try_from(days).unwrap_or(u32::MAX),
            next_day_at: collection_created.saturating_add(
                days.saturating_add(1).saturating_mul(SECONDS_PER_DAY),
            ),
        }
    }

    #[must_use]
    pub fn secs_until_rollover(&self) -> u32 {
        let left = self.next_day_at.saturating_sub(self.now).max(0);
        u32::try_from(left).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn elapsed_days_since(&self, timestamp: i64) -> u32 {
        let elapsed = self.next_day_at.saturating_sub(timestamp).max(0);
        u32::try_from(elapsed.div_euclid(SECONDS_PER_DAY)).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn due_from_days(&self, interval: i32) -> i64 {
        i64::from(self.days_elapsed)
            .saturating_add(i64::from(interval))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
    }

    #[must_use]
    pub const fn is_unix_due(due: i64) -> bool {
        due > 1_000_000_000
    }
}

const SECONDS_PER_DAY: i64 = 86_400;

fn offset_secs(minutes_west: i32) -> i64 {
    i64::from(minutes_west.clamp(-1_380, 1_380)).saturating_mul(60)
}
