use std::collections::HashSet;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use uuid::Uuid;

use crate::models::{Recurrence, Task, TaskStatus};

use super::engine::WorkItem;

/// Which dates of a repeating task were already completed.
pub type CompletionLog = HashSet<(Uuid, NaiveDate)>;

/// Turn stored tasks into the concrete pieces of work the engine can place.
///
/// One-off tasks become a single item that may spill into later days.
/// Repeating tasks become one item per occurrence in the range, and that
/// item has to land on its own day. A defer (from Skip) only moves the
/// soonest occurrence, and only until that day ends.
pub fn expand_tasks(
    tasks: &[Task],
    completed: &CompletionLog,
    range_start: NaiveDate,
    range_end: NaiveDate,
    now: NaiveDateTime,
) -> Vec<WorkItem> {
    let mut items = Vec::new();
    for task in tasks {
        if task.status != TaskStatus::Open {
            continue;
        }
        match task.recurrence {
            Recurrence::None => {
                if let Some(item) = one_off(task, range_end, now) {
                    items.push(item);
                }
            }
            _ => items.extend(occurrences(task, completed, range_start, range_end, now)),
        }
    }
    mark_external_blocks(tasks, &mut items);
    items
}

fn one_off(task: &Task, range_end: NaiveDate, now: NaiveDateTime) -> Option<WorkItem> {
    if let Some(snooze) = task.snooze_until {
        if snooze.date() > range_end {
            return None;
        }
    }
    Some(WorkItem {
        id: task.id,
        occurrence_date: None,
        title: task.title.clone(),
        priority: task.priority,
        deadline: task.deadline,
        latest: None,
        earliest: earliest_for(task, now, true),
        duration_minutes: task.estimate_minutes,
        dependencies: task.depends_on.clone(),
        skip_count: task.skip_count,
        created_at: task.created_at,
        blocked: false,
    })
}

fn occurrences(
    task: &Task,
    completed: &CompletionLog,
    range_start: NaiveDate,
    range_end: NaiveDate,
    now: NaiveDateTime,
) -> Vec<WorkItem> {
    let mut items = Vec::new();
    let mut day = range_start;
    let mut deferred_applied = false;
    loop {
        if occurs_on(task, day) && !completed.contains(&(task.id, day)) && !snoozed_past(task, day)
        {
            let mut earliest = crate::time::start_of_day(day).max(now);
            let due = due_on(task, day);
            let apply_defer = !deferred_applied;
            if apply_defer {
                earliest = earliest_for(task, earliest, true);
                deferred_applied = true;
            } else if let Some(snooze) = task.snooze_until {
                if snooze.date() == day {
                    earliest = earliest.max(snooze);
                }
            }
            if earliest <= due {
                items.push(WorkItem {
                    id: task.id,
                    occurrence_date: Some(day),
                    title: task.title.clone(),
                    priority: task.priority,
                    deadline: Some(due),
                    latest: Some(due),
                    earliest,
                    duration_minutes: task.estimate_minutes,
                    dependencies: task.depends_on.clone(),
                    skip_count: task.skip_count,
                    created_at: task.created_at,
                    blocked: false,
                });
            }
        }
        if day >= range_end {
            break;
        }
        day = day.succ_opt().expect("date stays in range");
    }
    items
}

fn earliest_for(task: &Task, not_before: NaiveDateTime, honor_defer: bool) -> NaiveDateTime {
    let mut earliest = not_before;
    if let Some(snooze) = task.snooze_until {
        earliest = earliest.max(snooze);
    }
    if honor_defer {
        if let Some(defer_until) = task.defer_until {
            earliest = earliest.max(defer_until);
        }
    }
    earliest
}

fn snoozed_past(task: &Task, day: NaiveDate) -> bool {
    match task.snooze_until {
        Some(snooze) => day < snooze.date(),
        None => false,
    }
}

fn due_on(task: &Task, day: NaiveDate) -> NaiveDateTime {
    let mut due = crate::time::end_of_day(day);
    if let Some(deadline) = task.deadline {
        if deadline.date() == day && deadline < due {
            due = deadline;
        }
    }
    due
}

pub fn occurs_on(task: &Task, day: NaiveDate) -> bool {
    if day < task.anchor_date {
        return false;
    }
    if let Some(deadline) = task.deadline {
        if day > deadline.date() {
            return false;
        }
    }
    let interval = i64::from(task.recurrence_interval.max(1));
    match task.recurrence {
        Recurrence::None => false,
        Recurrence::Daily => (day - task.anchor_date).num_days() % interval == 0,
        Recurrence::Weekdays => day.weekday().num_days_from_monday() < 5,
        Recurrence::Weekly => {
            day.weekday() == task.anchor_date.weekday()
                && (day - task.anchor_date).num_days() % (7 * interval) == 0
        }
        Recurrence::Monthly => monthly_hit(task.anchor_date, day, interval),
    }
}

fn monthly_hit(anchor: NaiveDate, day: NaiveDate, interval: i64) -> bool {
    let months = (day.year() - anchor.year()) * 12 + day.month() as i32 - anchor.month() as i32;
    if months < 0 || i64::from(months) % interval != 0 {
        return false;
    }
    let last = last_day(day.year(), day.month());
    let want = anchor.day().min(last);
    day.day() == want
}

fn last_day(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).expect("next year")
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).expect("next month")
    };
    // The day before the 1st of next month is the last day of this month,
    // and that day's number is also the length of the month.
    (next - Duration::days(1)).day()
}

/// Open tasks that were expected on a recent day and were not completed.
pub fn missed_occurrence_dates(
    task: &Task,
    today: NaiveDate,
    completed: &HashSet<NaiveDate>,
    lookback_days: i64,
) -> Vec<NaiveDate> {
    if task.recurrence == Recurrence::None || task.status != TaskStatus::Open {
        return Vec::new();
    }
    let mut day = today - Duration::days(lookback_days);
    if day < task.anchor_date {
        day = task.anchor_date;
    }
    let mut missed = Vec::new();
    while day < today {
        if occurs_on(task, day) && !completed.contains(&day) {
            missed.push(day);
        }
        day = day.succ_opt().expect("date stays in range");
    }
    missed
}

/// A dependency that is still open but produces no work in this batch
/// (snoozed past the window, for example) blocks the dependent task.
fn mark_external_blocks(tasks: &[Task], items: &mut [WorkItem]) {
    let scheduled: HashSet<Uuid> = items.iter().map(|item| item.id).collect();
    for item in items.iter_mut() {
        let waiting = item.dependencies.iter().any(|dep_id| {
            let Some(dep) = tasks.iter().find(|task| task.id == *dep_id) else {
                return true;
            };
            dep.status != TaskStatus::Completed && !scheduled.contains(dep_id)
        });
        if waiting {
            item.blocked = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveDateTime};
    use uuid::Uuid;

    use crate::models::{Recurrence, Task, TaskStatus};

    use super::{expand_tasks, occurs_on, CompletionLog};

    fn task(title: &str, recurrence: Recurrence) -> Task {
        let anchor = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        Task {
            id: Uuid::new_v4(),
            title: title.into(),
            notes: String::new(),
            priority: 3,
            deadline: None,
            estimate_minutes: 30,
            initial_estimate_minutes: 30,
            status: TaskStatus::Open,
            recurrence,
            recurrence_interval: 1,
            anchor_date: anchor,
            source: "steven".into(),
            tags: Vec::new(),
            depends_on: Vec::new(),
            snooze_until: None,
            defer_until: None,
            skip_count: 0,
            flagged: false,
            created_at: anchor.and_hms_opt(8, 0, 0).unwrap(),
            updated_at: anchor.and_hms_opt(8, 0, 0).unwrap(),
            completed_at: None,
        }
    }

    #[test]
    fn daily_task_appears_once_per_day_and_skips_completed_dates() {
        let chore = task("Stretch", Recurrence::Daily);
        let start = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let now = start.and_hms_opt(7, 0, 0).unwrap();
        let mut done = CompletionLog::new();
        done.insert((chore.id, start));
        let items = expand_tasks(std::slice::from_ref(&chore), &done, start, end, now);
        let dates: Vec<_> = items
            .iter()
            .filter_map(|item| item.occurrence_date)
            .collect();
        assert_eq!(
            dates,
            vec![
                NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
                NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
            ]
        );
    }

    #[test]
    fn weekly_task_lands_on_the_anchor_weekday() {
        let chore = task("Week review", Recurrence::Weekly);
        let friday = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        assert!(!occurs_on(&chore, friday));
        assert!(occurs_on(
            &chore,
            NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()
        ));
    }

    #[test]
    fn defer_moves_only_the_soonest_occurrence() {
        let mut chore = task("Stretch", Recurrence::Daily);
        chore.defer_until = Some(NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(),
            chrono::NaiveTime::from_hms_opt(15, 0, 0).unwrap(),
        ));
        let start = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let now = start.and_hms_opt(9, 0, 0).unwrap();
        let items = expand_tasks(&[chore], &CompletionLog::new(), start, end, now);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].earliest, chore_time(15, 0));
        assert_eq!(
            items[1].earliest,
            NaiveDate::from_ymd_opt(2026, 12, 8)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .max(now)
        );
    }

    fn chore_time(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 7)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }
}
