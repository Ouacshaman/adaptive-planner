use askama::Template;
use chrono::NaiveDateTime;
use uuid::Uuid;

use crate::models::{priority_label, HistoryEntry, Task, TimeBlock, Window};
use crate::planner::{OverdueItem, Plan, PlanBlock};
use crate::scheduler::Unscheduled;
use crate::time::{
    format_clock_minutes, format_date, format_hhmm_dt, format_span, pretty_date, pretty_generated,
};

#[derive(Template)]
#[template(path = "layout.html")]
struct Layout {
    title: String,
    active: String,
    date_label: String,
    body: String,
}

#[derive(Template)]
#[template(path = "today.html")]
struct TodayPage {
    heading: String,
    generated_label: String,
    error: String,
    notice: String,
    attention: Vec<Attention>,
    rows: Vec<Row>,
    unscheduled: Vec<Line>,
    choices: Vec<Choice>,
}

#[derive(Template)]
#[template(path = "upcoming.html")]
struct UpcomingPage {
    title: String,
    lede: String,
    other_href: String,
    other_label: String,
    horizon: String,
    return_to: String,
    generated_label: String,
    error: String,
    notice: String,
    days: Vec<WeekDay>,
    unscheduled: Vec<Line>,
}

#[derive(Template)]
#[template(path = "tasks.html")]
struct TasksPage {
    error: String,
    notice: String,
    filter_source: String,
    filter_tag: String,
    filter_query: String,
    add_choices: Vec<Choice>,
    tasks: Vec<TaskCard>,
}

#[derive(Template)]
#[template(path = "completed.html")]
struct CompletedPage {
    entries: Vec<DoneCard>,
}

#[derive(Template)]
#[template(path = "hours.html")]
struct HoursPage {
    error: String,
    notice: String,
    windows: Vec<HourRow>,
    blocks: Vec<BlockCard>,
    buffer: i32,
    max_session: i32,
    skip_flag: i32,
}

#[derive(Template)]
#[template(path = "missing.html")]
struct MissingPage;

struct Attention {
    tone: String,
    title: String,
    detail: String,
    task_id: String,
    return_to: String,
}

struct Row {
    kind: String,
    past: bool,
    start: String,
    end: String,
    minutes_label: String,
    title: String,
    priority: i32,
    meta: String,
    notes: String,
    has_notes: bool,
    tags: Vec<String>,
    has_tags: bool,
    task_id: String,
    occurrence_date: String,
    flagged: bool,
    return_to: String,
}

struct Line {
    title: String,
    detail: String,
}

struct Choice {
    id: String,
    title: String,
    selected: bool,
}

struct WeekDay {
    heading: String,
    is_today: bool,
    rows: Vec<Row>,
}

struct TaskCard {
    id: String,
    title: String,
    notes: String,
    priority: i32,
    estimate_minutes: i32,
    deadline_value: String,
    recurrence: String,
    interval: i32,
    source: String,
    tags: String,
    meta: String,
    depends_label: String,
    flagged: bool,
    skip_count: i32,
    choices: Vec<Choice>,
}

struct DoneCard {
    title: String,
    detail: String,
    when: String,
    source: String,
}

struct HourRow {
    id: String,
    weekday: u8,
    start: String,
    end: String,
    label: String,
}

struct BlockCard {
    id: String,
    label: String,
    kind: String,
    when: String,
}

pub fn render_page(active: &str, now: NaiveDateTime, body: &str) -> Result<String, askama::Error> {
    Layout {
        title: match active {
            "upcoming" => "Upcoming",
            "tasks" => "Tasks",
            "completed" => "Completed",
            "hours" => "Hours",
            _ => "Today",
        }
        .to_string(),
        active: active.to_string(),
        date_label: pretty_date(now.date()),
        body: body.to_string(),
    }
    .render()
}

pub fn render_today(
    plan: &Plan,
    overdue: &[OverdueItem],
    open_tasks: &[Task],
    now: NaiveDateTime,
    error: &str,
    notice: &str,
) -> Result<String, askama::Error> {
    let today = now.date();
    let day = plan.days.iter().find(|day| day.date == today);
    let rows = match day {
        Some(day) => timeline(&day.blocks, &day.gaps, now, "today"),
        None => Vec::new(),
    };
    let mut attention = Vec::new();
    for item in overdue {
        let detail = if item.missed_dates.is_empty() {
            match item.task.deadline {
                Some(deadline) => format!("Due {}", pretty_date(deadline.date())),
                None => "Overdue".to_string(),
            }
        } else {
            format!(
                "Missed {}",
                item.missed_dates
                    .iter()
                    .map(|date| pretty_date(*date))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        attention.push(Attention {
            tone: "overdue".into(),
            title: item.task.title.clone(),
            detail,
            task_id: item.task.id.to_string(),
            return_to: "today".into(),
        });
    }
    for risk in &plan.risks {
        if attention
            .iter()
            .any(|item| item.task_id == risk.task_id.to_string() && item.tone == "overdue")
            && risk.reason.as_str() == "scheduled_after_deadline"
        {
            continue;
        }
        attention.push(Attention {
            tone: "risk".into(),
            title: risk.title.clone(),
            detail: risk.detail.clone(),
            task_id: risk.task_id.to_string(),
            return_to: "today".into(),
        });
    }
    TodayPage {
        heading: pretty_date(today),
        generated_label: pretty_generated(plan.generated_at),
        error: error.to_string(),
        notice: notice.to_string(),
        attention,
        rows,
        unscheduled: lines(&plan.unscheduled),
        choices: choices(open_tasks, &[], None),
    }
    .render()
}

pub fn render_upcoming(
    plan: &Plan,
    now: NaiveDateTime,
    next_week: bool,
    error: &str,
    notice: &str,
) -> Result<String, askama::Error> {
    let today = now.date();
    let days = plan
        .days
        .iter()
        .map(|day| WeekDay {
            heading: pretty_date(day.date),
            is_today: day.date == today,
            rows: timeline(&day.blocks, &day.gaps, now, "upcoming"),
        })
        .collect();
    UpcomingPage {
        title: if next_week { "Next week" } else { "Upcoming" }.into(),
        lede: if next_week {
            "Next Monday through Sunday. Today stays in the stored plan.".into()
        } else {
            "The rest of this week, fitted around your hours.".into()
        },
        other_href: if next_week {
            "/upcoming"
        } else {
            "/upcoming?next=1"
        }
        .into(),
        other_label: if next_week { "This week" } else { "Next week" }.into(),
        horizon: if next_week { "next" } else { "week" }.into(),
        return_to: if next_week {
            "upcoming-next"
        } else {
            "upcoming"
        }
        .into(),
        generated_label: pretty_generated(plan.generated_at),
        error: error.to_string(),
        notice: notice.to_string(),
        days,
        unscheduled: lines(&plan.unscheduled),
    }
    .render()
}

pub fn render_tasks(
    tasks: &[Task],
    all_open: &[Task],
    filter_source: &str,
    filter_tag: &str,
    filter_query: &str,
    error: &str,
    notice: &str,
) -> Result<String, askama::Error> {
    let cards = tasks
        .iter()
        .map(|task| TaskCard {
            id: task.id.to_string(),
            title: task.title.clone(),
            notes: task.notes.clone(),
            priority: task.priority,
            estimate_minutes: task.estimate_minutes,
            deadline_value: task
                .deadline
                .map(|d| format_date(d.date()))
                .unwrap_or_default(),
            recurrence: task.recurrence.as_str().to_string(),
            interval: task.recurrence_interval,
            source: task.source.clone(),
            tags: task.tags.join(", "),
            meta: task_meta(task),
            depends_label: depends_label(task, all_open),
            flagged: task.flagged,
            skip_count: task.skip_count,
            choices: choices(all_open, &task.depends_on, Some(task.id)),
        })
        .collect();
    TasksPage {
        error: error.to_string(),
        notice: notice.to_string(),
        filter_source: filter_source.to_string(),
        filter_tag: filter_tag.to_string(),
        filter_query: filter_query.to_string(),
        add_choices: choices(all_open, &[], None),
        tasks: cards,
    }
    .render()
}

pub fn render_completed(entries: &[HistoryEntry]) -> Result<String, askama::Error> {
    let entries = entries
        .iter()
        .filter(|entry| entry.action == "completed")
        .map(|entry| {
            let actual = match (entry.actual_minutes, entry.estimate_minutes) {
                (Some(actual), Some(estimate)) if actual != estimate => {
                    format!("took {actual}m, estimate was {estimate}m")
                }
                (Some(actual), _) => format!("took {actual}m"),
                _ => "completed".to_string(),
            };
            DoneCard {
                title: entry.title.clone(),
                detail: actual,
                when: pretty_generated(entry.at),
                source: entry.source.clone(),
            }
        })
        .collect();
    CompletedPage { entries }.render()
}

pub fn render_hours(
    windows: &[Window],
    blocks: &[TimeBlock],
    buffer: i32,
    max_session: i32,
    skip_flag: i32,
    error: &str,
    notice: &str,
) -> Result<String, askama::Error> {
    HoursPage {
        error: error.to_string(),
        notice: notice.to_string(),
        windows: windows
            .iter()
            .map(|window| HourRow {
                id: window.id.to_string(),
                weekday: window.weekday,
                start: format_clock_minutes(window.start_minute),
                end: format_clock_minutes(window.end_minute),
                label: window.label.clone(),
            })
            .collect(),
        blocks: blocks
            .iter()
            .map(|block| BlockCard {
                id: block.id.to_string(),
                label: if block.label.is_empty() {
                    "Untitled block".into()
                } else {
                    block.label.clone()
                },
                kind: block.kind.as_str().to_string(),
                when: format!(
                    "{} {} – {} {}",
                    pretty_date(block.starts_at.date()),
                    format_hhmm_dt(block.starts_at),
                    pretty_date(block.ends_at.date()),
                    format_hhmm_dt(block.ends_at)
                ),
            })
            .collect(),
        buffer,
        max_session,
        skip_flag,
    }
    .render()
}

pub fn render_missing() -> Result<String, askama::Error> {
    MissingPage.render()
}

fn timeline(
    blocks: &[PlanBlock],
    gaps: &[crate::planner::Gap],
    now: NaiveDateTime,
    return_to: &str,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for block in blocks {
        rows.push(Row {
            kind: "block".into(),
            past: block.end <= now,
            start: format_hhmm_dt(block.start),
            end: format_hhmm_dt(block.end),
            minutes_label: format_span(block.minutes),
            title: block.title.clone(),
            priority: block.priority,
            meta: format!(
                "{} · {} · {}",
                format_span(block.minutes),
                priority_label(block.priority),
                block.source
            ),
            notes: block.notes.clone(),
            has_notes: !block.notes.is_empty(),
            has_tags: !block.tags.is_empty(),
            tags: block.tags.clone(),
            task_id: block.task_id.to_string(),
            occurrence_date: block.occurrence_date.map(format_date).unwrap_or_default(),
            flagged: block.flagged,
            return_to: return_to.into(),
        });
    }
    for gap in gaps {
        rows.push(Row {
            kind: "gap".into(),
            past: false,
            start: format_hhmm_dt(gap.start),
            end: format_hhmm_dt(gap.end),
            minutes_label: format_span((gap.end - gap.start).num_minutes() as i32),
            title: String::new(),
            priority: 0,
            meta: String::new(),
            notes: String::new(),
            has_notes: false,
            has_tags: false,
            tags: Vec::new(),
            task_id: String::new(),
            occurrence_date: String::new(),
            flagged: false,
            return_to: return_to.into(),
        });
    }
    rows.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then(left.kind.cmp(&right.kind))
    });
    rows
}

fn lines(items: &[Unscheduled]) -> Vec<Line> {
    items
        .iter()
        .map(|item| Line {
            title: item.title.clone(),
            detail: format!(
                "{} still open ({})",
                format_span(item.remaining_minutes),
                item.reason.as_str().replace('_', " ")
            ),
        })
        .collect()
}

fn choices(tasks: &[Task], selected: &[Uuid], except: Option<Uuid>) -> Vec<Choice> {
    tasks
        .iter()
        .filter(|task| except != Some(task.id))
        .filter(|task| task.recurrence == crate::models::Recurrence::None)
        .map(|task| Choice {
            id: task.id.to_string(),
            title: task.title.clone(),
            selected: selected.contains(&task.id),
        })
        .collect()
}

fn depends_label(task: &Task, tasks: &[Task]) -> String {
    task.depends_on
        .iter()
        .map(|id| {
            tasks
                .iter()
                .find(|other| other.id == *id)
                .map(|other| other.title.as_str())
                .unwrap_or("another task")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn task_meta(task: &Task) -> String {
    let estimate = if task.estimate_minutes == task.initial_estimate_minutes {
        format!("{}m", task.estimate_minutes)
    } else {
        format!(
            "{}m, was {}m",
            task.estimate_minutes, task.initial_estimate_minutes
        )
    };
    let due = task
        .deadline
        .map(|deadline| format!(" · due {}", pretty_date(deadline.date())))
        .unwrap_or_default();
    let repeat = if task.recurrence == crate::models::Recurrence::None {
        String::new()
    } else {
        format!(" · {}", task.recurrence.as_str())
    };
    format!(
        "{estimate} · {} · {}{due}{repeat}",
        priority_label(task.priority),
        task.source
    )
}

pub fn notice_text(code: &str) -> &'static str {
    match code {
        "saved" => "Saved.",
        "skipped" => "Skipped. The plan moved the task to the next open time.",
        "done" => "Marked done.",
        "snoozed" => "Snoozed.",
        "deleted" => "Deleted.",
        "rebuilt" => "Plan rebuilt.",
        _ => "",
    }
}
