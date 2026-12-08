use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::error::Error;
use crate::models::{
    clean_interval, clean_label, clean_minutes, clean_notes, clean_priority, clean_title,
    dedup_ids, normalize_source, normalize_tags, DatePatch, Field, HistoryEntry, NewTask,
    NewTimeBlock, NewWindow, Recurrence, Settings, SettingsPatch, Task, TaskFilter, TaskPatch,
    TaskStatus, TimeBlock, Window,
};
use crate::repo::{SavedBlock, StoredBlock};
use crate::scheduler::{
    build_slots, expand_tasks, learn_duration, missed_occurrence_dates, schedule, CalendarBlock,
    EngineConfig, Risk, ScheduleRequest, Unscheduled, WeeklyWindow,
};
use crate::time::{each_date, rest_of_week, start_of_day};

#[derive(Clone)]
pub struct Planner {
    pub(crate) pool: SqlitePool,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub range_start: NaiveDate,
    pub range_end: NaiveDate,
    pub generated_at: NaiveDateTime,
    pub days: Vec<PlanDay>,
    pub risks: Vec<Risk>,
    pub unscheduled: Vec<Unscheduled>,
}

#[derive(Clone, Debug)]
pub struct PlanDay {
    pub date: NaiveDate,
    pub blocks: Vec<PlanBlock>,
    pub gaps: Vec<Gap>,
}

#[derive(Clone, Debug)]
pub struct PlanBlock {
    pub id: Uuid,
    pub task_id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub minutes: i32,
    pub priority: i32,
    pub source: String,
    pub tags: Vec<String>,
    pub deadline: Option<NaiveDateTime>,
    pub estimate_minutes: i32,
    pub initial_estimate_minutes: i32,
    pub notes: String,
    pub flagged: bool,
    pub skip_count: i32,
    pub depends_on: Vec<Uuid>,
}

#[derive(Clone, Debug)]
pub struct Gap {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

#[derive(Clone, Debug)]
pub struct NextBlock {
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
    pub minutes: i32,
}

#[derive(Clone, Debug)]
pub struct OverdueItem {
    pub task: Task,
    pub missed_dates: Vec<NaiveDate>,
}

#[derive(Clone, Debug)]
pub struct Completion {
    pub task: Task,
    pub previous_estimate_minutes: i32,
    pub estimate_minutes: i32,
    pub next_block: Option<NextBlock>,
}

#[derive(Clone, Debug)]
pub struct ActionResult {
    pub task: Task,
    pub next_block: Option<NextBlock>,
}

impl Planner {
    pub async fn open(path: &Path) -> Result<Self, Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn create_task(&self, input: NewTask, now: NaiveDateTime) -> Result<Task, Error> {
        let mut task = self.prepare_new(input, now)?;
        self.ensure_dependencies(task.id, &task.depends_on).await?;
        task.depends_on = dedup_ids(&task.depends_on);
        self.save_task_with_deps(&task, now).await?;
        self.refresh(now).await?;
        self.get_task(task.id).await
    }

    pub async fn list_tasks(&self, filter: TaskFilter) -> Result<Vec<Task>, Error> {
        self.fetch_tasks(&filter).await
    }

    pub async fn get_task(&self, id: Uuid) -> Result<Task, Error> {
        self.fetch_task(id).await?.ok_or(Error::NotFound)
    }

    /// Accept a full id or a unique prefix of at least four hex characters.
    pub async fn resolve_id(&self, raw: &str) -> Result<Uuid, Error> {
        let raw = raw.trim();
        if let Ok(id) = Uuid::parse_str(raw) {
            self.get_task(id).await?;
            return Ok(id);
        }
        let compact: String = raw
            .chars()
            .filter(|c| *c != '-')
            .flat_map(|c| c.to_lowercase())
            .collect();
        if compact.len() < 4 || !compact.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Invalid(
                "task id must be a uuid or a unique prefix of at least 4 hex characters".into(),
            ));
        }
        let matches: Vec<Uuid> = self
            .all_ids()
            .await?
            .into_iter()
            .filter(|id| id.simple().to_string().starts_with(&compact))
            .collect();
        match matches.as_slice() {
            [only] => Ok(*only),
            [] => Err(Error::NotFound),
            many => Err(Error::Invalid(format!(
                "{} tasks match prefix {raw}",
                many.len()
            ))),
        }
    }

    pub async fn update_task(
        &self,
        id: Uuid,
        patch: TaskPatch,
        now: NaiveDateTime,
    ) -> Result<Task, Error> {
        let mut task = self.get_task(id).await?;
        if task.status != TaskStatus::Open {
            return Err(Error::Invalid("completed tasks cannot be edited".into()));
        }
        apply_patch(&mut task, patch)?;
        self.ensure_dependencies(task.id, &task.depends_on).await?;
        task.depends_on = dedup_ids(&task.depends_on);
        task.updated_at = now;
        self.save_task_with_deps(&task, now).await?;
        self.refresh(now).await?;
        self.get_task(id).await
    }

    pub async fn delete_task(&self, id: Uuid, now: NaiveDateTime) -> Result<(), Error> {
        if !self.delete_task_row(id, now).await? {
            return Err(Error::NotFound);
        }
        self.refresh(now).await?;
        Ok(())
    }

    pub async fn complete(
        &self,
        id: Uuid,
        actual_minutes: Option<i32>,
        occurrence: Option<NaiveDate>,
        now: NaiveDateTime,
    ) -> Result<Completion, Error> {
        let original = self.get_task(id).await?;
        if original.status != TaskStatus::Open {
            return Err(Error::Invalid("task is already completed".into()));
        }
        let occurrence = match original.recurrence {
            Recurrence::None => None,
            _ => Some(occurrence.unwrap_or_else(|| now.date())),
        };
        if let Some(day) = occurrence {
            if self.occurrence_status(id, day).await?.as_deref() == Some("completed") {
                return Err(Error::Invalid(
                    "that occurrence is already completed".into(),
                ));
            }
        }
        let previous = original.estimate_minutes;
        let mut task = original;
        let recorded_actual = if let Some(actual) = actual_minutes {
            let actual = clean_minutes(actual, "actual minutes")?;
            task.estimate_minutes = learn_duration(previous, actual);
            actual
        } else {
            previous
        };
        task.defer_until = None;
        task.snooze_until = None;
        task.updated_at = now;
        if task.recurrence == Recurrence::None {
            task.status = TaskStatus::Completed;
            task.completed_at = Some(now);
            task.flagged = false;
        }
        self.save_task_with_deps(&task, now).await?;
        if let Some(day) = occurrence {
            self.upsert_occurrence(id, day, "completed").await?;
        }
        self.insert_history(crate::repo::HistoryNote {
            task_id: id,
            occurrence,
            action: "completed",
            estimate: Some(previous),
            actual: Some(recorded_actual),
            note: "",
            at: now,
        })
        .await?;
        self.refresh(now).await?;
        let task = self.get_task(id).await?;
        Ok(Completion {
            estimate_minutes: task.estimate_minutes,
            previous_estimate_minutes: previous,
            next_block: self.next_block(id, now).await?,
            task,
        })
    }

    pub async fn skip(&self, id: Uuid, now: NaiveDateTime) -> Result<ActionResult, Error> {
        let mut task = self.require_open(id).await?;
        let settings = self.load_settings().await?;
        task.skip_count += 1;
        task.flagged = task.skip_count >= settings.skip_flag_threshold;
        // An hour from now, so a skip leaves the slot the task was just sitting in.
        task.defer_until = Some(now + Duration::minutes(60));
        task.snooze_until = None;
        task.updated_at = now;
        self.save_task_with_deps(&task, now).await?;
        self.insert_history(crate::repo::HistoryNote {
            task_id: id,
            occurrence: None,
            action: "skipped",
            estimate: Some(task.estimate_minutes),
            actual: None,
            note: "",
            at: now,
        })
        .await?;
        self.refresh(now).await?;
        self.action_result(id, now).await
    }

    pub async fn snooze(
        &self,
        id: Uuid,
        until: NaiveDateTime,
        now: NaiveDateTime,
    ) -> Result<ActionResult, Error> {
        if until <= now {
            return Err(Error::Invalid("snooze time must be in the future".into()));
        }
        let mut task = self.require_open(id).await?;
        task.snooze_until = Some(until);
        task.defer_until = None;
        task.updated_at = now;
        self.save_task_with_deps(&task, now).await?;
        self.insert_history(crate::repo::HistoryNote {
            task_id: id,
            occurrence: None,
            action: "snoozed",
            estimate: Some(task.estimate_minutes),
            actual: None,
            note: "",
            at: now,
        })
        .await?;
        self.refresh(now).await?;
        self.action_result(id, now).await
    }

    pub async fn windows(&self) -> Result<Vec<Window>, Error> {
        self.load_windows().await
    }

    pub async fn set_windows(
        &self,
        windows: Vec<NewWindow>,
        now: NaiveDateTime,
    ) -> Result<Vec<Window>, Error> {
        let windows = validate_windows(windows)?;
        self.replace_windows(&windows, now).await?;
        self.refresh(now).await?;
        self.load_windows().await
    }

    /// Replace the hours for one weekday and leave the others alone.
    /// `None` clears that day.
    pub async fn set_weekday(
        &self,
        weekday: u8,
        window: Option<NewWindow>,
        now: NaiveDateTime,
    ) -> Result<Vec<Window>, Error> {
        if weekday > 6 {
            return Err(Error::Invalid(
                "day must be mon..sun or 0..6, with Monday as 0".into(),
            ));
        }
        let existing = self.load_windows().await?;
        let mut next: Vec<NewWindow> = existing
            .into_iter()
            .filter(|item| item.weekday != weekday)
            .map(|item| NewWindow {
                weekday: item.weekday,
                start_minute: item.start_minute,
                end_minute: item.end_minute,
                label: item.label,
            })
            .collect();
        if let Some(window) = window {
            next.push(window);
        }
        self.set_windows(next, now).await
    }

    pub async fn add_block(
        &self,
        input: NewTimeBlock,
        now: NaiveDateTime,
    ) -> Result<TimeBlock, Error> {
        if input.ends_at <= input.starts_at {
            return Err(Error::Invalid("block end must be after the start".into()));
        }
        let block = TimeBlock {
            id: Uuid::new_v4(),
            kind: input.kind,
            starts_at: input.starts_at,
            ends_at: input.ends_at,
            label: clean_label(&input.label)?,
            created_at: now,
        };
        self.insert_block(&block, now).await?;
        self.refresh(now).await?;
        Ok(block)
    }

    pub async fn list_blocks(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<TimeBlock>, Error> {
        self.list_blocks_between(start_of_day(start), start_of_day(end) + Duration::days(1))
            .await
    }

    pub async fn delete_block(&self, id: Uuid, now: NaiveDateTime) -> Result<(), Error> {
        if !self.delete_block_row(id, now).await? {
            return Err(Error::NotFound);
        }
        self.refresh(now).await?;
        Ok(())
    }

    pub async fn settings(&self) -> Result<Settings, Error> {
        self.load_settings().await
    }

    pub async fn update_settings(
        &self,
        patch: SettingsPatch,
        now: NaiveDateTime,
    ) -> Result<Settings, Error> {
        let mut settings = self.load_settings().await?;
        if let Some(buffer) = patch.buffer_minutes {
            if !(0..=180).contains(&buffer) {
                return Err(Error::Invalid(
                    "buffer must be between 0 and 180 minutes".into(),
                ));
            }
            settings.buffer_minutes = buffer;
        }
        if let Some(max_session) = patch.max_session_minutes {
            if !(15..=720).contains(&max_session) {
                return Err(Error::Invalid(
                    "max session must be between 15 and 720 minutes".into(),
                ));
            }
            settings.max_session_minutes = max_session;
        }
        if let Some(threshold) = patch.skip_flag_threshold {
            if !(1..=100).contains(&threshold) {
                return Err(Error::Invalid(
                    "skip flag threshold must be between 1 and 100".into(),
                ));
            }
            settings.skip_flag_threshold = threshold;
        }
        self.save_settings(&settings, now).await?;
        self.refresh(now).await?;
        Ok(settings)
    }

    /// Replace the stored plan with exactly this inclusive range.
    pub async fn generate(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        now: NaiveDateTime,
    ) -> Result<Plan, Error> {
        self.check_range(start, end)?;
        let tasks = self
            .fetch_tasks(&TaskFilter {
                status: Some("open".into()),
                ..TaskFilter::default()
            })
            .await?;
        let completed = self.completed_occurrences().await?;
        let settings = self.load_settings().await?;
        let windows = self.load_windows().await?;
        let blocks = self
            .list_blocks_between(start_of_day(start), start_of_day(end) + Duration::days(1))
            .await?;
        let items = expand_tasks(&tasks, &completed, start, end, now);
        let slots = build_slots(start, end, now, &weekly(&windows), &calendar(&blocks));
        let output = schedule(&ScheduleRequest {
            now,
            slots,
            items,
            config: EngineConfig {
                buffer_minutes: settings.buffer_minutes,
                max_session_minutes: settings.max_session_minutes,
                skip_flag_threshold: settings.skip_flag_threshold,
            },
        });
        let saved = output
            .blocks
            .iter()
            .map(|block| SavedBlock {
                task_id: block.task_id,
                occurrence_date: block.occurrence_date,
                start: block.start,
                end: block.end,
                minutes: block.minutes,
            })
            .collect::<Vec<_>>();
        self.write_plan(start, end, now, &saved, &output.risks, &output.unscheduled)
            .await?;
        self.materialize(start, end, now, now).await
    }

    /// Return a plan covering `start..=end`, rebuilding when the stored plan
    /// is missing, stale, or was asked to refresh.
    ///
    /// A rebuild keeps any already stored days that sit in the future, so
    /// opening Today does not throw away a week that was just planned.
    pub async fn ensure_plan(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        now: NaiveDateTime,
        refresh: bool,
    ) -> Result<Plan, Error> {
        self.check_range(start, end)?;
        let meta = self.plan_meta().await?;
        let changed = self.changed_at().await?;
        let fresh = match (&meta, changed) {
            (Some(meta), Some(changed)) => changed <= meta.generated_at,
            (Some(_), None) => true,
            _ => false,
        };
        let covers = meta
            .as_ref()
            .is_some_and(|meta| meta.range_start <= start && meta.range_end >= end);
        if covers && fresh && !refresh {
            let meta = meta.expect("covers implies meta");
            let plan = self
                .materialize(meta.range_start, meta.range_end, meta.generated_at, now)
                .await?;
            return Ok(clip(plan, start, end));
        }
        let gen_start = meta
            .as_ref()
            .map(|meta| meta.range_start.min(start))
            .unwrap_or(start)
            .max(now.date());
        let gen_end = meta
            .as_ref()
            .map(|meta| meta.range_end.max(end))
            .unwrap_or(end);
        let gen_start = gen_start.min(gen_end);
        let plan = self.generate(gen_start, gen_end, now).await?;
        Ok(clip(plan, start, end))
    }

    pub async fn overdue(&self, now: NaiveDateTime) -> Result<Vec<OverdueItem>, Error> {
        let tasks = self
            .fetch_tasks(&TaskFilter {
                status: Some("open".into()),
                ..TaskFilter::default()
            })
            .await?;
        let mut overdue = Vec::new();
        for task in tasks {
            if task.snooze_until.is_some_and(|until| until > now) {
                continue;
            }
            if task.recurrence == Recurrence::None {
                if task.deadline.is_some_and(|deadline| deadline < now) {
                    overdue.push(OverdueItem {
                        task,
                        missed_dates: Vec::new(),
                    });
                }
            } else {
                let done = self.completed_dates_for(task.id).await?;
                let missed = missed_occurrence_dates(&task, now.date(), &done, 7);
                if !missed.is_empty() {
                    overdue.push(OverdueItem {
                        missed_dates: missed,
                        task,
                    });
                }
            }
        }
        Ok(overdue)
    }

    pub async fn at_risk(&self, now: NaiveDateTime) -> Result<Vec<Risk>, Error> {
        let (start, end) = rest_of_week(now.date());
        let plan = self.ensure_plan(start, end, now, false).await?;
        Ok(plan.risks)
    }

    pub async fn history(
        &self,
        task_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<HistoryEntry>, Error> {
        let limit = limit.clamp(1, 500);
        self.list_history(task_id, limit).await
    }

    pub async fn next_block(
        &self,
        task_id: Uuid,
        now: NaiveDateTime,
    ) -> Result<Option<NextBlock>, Error> {
        Ok(self
            .next_block_for(task_id, now)
            .await?
            .map(|(starts_at, ends_at, minutes)| NextBlock {
                starts_at,
                ends_at,
                minutes,
            }))
    }

    async fn require_open(&self, id: Uuid) -> Result<Task, Error> {
        let task = self.get_task(id).await?;
        if task.status != TaskStatus::Open {
            return Err(Error::Invalid("task is already completed".into()));
        }
        Ok(task)
    }

    async fn action_result(&self, id: Uuid, now: NaiveDateTime) -> Result<ActionResult, Error> {
        Ok(ActionResult {
            next_block: self.next_block(id, now).await?,
            task: self.get_task(id).await?,
        })
    }

    async fn refresh(&self, now: NaiveDateTime) -> Result<(), Error> {
        let today = now.date();
        let (_, sunday) = rest_of_week(today);
        let mut end = sunday;
        if let Some(meta) = self.plan_meta().await? {
            if meta.range_end > end {
                end = meta.range_end;
            }
        }
        self.generate(today, end, now).await?;
        Ok(())
    }

    fn prepare_new(&self, input: NewTask, now: NaiveDateTime) -> Result<Task, Error> {
        let anchor = input.anchor_date.unwrap_or_else(|| {
            input
                .deadline
                .map(|deadline| deadline.date())
                .unwrap_or_else(|| now.date())
        });
        Ok(Task {
            id: Uuid::new_v4(),
            title: clean_title(&input.title)?,
            notes: clean_notes(&input.notes)?,
            priority: clean_priority(input.priority)?,
            deadline: input.deadline,
            estimate_minutes: clean_minutes(input.estimate_minutes, "estimate")?,
            initial_estimate_minutes: clean_minutes(input.estimate_minutes, "estimate")?,
            status: TaskStatus::Open,
            recurrence: input.recurrence,
            recurrence_interval: clean_interval(input.recurrence_interval)?,
            anchor_date: anchor,
            source: normalize_source(&input.source)?,
            tags: normalize_tags(&input.tags)?,
            depends_on: input.depends_on,
            snooze_until: None,
            defer_until: None,
            skip_count: 0,
            flagged: false,
            created_at: now,
            updated_at: now,
            completed_at: None,
        })
    }

    async fn ensure_dependencies(&self, id: Uuid, deps: &[Uuid]) -> Result<(), Error> {
        if deps.contains(&id) {
            return Err(Error::Invalid("a task cannot depend on itself".into()));
        }
        let tasks = self.fetch_tasks(&TaskFilter::default()).await?;
        let edges = self.dependency_edges().await?;
        for dep in deps {
            let Some(other) = tasks.iter().find(|task| task.id == *dep) else {
                return Err(Error::Invalid("dependency was not found".into()));
            };
            if other.recurrence != Recurrence::None {
                return Err(Error::Invalid(
                    "dependencies must be one-off tasks, not repeating ones".into(),
                ));
            }
        }
        if creates_cycle(&edges, id, deps) {
            return Err(Error::Conflict(
                "those dependencies would create a cycle".into(),
            ));
        }
        Ok(())
    }

    fn check_range(&self, start: NaiveDate, end: NaiveDate) -> Result<(), Error> {
        if end < start {
            return Err(Error::Invalid("end is before start".into()));
        }
        if (end - start).num_days() > 62 {
            return Err(Error::Invalid("a plan can cover at most 63 days".into()));
        }
        Ok(())
    }

    async fn materialize(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        generated_at: NaiveDateTime,
        now: NaiveDateTime,
    ) -> Result<Plan, Error> {
        let stored = self.read_plan_blocks(start, end).await?;
        let risks = self.read_risks().await?;
        let unscheduled = self.read_unscheduled().await?;
        let edges = self.dependency_edges().await?;
        let settings = self.load_settings().await?;
        let windows = self.load_windows().await?;
        let calendar_blocks = self
            .list_blocks_between(start_of_day(start), start_of_day(end) + Duration::days(1))
            .await?;
        let slots = build_slots(
            start,
            end,
            now,
            &weekly(&windows),
            &calendar(&calendar_blocks),
        );
        let occupied = stored
            .iter()
            .filter(|block| block.end > now)
            .map(|block| (block.start.max(now), block.end))
            .collect::<Vec<_>>();
        let leftover =
            crate::scheduler::subtract_occupied(slots, &occupied, settings.buffer_minutes);
        let mut days = Vec::new();
        each_date(start, end, |date| {
            let blocks = stored
                .iter()
                .filter(|block| block.start.date() == date)
                .map(|block| to_plan_block(block, &edges))
                .collect();
            let gaps = leftover
                .iter()
                .filter(|window| window.start.date() == date)
                .filter(|window| (window.end - window.start).num_minutes() >= 5)
                .map(|window| Gap {
                    start: window.start,
                    end: window.end,
                })
                .collect();
            days.push(PlanDay { date, blocks, gaps });
        });
        Ok(Plan {
            range_start: start,
            range_end: end,
            generated_at,
            days,
            risks,
            unscheduled,
        })
    }
}

fn apply_patch(task: &mut Task, patch: TaskPatch) -> Result<(), Error> {
    if let Field::Set(title) = patch.title {
        task.title = clean_title(&title)?;
    }
    if let Field::Set(notes) = patch.notes {
        task.notes = clean_notes(&notes)?;
    }
    if let Field::Set(priority) = patch.priority {
        task.priority = clean_priority(priority)?;
    }
    match patch.deadline {
        DatePatch::Keep => {}
        DatePatch::Clear => task.deadline = None,
        DatePatch::Set(deadline) => task.deadline = Some(deadline),
    }
    if let Field::Set(minutes) = patch.estimate_minutes {
        let minutes = clean_minutes(minutes, "estimate")?;
        task.estimate_minutes = minutes;
        // Editing the estimate by hand is a correction, not a learned update.
        // The original stays so the history of the guess is still visible.
    }
    if let Field::Set(recurrence) = patch.recurrence {
        task.recurrence = recurrence;
    }
    if let Field::Set(interval) = patch.recurrence_interval {
        task.recurrence_interval = clean_interval(interval)?;
    }
    if let Field::Set(anchor) = patch.anchor_date {
        task.anchor_date = anchor;
    }
    if let Field::Set(source) = patch.source {
        task.source = normalize_source(&source)?;
    }
    if let Field::Set(tags) = patch.tags {
        task.tags = normalize_tags(&tags)?;
    }
    if let Field::Set(depends_on) = patch.depends_on {
        task.depends_on = depends_on;
    }
    if patch.clear_flag {
        task.flagged = false;
        task.skip_count = 0;
    }
    Ok(())
}

fn validate_windows(windows: Vec<NewWindow>) -> Result<Vec<NewWindow>, Error> {
    for window in &windows {
        if window.weekday > 6 {
            return Err(Error::Invalid(
                "weekday must be 0 (Monday) through 6 (Sunday)".into(),
            ));
        }
        if window.start_minute >= 1440
            || window.end_minute == 0
            || window.end_minute > 1440
            || window.end_minute <= window.start_minute
        {
            return Err(Error::Invalid(
                "hours need an end time after the start, within the same day".into(),
            ));
        }
    }
    Ok(windows)
}

fn weekly(windows: &[Window]) -> Vec<WeeklyWindow> {
    windows
        .iter()
        .map(|window| WeeklyWindow {
            weekday: window.weekday,
            start_minute: window.start_minute,
            end_minute: window.end_minute,
        })
        .collect()
}

fn calendar(blocks: &[TimeBlock]) -> Vec<CalendarBlock> {
    blocks
        .iter()
        .map(|block| CalendarBlock {
            kind: match block.kind {
                crate::models::BlockKind::Blocked => crate::scheduler::BlockKind::Blocked,
                crate::models::BlockKind::Available => crate::scheduler::BlockKind::Available,
            },
            start: block.starts_at,
            end: block.ends_at,
        })
        .collect()
}

fn to_plan_block(block: &StoredBlock, edges: &HashMap<Uuid, Vec<Uuid>>) -> PlanBlock {
    PlanBlock {
        id: block.id,
        task_id: block.task_id,
        occurrence_date: block.occurrence_date,
        title: block.title.clone(),
        start: block.start,
        end: block.end,
        minutes: block.minutes,
        priority: block.priority,
        source: block.source.clone(),
        tags: block.tags.clone(),
        deadline: block.deadline,
        estimate_minutes: block.estimate_minutes,
        initial_estimate_minutes: block.initial_estimate_minutes,
        notes: block.notes.clone(),
        flagged: block.flagged,
        skip_count: block.skip_count,
        depends_on: edges.get(&block.task_id).cloned().unwrap_or_default(),
    }
}

fn clip(mut plan: Plan, start: NaiveDate, end: NaiveDate) -> Plan {
    plan.days.retain(|day| day.date >= start && day.date <= end);
    plan.risks
        .retain(|risk| occurrence_in_view(risk.occurrence_date, start, end));
    plan.unscheduled
        .retain(|item| occurrence_in_view(item.occurrence_date, start, end));
    plan.range_start = start;
    plan.range_end = end;
    plan
}

fn occurrence_in_view(occurrence: Option<NaiveDate>, start: NaiveDate, end: NaiveDate) -> bool {
    match occurrence {
        Some(day) => day >= start && day <= end,
        None => true,
    }
}

fn creates_cycle(edges: &HashMap<Uuid, Vec<Uuid>>, id: Uuid, new_deps: &[Uuid]) -> bool {
    let mut graph = edges.clone();
    graph.insert(id, new_deps.to_vec());
    let mut stack: Vec<Uuid> = new_deps.to_vec();
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if node == id {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        if let Some(next) = graph.get(&node) {
            stack.extend(next.iter().copied());
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::creates_cycle;
    use std::collections::HashMap;
    use uuid::Uuid;

    #[test]
    fn detects_a_dependency_cycle() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let c = Uuid::from_u128(3);
        let mut edges = HashMap::new();
        edges.insert(a, vec![b]);
        edges.insert(b, vec![c]);
        assert!(creates_cycle(&edges, c, &[a]));
        assert!(!creates_cycle(&edges, a, &[b]));
    }
}
