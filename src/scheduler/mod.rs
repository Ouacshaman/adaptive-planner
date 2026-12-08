//! The scheduling brain.
//!
//! Nothing in this module reads the clock or the database. Callers pass the
//! tasks, the open hours, and "now". That keeps the rules easy to test and
//! easy to explain:
//!
//! 1. Earlier deadlines go first. Overdue work is just a deadline in the past.
//! 2. Equal deadlines are broken by priority (5 is urgent), then by fewer skips.
//! 3. A task waits until the tasks it depends on have been placed.
//! 4. Work is cut into sessions that fit the open hours, with a short gap after
//!    each session. Repeating chores stay on their own day. One-off work that
//!    does not fit rolls forward.
//! 5. Skipping does not delete the task. It pushes the earliest start forward
//!    and, after a few skips, flags it so it stops winning ties.

mod engine;
mod expand;
mod learn;
mod slots;

pub use engine::{schedule, ScheduleRequest, Unscheduled};
pub use expand::{expand_tasks, missed_occurrence_dates};
pub use learn::learn_duration;
pub use slots::{build_slots, subtract_occupied, BlockKind, CalendarBlock, WeeklyWindow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineConfig {
    pub buffer_minutes: i32,
    pub max_session_minutes: i32,
    pub skip_flag_threshold: i32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            buffer_minutes: 10,
            max_session_minutes: 90,
            skip_flag_threshold: 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskReason {
    InsufficientTime,
    ScheduledAfterDeadline,
    RepeatedlySkipped,
    BlockedByDependency,
    Unscheduled,
}

impl RiskReason {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskReason::InsufficientTime => "insufficient_time",
            RiskReason::ScheduledAfterDeadline => "scheduled_after_deadline",
            RiskReason::RepeatedlySkipped => "repeatedly_skipped",
            RiskReason::BlockedByDependency => "blocked_by_dependency",
            RiskReason::Unscheduled => "unscheduled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "insufficient_time" => RiskReason::InsufficientTime,
            "scheduled_after_deadline" => RiskReason::ScheduledAfterDeadline,
            "repeatedly_skipped" => RiskReason::RepeatedlySkipped,
            "blocked_by_dependency" => RiskReason::BlockedByDependency,
            "unscheduled" => RiskReason::Unscheduled,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Risk {
    pub task_id: uuid::Uuid,
    pub occurrence_date: Option<chrono::NaiveDate>,
    pub title: String,
    pub reason: RiskReason,
    pub detail: String,
}
