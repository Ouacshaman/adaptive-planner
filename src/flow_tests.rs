use chrono::{NaiveDate, NaiveDateTime};

use crate::models::{NewTask, NewWindow, Recurrence, TaskStatus};
use crate::planner::Planner;

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
}

fn task(title: &str, minutes: i32, deadline: Option<NaiveDateTime>) -> NewTask {
    NewTask {
        title: title.into(),
        notes: String::new(),
        priority: 3,
        deadline,
        estimate_minutes: minutes,
        recurrence: Recurrence::None,
        recurrence_interval: 1,
        anchor_date: None,
        source: "steven".into(),
        tags: Vec::new(),
        depends_on: Vec::new(),
    }
}

fn two_slots_a_day() -> Vec<NewWindow> {
    let mut windows = Vec::new();
    for weekday in 0..7 {
        windows.push(NewWindow {
            weekday,
            start_minute: 9 * 60,
            end_minute: 10 * 60,
            label: String::new(),
        });
        windows.push(NewWindow {
            weekday,
            start_minute: 15 * 60,
            end_minute: 16 * 60,
            label: String::new(),
        });
    }
    windows
}

async fn planner() -> (Planner, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let planner = Planner::open(&dir.path().join("flow.db")).await.unwrap();
    planner
        .set_windows(two_slots_a_day(), at(8, 7, 0))
        .await
        .unwrap();
    (planner, dir)
}

#[tokio::test]
async fn skipping_moves_the_task_to_the_next_open_slot() {
    let (planner, _dir) = planner().await;
    let created = planner
        .create_task(
            task("Call the clinic", 60, Some(at(10, 23, 59))),
            at(8, 8, 0),
        )
        .await
        .unwrap();
    let morning = planner
        .generate(at(8, 8, 0).date(), at(8, 8, 0).date(), at(8, 8, 0))
        .await
        .unwrap();
    let block = &morning.days[0].blocks[0];
    assert_eq!(block.start, at(8, 9, 0));

    let skipped = planner.skip(created.id, at(8, 9, 5)).await.unwrap();
    let next = skipped
        .next_block
        .expect("the task should be given a later slot");
    assert_eq!(
        next.starts_at,
        at(8, 15, 0),
        "skip leaves the morning and uses 15:00"
    );
}

#[tokio::test]
async fn unfinished_work_rolls_to_the_next_day() {
    let (planner, _dir) = planner().await;
    let created = planner
        .create_task(
            task("Write the draft", 60, Some(at(12, 23, 59))),
            at(8, 8, 0),
        )
        .await
        .unwrap();
    let monday = planner
        .generate(at(8, 8, 0).date(), at(10, 8, 0).date(), at(8, 8, 0))
        .await
        .unwrap();
    assert_eq!(monday.days[0].blocks[0].task_id, created.id);
    assert_eq!(monday.days[0].blocks[0].start.date(), at(8, 8, 0).date());

    let tuesday = planner
        .generate(at(9, 8, 0).date(), at(10, 8, 0).date(), at(9, 8, 0))
        .await
        .unwrap();
    assert_eq!(tuesday.days[0].date, at(9, 8, 0).date());
    assert_eq!(tuesday.days[0].blocks[0].task_id, created.id);
    assert_eq!(tuesday.days[0].blocks[0].start, at(9, 9, 0));
}

#[tokio::test]
async fn completing_with_an_actual_time_teaches_the_estimate() {
    let (planner, _dir) = planner().await;
    let created = planner
        .create_task(task("Study", 60, None), at(8, 8, 0))
        .await
        .unwrap();
    let done = planner
        .complete(created.id, Some(30), None, at(8, 10, 0))
        .await
        .unwrap();
    assert_eq!(done.previous_estimate_minutes, 60);
    assert_eq!(done.estimate_minutes, 50);
    assert_eq!(done.task.initial_estimate_minutes, 60);
    assert_eq!(done.task.status, TaskStatus::Completed);
}

#[tokio::test]
async fn a_daily_task_is_scheduled_each_day_until_that_day_is_done() {
    let (planner, _dir) = planner().await;
    let mut input = task("Stretch", 30, None);
    input.recurrence = Recurrence::Daily;
    input.anchor_date = Some(at(8, 8, 0).date());
    let created = planner.create_task(input, at(8, 7, 0)).await.unwrap();
    let plan = planner
        .generate(at(8, 8, 0).date(), at(12, 8, 0).date(), at(8, 7, 0))
        .await
        .unwrap();
    let days: Vec<_> = plan
        .days
        .iter()
        .filter(|day| day.blocks.iter().any(|block| block.task_id == created.id))
        .map(|day| day.date)
        .collect();
    assert_eq!(
        days.len(),
        5,
        "one stretch each day from the 8th through the 12th"
    );

    planner
        .complete(created.id, Some(20), Some(at(8, 8, 0).date()), at(8, 9, 30))
        .await
        .unwrap();
    let again = planner
        .generate(at(8, 8, 0).date(), at(12, 8, 0).date(), at(8, 7, 0))
        .await
        .unwrap();
    assert!(again.days[0]
        .blocks
        .iter()
        .all(|block| block.task_id != created.id));
    assert_eq!(
        again
            .days
            .iter()
            .filter(|day| day.blocks.iter().any(|block| block.task_id == created.id))
            .count(),
        4
    );
    let updated = planner.get_task(created.id).await.unwrap();
    assert_eq!(updated.estimate_minutes, 27);
    assert_eq!(updated.status, TaskStatus::Open);
}
