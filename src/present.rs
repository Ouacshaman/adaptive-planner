use serde::Serialize;

use crate::models::{priority_label, HistoryEntry, Settings, Task, TimeBlock, Window};
use crate::planner::{ActionResult, Completion, Gap, OverdueItem, Plan, PlanBlock};
use crate::scheduler::{Risk, Unscheduled};
use crate::time::{format_clock_minutes, format_date, format_dt};

#[derive(Serialize)]
pub struct TaskOut {
    pub id: String,
    pub title: String,
    pub notes: String,
    pub priority: i32,
    pub priority_label: &'static str,
    pub deadline: Option<String>,
    pub estimate_minutes: i32,
    pub initial_estimate_minutes: i32,
    pub status: &'static str,
    pub recurrence: &'static str,
    pub recurrence_interval: i32,
    pub anchor_date: String,
    pub source: String,
    pub tags: Vec<String>,
    pub depends_on: Vec<String>,
    pub snooze_until: Option<String>,
    pub defer_until: Option<String>,
    pub skip_count: i32,
    pub flagged: bool,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
}

#[derive(Serialize)]
pub struct PlanOut {
    pub start: String,
    pub end: String,
    pub generated_at: String,
    pub days: Vec<DayOut>,
    pub risks: Vec<RiskOut>,
    pub unscheduled: Vec<UnscheduledOut>,
}

#[derive(Serialize)]
pub struct DayOut {
    pub date: String,
    pub blocks: Vec<BlockOut>,
    pub gaps: Vec<GapOut>,
}

#[derive(Serialize)]
pub struct BlockOut {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub minutes: i32,
    pub priority: i32,
    pub source: String,
    pub tags: Vec<String>,
    pub occurrence_date: Option<String>,
}

#[derive(Serialize)]
pub struct GapOut {
    pub starts_at: String,
    pub ends_at: String,
    pub minutes: i32,
}

#[derive(Serialize)]
pub struct RiskOut {
    pub task_id: String,
    pub title: String,
    pub occurrence_date: Option<String>,
    pub reason: &'static str,
    pub detail: String,
}

#[derive(Serialize)]
pub struct UnscheduledOut {
    pub task_id: String,
    pub title: String,
    pub occurrence_date: Option<String>,
    pub remaining_minutes: i32,
    pub reason: &'static str,
}

#[derive(Serialize)]
pub struct OverdueOut {
    pub task: TaskOut,
    pub missed_dates: Vec<String>,
}

#[derive(Serialize)]
pub struct NextBlockOut {
    pub starts_at: String,
    pub ends_at: String,
    pub minutes: i32,
}

#[derive(Serialize)]
pub struct CompletionOut {
    pub task: TaskOut,
    pub previous_estimate_minutes: i32,
    pub estimate_minutes: i32,
    pub next_block: Option<NextBlockOut>,
}

#[derive(Serialize)]
pub struct ActionOut {
    pub task: TaskOut,
    pub next_block: Option<NextBlockOut>,
}

#[derive(Serialize)]
pub struct WindowOut {
    pub id: String,
    pub weekday: u8,
    pub start: String,
    pub end: String,
    pub label: String,
}

#[derive(Serialize)]
pub struct BlockRecordOut {
    pub id: String,
    pub kind: &'static str,
    pub starts_at: String,
    pub ends_at: String,
    pub label: String,
}

#[derive(Serialize)]
pub struct SettingsOut {
    pub buffer_minutes: i32,
    pub max_session_minutes: i32,
    pub skip_flag_threshold: i32,
}

#[derive(Serialize)]
pub struct HistoryOut {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub source: String,
    pub priority: i32,
    pub action: String,
    pub at: String,
    pub occurrence_date: Option<String>,
    pub estimate_minutes: Option<i32>,
    pub actual_minutes: Option<i32>,
    pub note: String,
}

pub fn task_out(task: &Task) -> TaskOut {
    TaskOut {
        id: task.id.to_string(),
        title: task.title.clone(),
        notes: task.notes.clone(),
        priority: task.priority,
        priority_label: priority_label(task.priority),
        deadline: task.deadline.map(format_dt),
        estimate_minutes: task.estimate_minutes,
        initial_estimate_minutes: task.initial_estimate_minutes,
        status: task.status.as_str(),
        recurrence: task.recurrence.as_str(),
        recurrence_interval: task.recurrence_interval,
        anchor_date: format_date(task.anchor_date),
        source: task.source.clone(),
        tags: task.tags.clone(),
        depends_on: task.depends_on.iter().map(ToString::to_string).collect(),
        snooze_until: task.snooze_until.map(format_dt),
        defer_until: task.defer_until.map(format_dt),
        skip_count: task.skip_count,
        flagged: task.flagged,
        created_at: format_dt(task.created_at),
        updated_at: format_dt(task.updated_at),
        completed_at: task.completed_at.map(format_dt),
    }
}

pub fn plan_out(plan: &Plan) -> PlanOut {
    PlanOut {
        start: format_date(plan.range_start),
        end: format_date(plan.range_end),
        generated_at: format_dt(plan.generated_at),
        days: plan.days.iter().map(day_out).collect(),
        risks: plan.risks.iter().map(risk_out).collect(),
        unscheduled: plan.unscheduled.iter().map(unscheduled_out).collect(),
    }
}

fn day_out(day: &crate::planner::PlanDay) -> DayOut {
    DayOut {
        date: format_date(day.date),
        blocks: day.blocks.iter().map(block_out).collect(),
        gaps: day.gaps.iter().map(gap_out).collect(),
    }
}

fn block_out(block: &PlanBlock) -> BlockOut {
    BlockOut {
        id: block.id.to_string(),
        task_id: block.task_id.to_string(),
        title: block.title.clone(),
        starts_at: format_dt(block.start),
        ends_at: format_dt(block.end),
        minutes: block.minutes,
        priority: block.priority,
        source: block.source.clone(),
        tags: block.tags.clone(),
        occurrence_date: block.occurrence_date.map(format_date),
    }
}

fn gap_out(gap: &Gap) -> GapOut {
    GapOut {
        starts_at: format_dt(gap.start),
        ends_at: format_dt(gap.end),
        minutes: (gap.end - gap.start).num_minutes() as i32,
    }
}

pub fn risk_out(risk: &Risk) -> RiskOut {
    RiskOut {
        task_id: risk.task_id.to_string(),
        title: risk.title.clone(),
        occurrence_date: risk.occurrence_date.map(format_date),
        reason: risk.reason.as_str(),
        detail: risk.detail.clone(),
    }
}

fn unscheduled_out(item: &Unscheduled) -> UnscheduledOut {
    UnscheduledOut {
        task_id: item.task_id.to_string(),
        title: item.title.clone(),
        occurrence_date: item.occurrence_date.map(format_date),
        remaining_minutes: item.remaining_minutes,
        reason: item.reason.as_str(),
    }
}

pub fn overdue_out(item: &OverdueItem) -> OverdueOut {
    OverdueOut {
        task: task_out(&item.task),
        missed_dates: item.missed_dates.iter().copied().map(format_date).collect(),
    }
}

pub fn completion_out(completion: &Completion) -> CompletionOut {
    CompletionOut {
        task: task_out(&completion.task),
        previous_estimate_minutes: completion.previous_estimate_minutes,
        estimate_minutes: completion.estimate_minutes,
        next_block: completion.next_block.as_ref().map(next_out),
    }
}

pub fn action_out(action: &ActionResult) -> ActionOut {
    ActionOut {
        task: task_out(&action.task),
        next_block: action.next_block.as_ref().map(next_out),
    }
}

fn next_out(block: &crate::planner::NextBlock) -> NextBlockOut {
    NextBlockOut {
        starts_at: format_dt(block.starts_at),
        ends_at: format_dt(block.ends_at),
        minutes: block.minutes,
    }
}

pub fn window_out(window: &Window) -> WindowOut {
    WindowOut {
        id: window.id.to_string(),
        weekday: window.weekday,
        start: format_clock_minutes(window.start_minute),
        end: format_clock_minutes(window.end_minute),
        label: window.label.clone(),
    }
}

pub fn time_block_out(block: &TimeBlock) -> BlockRecordOut {
    BlockRecordOut {
        id: block.id.to_string(),
        kind: block.kind.as_str(),
        starts_at: format_dt(block.starts_at),
        ends_at: format_dt(block.ends_at),
        label: block.label.clone(),
    }
}

pub fn settings_out(settings: &Settings) -> SettingsOut {
    SettingsOut {
        buffer_minutes: settings.buffer_minutes,
        max_session_minutes: settings.max_session_minutes,
        skip_flag_threshold: settings.skip_flag_threshold,
    }
}

pub fn history_out(entry: &HistoryEntry) -> HistoryOut {
    HistoryOut {
        id: entry.id.to_string(),
        task_id: entry.task_id.to_string(),
        title: entry.title.clone(),
        source: entry.source.clone(),
        priority: entry.priority,
        action: entry.action.clone(),
        at: format_dt(entry.at),
        occurrence_date: entry.occurrence_date.map(format_date),
        estimate_minutes: entry.estimate_minutes,
        actual_minutes: entry.actual_minutes,
        note: entry.note.clone(),
    }
}
