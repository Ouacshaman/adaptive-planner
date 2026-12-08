use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};

use crate::error::Error;

pub fn now_local() -> NaiveDateTime {
    let now = chrono::Local::now().naive_local();
    now.with_nanosecond(0).unwrap_or(now)
}

pub fn format_dt(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn format_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

pub fn format_hhmm_dt(dt: NaiveDateTime) -> String {
    format!("{:02}:{:02}", dt.hour(), dt.minute())
}

pub fn format_clock_minutes(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

pub fn pretty_date(date: NaiveDate) -> String {
    format!("{} {} {}", date.format("%a"), date.day(), date.format("%b"))
}

pub fn pretty_generated(dt: NaiveDateTime) -> String {
    format!(
        "{} {} {}",
        pretty_date(dt.date()),
        format_hhmm_dt(dt),
        "local"
    )
}

pub fn start_of_day(date: NaiveDate) -> NaiveDateTime {
    date.and_hms_opt(0, 0, 0).expect("midnight is a valid time")
}

pub fn end_of_day(date: NaiveDate) -> NaiveDateTime {
    date.and_hms_opt(23, 59, 0).expect("23:59 is a valid time")
}

pub fn parse_date(value: &str) -> Result<NaiveDate, Error> {
    NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .map_err(|_| Error::Invalid(format!("could not read '{value}' as YYYY-MM-DD")))
}

/// A date alone means the end of that local day (23:59), so the task can
/// still be scheduled during the day it is due.
pub fn parse_datetime(value: &str) -> Result<NaiveDateTime, Error> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::Invalid(
            "a date or time is required (YYYY-MM-DD or YYYY-MM-DDTHH:MM)".into(),
        ));
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S") {
        return Ok(dt);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M") {
        return Ok(dt);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M") {
        return Ok(dt);
    }
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Ok(end_of_day(date));
    }
    Err(Error::Invalid(format!(
        "could not read '{value}' as YYYY-MM-DD or YYYY-MM-DDTHH:MM"
    )))
}

pub fn parse_clock_minutes(value: &str) -> Result<u16, Error> {
    let value = value.trim();
    let Some((hour, minute)) = value.split_once(':') else {
        return Err(Error::Invalid("time must look like HH:MM".into()));
    };
    let hour: u16 = hour
        .parse()
        .map_err(|_| Error::Invalid("time must look like HH:MM".into()))?;
    let minute: u16 = minute
        .parse()
        .map_err(|_| Error::Invalid("time must look like HH:MM".into()))?;
    if hour == 24 && minute == 0 {
        return Ok(24 * 60);
    }
    if hour > 23 || minute > 59 {
        return Err(Error::Invalid("time must look like HH:MM".into()));
    }
    Ok(hour * 60 + minute)
}

/// Monday is 0, Sunday is 6. Matches the rows in `availability_windows`.
pub fn parse_weekday(value: &str) -> Result<u8, Error> {
    match value.trim().to_ascii_lowercase().as_str() {
        "0" | "mon" | "monday" => Ok(0),
        "1" | "tue" | "tues" | "tuesday" => Ok(1),
        "2" | "wed" | "wednesday" => Ok(2),
        "3" | "thu" | "thur" | "thurs" | "thursday" => Ok(3),
        "4" | "fri" | "friday" => Ok(4),
        "5" | "sat" | "saturday" => Ok(5),
        "6" | "sun" | "sunday" => Ok(6),
        _ => Err(Error::Invalid(
            "day must be mon..sun or 0..6, with Monday as 0".into(),
        )),
    }
}

pub fn weekday_name(weekday: u8) -> &'static str {
    match weekday {
        0 => "Monday",
        1 => "Tuesday",
        2 => "Wednesday",
        3 => "Thursday",
        4 => "Friday",
        5 => "Saturday",
        _ => "Sunday",
    }
}

pub fn iso_week_monday(date: NaiveDate) -> NaiveDate {
    let back = date.weekday().num_days_from_monday() as i64;
    date - Duration::days(back)
}

/// Today through Sunday of this ISO week.
pub fn rest_of_week(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let monday = iso_week_monday(today);
    let sunday = monday + Duration::days(6);
    (today, sunday)
}

pub fn next_week(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let monday = iso_week_monday(today) + Duration::days(7);
    (monday, monday + Duration::days(6))
}

pub fn format_span(minutes: i32) -> String {
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    let rest = minutes % 60;
    if rest == 0 {
        format!("{hours}h")
    } else {
        format!("{hours}h {rest}m")
    }
}

pub fn each_date(start: NaiveDate, end: NaiveDate, mut visit: impl FnMut(NaiveDate)) {
    let mut day = start;
    loop {
        visit(day);
        if day >= end {
            break;
        }
        day = day.succ_opt().expect("date stays in range");
    }
}
