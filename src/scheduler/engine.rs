use chrono::{Duration, NaiveDate, NaiveDateTime};
use uuid::Uuid;

use super::slots::{reservation_end, subtract_intervals, TimeWindow};
use super::{EngineConfig, Risk, RiskReason};

#[derive(Clone, Debug)]
pub struct WorkItem {
    pub id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub title: String,
    pub priority: i32,
    pub deadline: Option<NaiveDateTime>,
    pub latest: Option<NaiveDateTime>,
    pub earliest: NaiveDateTime,
    pub duration_minutes: i32,
    pub dependencies: Vec<Uuid>,
    pub skip_count: i32,
    pub created_at: NaiveDateTime,
    pub blocked: bool,
}

#[derive(Clone, Debug)]
pub struct ScheduleRequest {
    pub now: NaiveDateTime,
    pub slots: Vec<TimeWindow>,
    pub items: Vec<WorkItem>,
    pub config: EngineConfig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedBlock {
    pub task_id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub minutes: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unscheduled {
    pub task_id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub title: String,
    pub remaining_minutes: i32,
    pub reason: RiskReason,
}

#[derive(Clone, Debug)]
pub struct ScheduleOutput {
    pub blocks: Vec<PlannedBlock>,
    pub risks: Vec<Risk>,
    pub unscheduled: Vec<Unscheduled>,
    /// Open time left after placing sessions. Callers that only store the
    /// blocks can ignore it; the field stays so the fit is inspectable.
    #[allow(dead_code)]
    pub leftover: Vec<TimeWindow>,
}

#[derive(Clone)]
struct State {
    item: WorkItem,
    remaining: i32,
    last_end: Option<NaiveDateTime>,
    abandoned: bool,
}

/// Smaller rank is scheduled sooner.
///
/// Deadline is the whole decision. Priority and skip count only break ties,
/// so an overdue low-priority task still comes before a comfortable urgent
/// one. Repeated skips lose those ties and are also flagged for the assistant.
fn far_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).expect("far day")
}

fn far_time() -> NaiveDateTime {
    far_day().and_hms_opt(23, 59, 59).expect("far time")
}

fn rank_key(item: &WorkItem) -> (NaiveDateTime, i32, i32, NaiveDateTime, NaiveDate, Uuid) {
    (
        item.deadline.unwrap_or_else(far_time),
        -item.priority,
        item.skip_count,
        item.created_at,
        item.occurrence_date.unwrap_or_else(far_day),
        item.id,
    )
}

fn ready_at(states: &[State], index: usize, buffer_minutes: i32) -> Option<NaiveDateTime> {
    let state = &states[index];
    if state.item.blocked {
        return None;
    }
    let mut earliest = state.item.earliest;
    for dep in &state.item.dependencies {
        let mut saw = false;
        for other in states.iter().filter(|candidate| candidate.item.id == *dep) {
            saw = true;
            if other.remaining > 0 {
                return None;
            }
            if let Some(end) = other.last_end {
                earliest = earliest.max(reservation_end(end, buffer_minutes));
            }
        }
        if !saw {
            // The dependency is not in this batch, so it was already finished
            // or it was not due in the window.
        }
    }
    Some(earliest)
}

type Rank = (NaiveDateTime, i32, i32, NaiveDateTime, NaiveDate, Uuid);

fn pick(states: &[State], buffer_minutes: i32) -> Option<usize> {
    let mut best: Option<(usize, Rank)> = None;
    for (index, state) in states.iter().enumerate() {
        if state.remaining <= 0 || state.abandoned || state.item.blocked {
            continue;
        }
        if ready_at(states, index, buffer_minutes).is_none() {
            continue;
        }
        let key = rank_key(&state.item);
        let better = match &best {
            Some((_, best_key)) => key < *best_key,
            None => true,
        };
        if better {
            best = Some((index, key));
        }
    }
    best.map(|(index, _)| index)
}

fn place_session(
    slots: &[TimeWindow],
    earliest: NaiveDateTime,
    latest: Option<NaiveDateTime>,
    want: i32,
    min_chunk: i32,
) -> Option<(NaiveDateTime, NaiveDateTime)> {
    if want <= 0 || min_chunk <= 0 {
        return None;
    }
    for slot in slots {
        let window_end = match latest {
            Some(limit) => slot.end.min(limit),
            None => slot.end,
        };
        let start = slot.start.max(earliest);
        if window_end <= start {
            continue;
        }
        let available = (window_end - start).num_minutes();
        if available < i64::from(min_chunk) {
            continue;
        }
        let take = i64::from(want).min(available);
        if take <= 0 {
            continue;
        }
        return Some((start, start + Duration::minutes(take)));
    }
    None
}

fn dependency_blocking(state: &State, states: &[State]) -> bool {
    if state.item.blocked {
        return true;
    }
    state.item.dependencies.iter().any(|dep| {
        let related: Vec<_> = states
            .iter()
            .filter(|candidate| candidate.item.id == *dep)
            .collect();
        !related.is_empty() && related.iter().any(|candidate| candidate.remaining > 0)
    })
}

pub fn schedule(request: &ScheduleRequest) -> ScheduleOutput {
    let buffer = request.config.buffer_minutes.clamp(0, 180);
    let max_session = request.config.max_session_minutes.clamp(15, 720);
    let flag_at = request.config.skip_flag_threshold.clamp(1, 100);
    let mut clipped = request.slots.clone();
    for slot in &mut clipped {
        if slot.start < request.now {
            slot.start = request.now;
        }
    }
    clipped.retain(|slot| slot.end > slot.start);
    let mut slots = subtract_intervals(clipped, &[]);
    let mut states: Vec<State> = request
        .items
        .iter()
        .cloned()
        .map(|item| State {
            remaining: item.duration_minutes.max(0),
            item,
            last_end: None,
            abandoned: false,
        })
        .collect();
    let mut blocks = Vec::new();
    let limit = states.len().saturating_mul(48).saturating_add(4);
    for _ in 0..limit {
        let Some(index) = pick(&states, buffer) else {
            break;
        };
        let Some(earliest) = ready_at(&states, index, buffer) else {
            states[index].abandoned = true;
            continue;
        };
        let remaining = states[index].remaining;
        let want = remaining.min(max_session);
        let min_chunk = if remaining < 15 {
            remaining
        } else {
            15.min(want)
        };
        let latest = states[index].item.latest;
        let Some((start, end)) = place_session(&slots, earliest, latest, want, min_chunk) else {
            states[index].abandoned = true;
            continue;
        };
        let minutes = (end - start).num_minutes() as i32;
        if minutes <= 0 {
            states[index].abandoned = true;
            continue;
        }
        let item = &states[index].item;
        blocks.push(PlannedBlock {
            task_id: item.id,
            occurrence_date: item.occurrence_date,
            title: item.title.clone(),
            start,
            end,
            minutes,
        });
        states[index].remaining -= minutes;
        states[index].last_end = Some(end);
        let cut = TimeWindow {
            start,
            end: reservation_end(end, buffer),
        };
        slots = subtract_intervals(std::mem::take(&mut slots), &[cut]);
    }

    let mut risks = Vec::new();
    let mut unscheduled = Vec::new();
    for state in &states {
        if state.item.skip_count >= flag_at {
            risks.push(Risk {
                task_id: state.item.id,
                occurrence_date: state.item.occurrence_date,
                title: state.item.title.clone(),
                reason: RiskReason::RepeatedlySkipped,
                detail: format!(
                    "Skipped {} times. It stays on the list, but it loses ties to similar tasks.",
                    state.item.skip_count
                ),
            });
        }
        if state.remaining <= 0 {
            if let Some(deadline) = state.item.deadline {
                let late = blocks
                    .iter()
                    .any(|block| same_piece(block, &state.item) && block.start > deadline);
                if late {
                    risks.push(risk(
                        state,
                        RiskReason::ScheduledAfterDeadline,
                        format!(
                            "Placed after its deadline of {}.",
                            deadline.format("%Y-%m-%d %H:%M")
                        ),
                    ));
                }
            }
            continue;
        }
        let reason = if dependency_blocking(state, &states) {
            RiskReason::BlockedByDependency
        } else if state.item.deadline.is_none() {
            RiskReason::Unscheduled
        } else {
            RiskReason::InsufficientTime
        };
        let detail = match reason {
            RiskReason::BlockedByDependency => {
                "Waiting on a task that is not finished or does not fit in this plan.".to_string()
            }
            RiskReason::Unscheduled => format!(
                "{} still needs {} and there is no open hour left for it.",
                state.item.title,
                crate::time::format_span(state.remaining)
            ),
            _ => format!(
                "Needs {} more ({}) and the open hours before the deadline cannot hold them.",
                crate::time::format_span(state.remaining),
                crate::time::format_span(state.item.duration_minutes)
            ),
        };
        risks.push(risk(state, reason, detail));
        unscheduled.push(Unscheduled {
            task_id: state.item.id,
            occurrence_date: state.item.occurrence_date,
            title: state.item.title.clone(),
            remaining_minutes: state.remaining,
            reason,
        });
    }

    ScheduleOutput {
        blocks,
        risks,
        unscheduled,
        leftover: slots,
    }
}

fn same_piece(block: &PlannedBlock, item: &WorkItem) -> bool {
    block.task_id == item.id && block.occurrence_date == item.occurrence_date
}

fn risk(state: &State, reason: RiskReason, detail: String) -> Risk {
    Risk {
        task_id: state.item.id,
        occurrence_date: state.item.occurrence_date,
        title: state.item.title.clone(),
        reason,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use uuid::Uuid;

    use super::*;
    use crate::scheduler::{build_slots, RiskReason};
    use crate::scheduler::{BlockKind, CalendarBlock, EngineConfig, WeeklyWindow};

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn windows(start_h: u32, end_h: u32) -> Vec<WeeklyWindow> {
        (0..7)
            .map(|weekday| WeeklyWindow {
                weekday,
                start_minute: (start_h * 60) as u16,
                end_minute: (end_h * 60) as u16,
            })
            .collect()
    }

    fn item(
        n: u128,
        title: &str,
        priority: i32,
        deadline: Option<NaiveDateTime>,
        minutes: i32,
    ) -> WorkItem {
        WorkItem {
            id: Uuid::from_u128(n),
            occurrence_date: None,
            title: title.into(),
            priority,
            deadline,
            latest: None,
            earliest: at(7, 8, 0),
            duration_minutes: minutes,
            dependencies: Vec::new(),
            skip_count: 0,
            created_at: at(1, 8, 0) + Duration::minutes(n as i64),
            blocked: false,
        }
    }

    fn run(items: Vec<WorkItem>, slots: Vec<TimeWindow>) -> ScheduleOutput {
        schedule(&ScheduleRequest {
            now: at(7, 8, 0),
            slots,
            items,
            config: EngineConfig {
                buffer_minutes: 10,
                max_session_minutes: 90,
                skip_flag_threshold: 3,
            },
        })
    }

    fn morning_hour_slots() -> Vec<TimeWindow> {
        let days: Vec<_> = (7..=11).map(date).collect();
        build_slots(
            days[0],
            *days.last().unwrap(),
            at(7, 8, 0),
            &windows(9, 10),
            &[],
        )
    }

    #[test]
    fn earlier_deadline_beats_a_higher_priority() {
        let soon = item(1, "Soon", 2, Some(at(7, 23, 59)), 60);
        let later = item(2, "Later", 5, Some(at(11, 23, 59)), 60);
        let plan = run(vec![later.clone(), soon.clone()], morning_hour_slots());
        assert_eq!(plan.blocks[0].task_id, soon.id);
        assert_eq!(plan.blocks[0].start, at(7, 9, 0));
        assert_eq!(plan.blocks[1].task_id, later.id);
        assert_eq!(plan.blocks[1].start.date(), date(8));
    }

    #[test]
    fn same_deadline_puts_the_higher_priority_first() {
        let low = item(1, "Low", 1, Some(at(11, 23, 59)), 60);
        let high = item(2, "High", 5, Some(at(11, 23, 59)), 60);
        let plan = run(vec![low.clone(), high.clone()], morning_hour_slots());
        assert_eq!(plan.blocks[0].task_id, high.id);
        assert_eq!(plan.blocks[1].task_id, low.id);
    }

    #[test]
    fn repeated_skips_lose_the_tie() {
        let mut skipped = item(1, "Skipped", 3, Some(at(11, 23, 59)), 60);
        skipped.skip_count = 3;
        let fresh = item(2, "Fresh", 3, Some(at(11, 23, 59)), 60);
        let plan = run(vec![skipped.clone(), fresh.clone()], morning_hour_slots());
        assert_eq!(plan.blocks[0].task_id, fresh.id);
        assert!(plan.risks.iter().any(|risk| {
            risk.task_id == skipped.id && risk.reason == RiskReason::RepeatedlySkipped
        }));
    }

    #[test]
    fn dependency_is_placed_before_the_task_that_needs_it() {
        let first = item(1, "Outline", 3, Some(at(11, 23, 59)), 60);
        let mut second = item(2, "Draft", 5, Some(at(11, 23, 59)), 60);
        second.dependencies = vec![first.id];
        let plan = run(vec![second.clone(), first.clone()], morning_hour_slots());
        assert_eq!(plan.blocks[0].task_id, first.id);
        assert_eq!(plan.blocks[1].task_id, second.id);
        assert!(plan.blocks[1].start >= plan.blocks[0].end);
    }

    #[test]
    fn blocked_shift_pushes_work_to_the_evening() {
        let monday = date(7);
        let slots = build_slots(
            monday,
            monday,
            at(7, 7, 0),
            &windows(8, 21),
            &[CalendarBlock {
                kind: BlockKind::Blocked,
                start: at(7, 8, 0),
                end: at(7, 17, 0),
            }],
        );
        let mut task = item(1, "Cook", 3, Some(at(7, 23, 59)), 60);
        task.earliest = at(7, 7, 0);
        let plan = schedule(&ScheduleRequest {
            now: at(7, 7, 0),
            slots,
            items: vec![task],
            config: EngineConfig {
                buffer_minutes: 0,
                max_session_minutes: 90,
                skip_flag_threshold: 3,
            },
        });
        assert_eq!(plan.blocks.len(), 1);
        assert_eq!(plan.blocks[0].start, at(7, 17, 0));
    }

    #[test]
    fn overdue_work_takes_the_next_open_slot() {
        let overdue = item(1, "Yesterday", 2, Some(at(6, 23, 59)), 60);
        let later = item(2, "Next week", 5, Some(at(18, 23, 59)), 60);
        let plan = run(vec![later, overdue.clone()], morning_hour_slots());
        assert_eq!(plan.blocks[0].task_id, overdue.id);
        assert!(plan.risks.iter().any(|risk| {
            risk.task_id == overdue.id && risk.reason == RiskReason::ScheduledAfterDeadline
        }));
    }

    #[test]
    fn defer_skips_the_morning_and_uses_the_afternoon() {
        let monday = date(7);
        let slots = build_slots(monday, monday, at(7, 8, 0), &windows(9, 17), &[]);
        // Two separate hours, not one long window: 09–10 and 15–16.
        let slots = subtract_intervals(
            slots,
            &[TimeWindow {
                start: at(7, 10, 0),
                end: at(7, 15, 0),
            }],
        );
        let mut task = item(1, "Call", 3, Some(at(9, 23, 59)), 60);
        task.earliest = at(7, 10, 30);
        let plan = schedule(&ScheduleRequest {
            now: at(7, 8, 0),
            slots,
            items: vec![task],
            config: EngineConfig::default(),
        });
        assert_eq!(plan.blocks.len(), 1);
        assert_eq!(plan.blocks[0].start, at(7, 15, 0));
    }

    #[test]
    fn long_task_splits_into_sessions_with_a_buffer() {
        let monday = date(7);
        let slots = build_slots(monday, monday, at(7, 8, 0), &windows(8, 12), &[]);
        let task = item(1, "Study", 3, Some(at(7, 23, 59)), 150);
        let plan = schedule(&ScheduleRequest {
            now: at(7, 8, 0),
            slots,
            items: vec![task],
            config: EngineConfig {
                buffer_minutes: 10,
                max_session_minutes: 60,
                skip_flag_threshold: 3,
            },
        });
        let minutes: Vec<_> = plan.blocks.iter().map(|block| block.minutes).collect();
        assert_eq!(minutes, vec![60, 60, 30]);
        assert_eq!(plan.blocks[0].start, at(7, 8, 0));
        assert_eq!(plan.blocks[1].start, at(7, 9, 10));
        assert_eq!(plan.blocks[2].start, at(7, 10, 20));
    }

    #[test]
    fn work_that_cannot_fit_is_a_risk() {
        let monday = date(7);
        let slots = build_slots(monday, monday, at(7, 8, 0), &windows(9, 10), &[]);
        let task = item(1, "Too big", 4, Some(at(7, 23, 59)), 180);
        let plan = run(vec![task.clone()], slots);
        assert_eq!(
            plan.blocks.iter().map(|block| block.minutes).sum::<i32>(),
            60
        );
        assert!(plan.unscheduled.iter().any(|left| {
            left.task_id == task.id && left.reason == RiskReason::InsufficientTime
        }));
        assert!(plan.leftover.is_empty());
    }
}
