use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Blocked,
    Available,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeWindow {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeeklyWindow {
    pub weekday: u8,
    pub start_minute: u16,
    pub end_minute: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarBlock {
    pub kind: BlockKind,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

/// The gap after a session stops at midnight so a late task does not eat the
/// first minutes of the next morning.
pub fn reservation_end(end: NaiveDateTime, buffer_minutes: i32) -> NaiveDateTime {
    if buffer_minutes <= 0 {
        return end;
    }
    let padded = end + Duration::minutes(i64::from(buffer_minutes));
    match end
        .date()
        .succ_opt()
        .and_then(|day| day.and_hms_opt(0, 0, 0))
    {
        Some(midnight) if padded > midnight => midnight,
        _ => padded,
    }
}

pub fn merge_windows(mut windows: Vec<TimeWindow>) -> Vec<TimeWindow> {
    windows.retain(|window| window.end > window.start);
    windows.sort_by_key(|window| window.start);
    let mut merged: Vec<TimeWindow> = Vec::new();
    for window in windows {
        if let Some(last) = merged.last_mut() {
            if window.start <= last.end {
                if window.end > last.end {
                    last.end = window.end;
                }
                continue;
            }
        }
        merged.push(window);
    }
    merged
}

pub fn subtract_intervals(base: Vec<TimeWindow>, cuts: &[TimeWindow]) -> Vec<TimeWindow> {
    let mut current = base;
    for cut in cuts {
        if cut.end <= cut.start {
            continue;
        }
        let mut next = Vec::new();
        for window in current {
            if cut.end <= window.start || cut.start >= window.end {
                next.push(window);
                continue;
            }
            if cut.start > window.start {
                next.push(TimeWindow {
                    start: window.start,
                    end: cut.start.min(window.end),
                });
            }
            if cut.end < window.end {
                next.push(TimeWindow {
                    start: cut.end.max(window.start),
                    end: window.end,
                });
            }
        }
        current = next;
    }
    merge_windows(current)
}

/// Remove scheduled sessions, including the buffer that follows each one.
pub fn subtract_occupied(
    slots: Vec<TimeWindow>,
    occupied: &[(NaiveDateTime, NaiveDateTime)],
    buffer_minutes: i32,
) -> Vec<TimeWindow> {
    let cuts = occupied
        .iter()
        .map(|(start, end)| TimeWindow {
            start: *start,
            end: reservation_end(*end, buffer_minutes),
        })
        .collect::<Vec<_>>();
    subtract_intervals(slots, &cuts)
}

fn at_minute(day: NaiveDate, minute: u16) -> NaiveDateTime {
    let midnight = day.and_hms_opt(0, 0, 0).expect("midnight");
    midnight + Duration::minutes(i64::from(minute))
}

fn overlap(left: &TimeWindow, right: &TimeWindow) -> Option<TimeWindow> {
    let start = left.start.max(right.start);
    let end = left.end.min(right.end);
    if end > start {
        Some(TimeWindow { start, end })
    } else {
        None
    }
}

/// Turn weekly hours and one-off blocks into concrete free windows.
///
/// `now` cuts off the past. A blocked block punches a hole. An extra
/// available block adds time outside the weekly hours (or on a day off).
pub fn build_slots(
    range_start: NaiveDate,
    range_end: NaiveDate,
    now: NaiveDateTime,
    windows: &[WeeklyWindow],
    blocks: &[CalendarBlock],
) -> Vec<TimeWindow> {
    let mut slots = Vec::new();
    let mut day = range_start;
    loop {
        let weekday = day.weekday().num_days_from_monday() as u8;
        let mut base = Vec::new();
        for window in windows.iter().filter(|window| window.weekday == weekday) {
            if window.end_minute > window.start_minute {
                base.push(TimeWindow {
                    start: at_minute(day, window.start_minute),
                    end: at_minute(day, window.end_minute),
                });
            }
        }
        let day_start = at_minute(day, 0);
        let day_end = day_start + Duration::days(1);
        let day_bounds = TimeWindow {
            start: day_start,
            end: day_end,
        };
        for block in blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Available)
        {
            let span = TimeWindow {
                start: block.start,
                end: block.end,
            };
            if let Some(hit) = overlap(&span, &day_bounds) {
                base.push(hit);
            }
        }
        let cuts = blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Blocked)
            .map(|block| TimeWindow {
                start: block.start,
                end: block.end,
            })
            .collect::<Vec<_>>();
        let mut free = subtract_intervals(merge_windows(base), &cuts);
        for window in &mut free {
            if window.start < now {
                window.start = now;
            }
        }
        free.retain(|window| window.end > window.start);
        slots.extend(free);
        if day >= range_end {
            break;
        }
        day = day.succ_opt().expect("date stays in range");
    }
    merge_windows(slots)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{
        build_slots, subtract_intervals, BlockKind, CalendarBlock, TimeWindow, WeeklyWindow,
    };

    fn dt(day: u32, hour: u32, minute: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn subtracts_a_block_from_the_middle() {
        let base = vec![TimeWindow {
            start: dt(8, 8, 0),
            end: dt(8, 18, 0),
        }];
        let cuts = [TimeWindow {
            start: dt(8, 12, 0),
            end: dt(8, 13, 0),
        }];
        let free = subtract_intervals(base, &cuts);
        assert_eq!(free.len(), 2);
        assert_eq!(free[0].end, dt(8, 12, 0));
        assert_eq!(free[1].start, dt(8, 13, 0));
    }

    #[test]
    fn shift_blocks_the_morning_and_leaves_the_evening() {
        let monday = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let windows = vec![WeeklyWindow {
            weekday: 0,
            start_minute: 8 * 60,
            end_minute: 21 * 60,
        }];
        let blocks = vec![CalendarBlock {
            kind: BlockKind::Blocked,
            start: dt(7, 8, 0),
            end: dt(7, 17, 0),
        }];
        let slots = build_slots(monday, monday, dt(7, 7, 0), &windows, &blocks);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].start, dt(7, 17, 0));
        assert_eq!(slots[0].end, dt(7, 21, 0));
    }

    #[test]
    fn extra_available_block_opens_a_day_off() {
        let sunday = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        let blocks = vec![CalendarBlock {
            kind: BlockKind::Available,
            start: dt(13, 14, 0),
            end: dt(13, 16, 0),
        }];
        let slots = build_slots(sunday, sunday, dt(13, 8, 0), &[], &blocks);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].start, dt(13, 14, 0));
    }
}
