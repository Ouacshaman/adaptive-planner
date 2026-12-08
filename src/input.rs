use chrono::{NaiveDate, NaiveDateTime};
use uuid::Uuid;

use crate::error::Error;
use crate::models::{BlockKind, NewTask, NewTimeBlock, NewWindow, Recurrence};
use crate::time::{parse_clock_minutes, parse_date, parse_datetime};

pub struct RawTask {
    pub title: String,
    pub notes: String,
    pub priority: i32,
    pub estimate_minutes: i32,
    pub deadline: Option<String>,
    pub recurrence: String,
    pub recurrence_interval: i32,
    pub anchor_date: Option<String>,
    pub source: String,
    pub tags: Vec<String>,
    pub depends_on: Vec<String>,
}

pub fn new_task(raw: RawTask) -> Result<NewTask, Error> {
    let recurrence = if raw.recurrence.trim().is_empty() {
        "none"
    } else {
        raw.recurrence.as_str()
    };
    Ok(NewTask {
        title: raw.title,
        notes: raw.notes,
        priority: raw.priority,
        deadline: optional_datetime(raw.deadline)?,
        estimate_minutes: raw.estimate_minutes,
        recurrence: Recurrence::parse(recurrence)?,
        recurrence_interval: raw.recurrence_interval,
        anchor_date: optional_date(raw.anchor_date)?,
        source: raw.source,
        tags: raw.tags,
        depends_on: parse_ids(&raw.depends_on)?,
    })
}

pub fn optional_datetime(value: Option<String>) -> Result<Option<NaiveDateTime>, Error> {
    match value {
        Some(text) if !text.trim().is_empty() => Ok(Some(parse_datetime(&text)?)),
        _ => Ok(None),
    }
}

pub fn optional_date(value: Option<String>) -> Result<Option<NaiveDate>, Error> {
    match value {
        Some(text) if !text.trim().is_empty() => Ok(Some(parse_date(&text)?)),
        _ => Ok(None),
    }
}

pub fn parse_ids(values: &[String]) -> Result<Vec<Uuid>, Error> {
    values
        .iter()
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            Uuid::parse_str(value.trim())
                .map_err(|_| Error::Invalid(format!("'{value}' is not a task id")))
        })
        .collect()
}

pub fn window_from_clocks(
    weekday: u8,
    start: &str,
    end: &str,
    label: &str,
) -> Result<NewWindow, Error> {
    Ok(NewWindow {
        weekday,
        start_minute: parse_clock_minutes(start)?,
        end_minute: parse_clock_minutes(end)?,
        label: label.to_string(),
    })
}

pub fn time_block(kind: &str, start: &str, end: &str, label: &str) -> Result<NewTimeBlock, Error> {
    Ok(NewTimeBlock {
        kind: BlockKind::parse(kind)?,
        starts_at: parse_datetime(start)?,
        ends_at: parse_datetime(end)?,
        label: label.to_string(),
    })
}
