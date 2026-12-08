use std::path::PathBuf;

use chrono::{NaiveDate, NaiveDateTime};
use uuid::Uuid;

use crate::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Open,
    Completed,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Open => "open",
            TaskStatus::Completed => "completed",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "open" => Ok(TaskStatus::Open),
            "completed" => Ok(TaskStatus::Completed),
            _ => Err(Error::Invalid("status must be open or completed".into())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recurrence {
    None,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
}

impl Recurrence {
    pub fn as_str(self) -> &'static str {
        match self {
            Recurrence::None => "none",
            Recurrence::Daily => "daily",
            Recurrence::Weekdays => "weekdays",
            Recurrence::Weekly => "weekly",
            Recurrence::Monthly => "monthly",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "once" => Ok(Recurrence::None),
            "daily" | "day" => Ok(Recurrence::Daily),
            "weekdays" | "weekday" => Ok(Recurrence::Weekdays),
            "weekly" | "week" => Ok(Recurrence::Weekly),
            "monthly" | "month" => Ok(Recurrence::Monthly),
            _ => Err(Error::Invalid(
                "recurrence must be none, daily, weekdays, weekly, or monthly".into(),
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Blocked,
    Available,
}

impl BlockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BlockKind::Blocked => "blocked",
            BlockKind::Available => "available",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value.trim().to_ascii_lowercase().as_str() {
            "blocked" | "block" | "busy" => Ok(BlockKind::Blocked),
            "available" | "free" | "open" => Ok(BlockKind::Available),
            _ => Err(Error::Invalid(
                "block kind must be blocked or available".into(),
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Task {
    pub id: Uuid,
    pub title: String,
    pub notes: String,
    pub priority: i32,
    pub deadline: Option<NaiveDateTime>,
    pub estimate_minutes: i32,
    pub initial_estimate_minutes: i32,
    pub status: TaskStatus,
    pub recurrence: Recurrence,
    pub recurrence_interval: i32,
    pub anchor_date: NaiveDate,
    pub source: String,
    pub tags: Vec<String>,
    pub depends_on: Vec<Uuid>,
    pub snooze_until: Option<NaiveDateTime>,
    pub defer_until: Option<NaiveDateTime>,
    pub skip_count: i32,
    pub flagged: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub completed_at: Option<NaiveDateTime>,
}

#[derive(Clone, Debug)]
pub struct NewTask {
    pub title: String,
    pub notes: String,
    pub priority: i32,
    pub deadline: Option<NaiveDateTime>,
    pub estimate_minutes: i32,
    pub recurrence: Recurrence,
    pub recurrence_interval: i32,
    pub anchor_date: Option<NaiveDate>,
    pub source: String,
    pub tags: Vec<String>,
    pub depends_on: Vec<Uuid>,
}

#[derive(Clone, Copy, Debug)]
pub enum Field<T> {
    Keep,
    Set(T),
}

#[derive(Clone, Copy, Debug)]
pub enum DatePatch {
    Keep,
    Clear,
    Set(NaiveDateTime),
}

#[derive(Clone, Debug)]
pub struct TaskPatch {
    pub title: Field<String>,
    pub notes: Field<String>,
    pub priority: Field<i32>,
    pub deadline: DatePatch,
    pub estimate_minutes: Field<i32>,
    pub recurrence: Field<Recurrence>,
    pub recurrence_interval: Field<i32>,
    pub anchor_date: Field<NaiveDate>,
    pub source: Field<String>,
    pub tags: Field<Vec<String>>,
    pub depends_on: Field<Vec<Uuid>>,
    pub clear_flag: bool,
}

impl Default for TaskPatch {
    fn default() -> Self {
        Self {
            title: Field::Keep,
            notes: Field::Keep,
            priority: Field::Keep,
            deadline: DatePatch::Keep,
            estimate_minutes: Field::Keep,
            recurrence: Field::Keep,
            recurrence_interval: Field::Keep,
            anchor_date: Field::Keep,
            source: Field::Keep,
            tags: Field::Keep,
            depends_on: Field::Keep,
            clear_flag: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TaskFilter {
    pub status: Option<String>,
    pub source: Option<String>,
    pub tag: Option<String>,
    pub query: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub id: Uuid,
    pub weekday: u8,
    pub start_minute: u16,
    pub end_minute: u16,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct NewWindow {
    pub weekday: u8,
    pub start_minute: u16,
    pub end_minute: u16,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct TimeBlock {
    pub id: Uuid,
    pub kind: BlockKind,
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
    pub label: String,
    pub created_at: NaiveDateTime,
}

#[derive(Clone, Debug)]
pub struct NewTimeBlock {
    pub kind: BlockKind,
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub buffer_minutes: i32,
    pub max_session_minutes: i32,
    pub skip_flag_threshold: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            buffer_minutes: 10,
            max_session_minutes: 90,
            skip_flag_threshold: 3,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SettingsPatch {
    pub buffer_minutes: Option<i32>,
    pub max_session_minutes: Option<i32>,
    pub skip_flag_threshold: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub id: Uuid,
    pub task_id: Uuid,
    pub title: String,
    pub occurrence_date: Option<NaiveDate>,
    pub action: String,
    pub estimate_minutes: Option<i32>,
    pub actual_minutes: Option<i32>,
    pub note: String,
    pub at: NaiveDateTime,
    pub source: String,
    pub priority: i32,
}

pub fn default_db_path() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            let mut path = PathBuf::from(home);
            path.push(".local/share/adaptive-planner/planner.db");
            return path;
        }
    }
    PathBuf::from("planner.db")
}

pub fn priority_label(priority: i32) -> &'static str {
    match priority {
        1 => "Lowest",
        2 => "Low",
        3 => "Medium",
        4 => "High",
        5 => "Urgent",
        _ => "Medium",
    }
}

pub fn normalize_source(value: &str) -> Result<String, Error> {
    let source = value.trim().to_ascii_lowercase();
    if source.is_empty() {
        return Ok("steven".to_string());
    }
    if source.len() > 40
        || !source
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(Error::Invalid(
            "source must be 1–40 characters: letters, numbers, '-' or '_'".into(),
        ));
    }
    Ok(source)
}

pub fn normalize_tags(values: &[String]) -> Result<Vec<String>, Error> {
    let mut tags = Vec::new();
    for raw in values {
        for part in raw.split(',') {
            let tag = part.trim().to_ascii_lowercase().replace(' ', "-");
            if tag.is_empty() {
                continue;
            }
            if tag.len() > 40
                || !tag
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err(Error::Invalid(format!(
                    "tag '{part}' must be 1–40 letters, numbers, '-' or '_'"
                )));
            }
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    if tags.len() > 20 {
        return Err(Error::Invalid("a task can have at most 20 tags".into()));
    }
    Ok(tags)
}

pub fn clean_title(value: &str) -> Result<String, Error> {
    let title = value.trim();
    if title.is_empty() {
        return Err(Error::Invalid("title is required".into()));
    }
    if title.chars().count() > 200 {
        return Err(Error::Invalid(
            "title must be 200 characters or fewer".into(),
        ));
    }
    Ok(title.to_string())
}

pub fn clean_notes(value: &str) -> Result<String, Error> {
    if value.chars().count() > 4000 {
        return Err(Error::Invalid(
            "notes must be 4000 characters or fewer".into(),
        ));
    }
    Ok(value.trim().to_string())
}

pub fn clean_priority(priority: i32) -> Result<i32, Error> {
    if !(1..=5).contains(&priority) {
        return Err(Error::Invalid(
            "priority must be from 1 (lowest) to 5 (urgent)".into(),
        ));
    }
    Ok(priority)
}

pub fn clean_minutes(minutes: i32, what: &str) -> Result<i32, Error> {
    if !(1..=1440).contains(&minutes) {
        return Err(Error::Invalid(format!(
            "{what} must be between 1 and 1440 minutes"
        )));
    }
    Ok(minutes)
}

pub fn clean_interval(interval: i32) -> Result<i32, Error> {
    if !(1..=366).contains(&interval) {
        return Err(Error::Invalid("interval must be between 1 and 366".into()));
    }
    Ok(interval)
}

pub fn clean_label(value: &str) -> Result<String, Error> {
    if value.chars().count() > 120 {
        return Err(Error::Invalid(
            "label must be 120 characters or fewer".into(),
        ));
    }
    Ok(value.trim().to_string())
}

pub fn dedup_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut out = Vec::new();
    for id in ids {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}
