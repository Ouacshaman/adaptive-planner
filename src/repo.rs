use std::collections::{HashMap, HashSet};

use chrono::{NaiveDate, NaiveDateTime};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use uuid::Uuid;

use crate::error::Error;
use crate::models::{
    BlockKind, HistoryEntry, NewWindow, Recurrence, Settings, Task, TaskFilter, TaskStatus,
    TimeBlock, Window,
};
use crate::planner::Planner;
use crate::scheduler::{Risk, RiskReason, Unscheduled};
use crate::time::{format_date, format_dt, parse_date, parse_datetime};

const TASK_COLUMNS: &str = "id, title, notes, priority, deadline, estimate_minutes, initial_estimate_minutes, status, recurrence, recurrence_interval, anchor_date, source, tags, snooze_until, defer_until, skip_count, flagged, created_at, updated_at, completed_at";

pub(crate) struct PlanMeta {
    pub range_start: NaiveDate,
    pub range_end: NaiveDate,
    pub generated_at: NaiveDateTime,
}

pub(crate) struct StoredBlock {
    pub id: Uuid,
    pub task_id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub minutes: i32,
    pub title: String,
    pub priority: i32,
    pub source: String,
    pub tags: Vec<String>,
    pub deadline: Option<NaiveDateTime>,
    pub estimate_minutes: i32,
    pub initial_estimate_minutes: i32,
    pub notes: String,
    pub flagged: bool,
    pub skip_count: i32,
}

pub(crate) struct HistoryNote<'a> {
    pub task_id: Uuid,
    pub occurrence: Option<NaiveDate>,
    pub action: &'a str,
    pub estimate: Option<i32>,
    pub actual: Option<i32>,
    pub note: &'a str,
    pub at: NaiveDateTime,
}

pub(crate) struct SavedBlock {
    pub task_id: Uuid,
    pub occurrence_date: Option<NaiveDate>,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub minutes: i32,
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: String,
    title: String,
    notes: String,
    priority: i64,
    deadline: Option<String>,
    estimate_minutes: i64,
    initial_estimate_minutes: i64,
    status: String,
    recurrence: String,
    recurrence_interval: i64,
    anchor_date: String,
    source: String,
    tags: String,
    snooze_until: Option<String>,
    defer_until: Option<String>,
    skip_count: i64,
    flagged: i64,
    created_at: String,
    updated_at: String,
    completed_at: Option<String>,
}

fn bad_row(detail: &str) -> Error {
    Error::Database(sqlx::Error::Protocol(detail.to_string()))
}

fn parse_id(value: &str) -> Result<Uuid, Error> {
    Uuid::parse_str(value).map_err(|_| bad_row("stored task id is not a uuid"))
}

fn parse_stored_dt(value: &str) -> Result<NaiveDateTime, Error> {
    parse_datetime(value).map_err(|_| bad_row("stored timestamp is unreadable"))
}

fn parse_stored_date(value: &str) -> Result<NaiveDate, Error> {
    parse_date(value).map_err(|_| bad_row("stored date is unreadable"))
}

fn tags_to_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

fn tags_from_json(value: &str) -> Vec<String> {
    serde_json::from_str(value).unwrap_or_default()
}

fn task_from_row(row: TaskRow, depends_on: Vec<Uuid>) -> Result<Task, Error> {
    Ok(Task {
        id: parse_id(&row.id)?,
        title: row.title,
        notes: row.notes,
        priority: row.priority as i32,
        deadline: row.deadline.as_deref().map(parse_stored_dt).transpose()?,
        estimate_minutes: row.estimate_minutes as i32,
        initial_estimate_minutes: row.initial_estimate_minutes as i32,
        status: TaskStatus::parse(&row.status).map_err(|_| bad_row("stored status is invalid"))?,
        recurrence: Recurrence::parse(&row.recurrence)
            .map_err(|_| bad_row("stored recurrence is invalid"))?,
        recurrence_interval: row.recurrence_interval as i32,
        anchor_date: parse_stored_date(&row.anchor_date)?,
        source: row.source,
        tags: tags_from_json(&row.tags),
        depends_on,
        snooze_until: row
            .snooze_until
            .as_deref()
            .map(parse_stored_dt)
            .transpose()?,
        defer_until: row
            .defer_until
            .as_deref()
            .map(parse_stored_dt)
            .transpose()?,
        skip_count: row.skip_count as i32,
        flagged: row.flagged != 0,
        created_at: parse_stored_dt(&row.created_at)?,
        updated_at: parse_stored_dt(&row.updated_at)?,
        completed_at: row
            .completed_at
            .as_deref()
            .map(parse_stored_dt)
            .transpose()?,
    })
}

impl Planner {
    pub(crate) async fn dependency_edges(&self) -> Result<HashMap<Uuid, Vec<Uuid>>, Error> {
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT task_id, depends_on_id FROM task_dependencies",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut edges: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for (task_id, depends_on) in rows {
            edges
                .entry(parse_id(&task_id)?)
                .or_default()
                .push(parse_id(&depends_on)?);
        }
        Ok(edges)
    }

    pub(crate) async fn fetch_tasks(&self, filter: &TaskFilter) -> Result<Vec<Task>, Error> {
        let rows = sqlx::query_as::<_, TaskRow>(&format!(
            "SELECT {TASK_COLUMNS} FROM tasks ORDER BY deadline IS NULL, deadline, priority DESC, created_at"
        ))
        .fetch_all(&self.pool)
        .await?;
        let edges = self.dependency_edges().await?;
        let mut tasks = Vec::new();
        for row in rows {
            let id = parse_id(&row.id)?;
            let deps = edges.get(&id).cloned().unwrap_or_default();
            let task = task_from_row(row, deps)?;
            if let Some(status) = &filter.status {
                if task.status.as_str() != status {
                    continue;
                }
            }
            if let Some(source) = &filter.source {
                if !task.source.eq_ignore_ascii_case(source) {
                    continue;
                }
            }
            if let Some(tag) = &filter.tag {
                let tag = tag.trim().to_ascii_lowercase();
                if !task.tags.iter().any(|have| have == &tag) {
                    continue;
                }
            }
            if let Some(query) = &filter.query {
                let query = query.to_ascii_lowercase();
                let haystack = format!("{} {}", task.title, task.notes).to_ascii_lowercase();
                if !haystack.contains(&query) {
                    continue;
                }
            }
            tasks.push(task);
        }
        Ok(tasks)
    }

    pub(crate) async fn fetch_task(&self, id: Uuid) -> Result<Option<Task>, Error> {
        let row =
            sqlx::query_as::<_, TaskRow>(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?"))
                .bind(id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let edges = self.dependency_edges().await?;
        let deps = edges.get(&id).cloned().unwrap_or_default();
        Ok(Some(task_from_row(row, deps)?))
    }

    pub(crate) async fn all_ids(&self) -> Result<Vec<Uuid>, Error> {
        let rows = sqlx::query_as::<_, (String,)>("SELECT id FROM tasks")
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(|(id,)| parse_id(&id)).collect()
    }

    pub(crate) async fn save_task_with_deps(
        &self,
        task: &Task,
        now: NaiveDateTime,
    ) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO tasks (
                id, title, notes, priority, deadline, estimate_minutes, initial_estimate_minutes,
                status, recurrence, recurrence_interval, anchor_date, source, tags,
                snooze_until, defer_until, skip_count, flagged, created_at, updated_at, completed_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                notes = excluded.notes,
                priority = excluded.priority,
                deadline = excluded.deadline,
                estimate_minutes = excluded.estimate_minutes,
                initial_estimate_minutes = excluded.initial_estimate_minutes,
                status = excluded.status,
                recurrence = excluded.recurrence,
                recurrence_interval = excluded.recurrence_interval,
                anchor_date = excluded.anchor_date,
                source = excluded.source,
                tags = excluded.tags,
                snooze_until = excluded.snooze_until,
                defer_until = excluded.defer_until,
                skip_count = excluded.skip_count,
                flagged = excluded.flagged,
                updated_at = excluded.updated_at,
                completed_at = excluded.completed_at",
        )
        .bind(task.id.to_string())
        .bind(&task.title)
        .bind(&task.notes)
        .bind(task.priority)
        .bind(task.deadline.map(format_dt))
        .bind(task.estimate_minutes)
        .bind(task.initial_estimate_minutes)
        .bind(task.status.as_str())
        .bind(task.recurrence.as_str())
        .bind(task.recurrence_interval)
        .bind(format_date(task.anchor_date))
        .bind(&task.source)
        .bind(tags_to_json(&task.tags))
        .bind(task.snooze_until.map(format_dt))
        .bind(task.defer_until.map(format_dt))
        .bind(task.skip_count)
        .bind(i32::from(task.flagged))
        .bind(format_dt(task.created_at))
        .bind(format_dt(task.updated_at))
        .bind(task.completed_at.map(format_dt))
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM task_dependencies WHERE task_id = ?")
            .bind(task.id.to_string())
            .execute(&mut *tx)
            .await?;
        for dep in &task.depends_on {
            sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
                .bind(task.id.to_string())
                .bind(dep.to_string())
                .execute(&mut *tx)
                .await?;
        }
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn delete_task_row(
        &self,
        id: Uuid,
        now: NaiveDateTime,
    ) -> Result<bool, Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("DELETE FROM tasks WHERE id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub(crate) async fn insert_history(&self, entry: HistoryNote<'_>) -> Result<(), Error> {
        sqlx::query(
            "INSERT INTO history (
                id, task_id, occurrence_date, action, estimate_minutes, actual_minutes, note, at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(entry.task_id.to_string())
        .bind(entry.occurrence.map(format_date))
        .bind(entry.action)
        .bind(entry.estimate)
        .bind(entry.actual)
        .bind(entry.note)
        .bind(format_dt(entry.at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn upsert_occurrence(
        &self,
        task_id: Uuid,
        day: NaiveDate,
        status: &str,
    ) -> Result<(), Error> {
        sqlx::query(
            "INSERT INTO occurrences (task_id, occurrence_date, status) VALUES (?, ?, ?)
             ON CONFLICT(task_id, occurrence_date) DO UPDATE SET status = excluded.status",
        )
        .bind(task_id.to_string())
        .bind(format_date(day))
        .bind(status)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn occurrence_status(
        &self,
        task_id: Uuid,
        day: NaiveDate,
    ) -> Result<Option<String>, Error> {
        let row = sqlx::query_as::<_, (String,)>(
            "SELECT status FROM occurrences WHERE task_id = ? AND occurrence_date = ?",
        )
        .bind(task_id.to_string())
        .bind(format_date(day))
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(status,)| status))
    }

    pub(crate) async fn completed_occurrences(&self) -> Result<HashSet<(Uuid, NaiveDate)>, Error> {
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT task_id, occurrence_date FROM occurrences WHERE status = 'completed'",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut done = HashSet::new();
        for (task_id, day) in rows {
            done.insert((parse_id(&task_id)?, parse_stored_date(&day)?));
        }
        Ok(done)
    }

    pub(crate) async fn completed_dates_for(
        &self,
        task_id: Uuid,
    ) -> Result<HashSet<NaiveDate>, Error> {
        let rows = sqlx::query_as::<_, (String,)>(
            "SELECT occurrence_date FROM occurrences WHERE task_id = ? AND status = 'completed'",
        )
        .bind(task_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(day,)| parse_stored_date(&day))
            .collect()
    }

    pub(crate) async fn list_history(
        &self,
        task_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<HistoryEntry>, Error> {
        let rows = if let Some(task_id) = task_id {
            sqlx::query(
                "SELECT h.id, h.task_id, t.title, h.occurrence_date, h.action, h.estimate_minutes,
                        h.actual_minutes, h.note, h.at, t.source, t.priority
                 FROM history h JOIN tasks t ON t.id = h.task_id
                 WHERE h.task_id = ?
                 ORDER BY h.at DESC LIMIT ?",
            )
            .bind(task_id.to_string())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT h.id, h.task_id, t.title, h.occurrence_date, h.action, h.estimate_minutes,
                        h.actual_minutes, h.note, h.at, t.source, t.priority
                 FROM history h JOIN tasks t ON t.id = h.task_id
                 ORDER BY h.at DESC LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        rows.iter().map(history_from_row).collect()
    }

    pub(crate) async fn load_windows(&self) -> Result<Vec<Window>, Error> {
        let rows = sqlx::query(
            "SELECT id, weekday, start_minute, end_minute, label
             FROM availability_windows ORDER BY weekday, start_minute",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(Window {
                    id: parse_id(row.try_get("id")?)?,
                    weekday: row.try_get::<i64, _>("weekday")? as u8,
                    start_minute: row.try_get::<i64, _>("start_minute")? as u16,
                    end_minute: row.try_get::<i64, _>("end_minute")? as u16,
                    label: row.try_get("label")?,
                })
            })
            .collect()
    }

    pub(crate) async fn replace_windows(
        &self,
        windows: &[NewWindow],
        now: NaiveDateTime,
    ) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM availability_windows")
            .execute(&mut *tx)
            .await?;
        for window in windows {
            sqlx::query(
                "INSERT INTO availability_windows (id, weekday, start_minute, end_minute, label)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(i32::from(window.weekday))
            .bind(i32::from(window.start_minute))
            .bind(i32::from(window.end_minute))
            .bind(&window.label)
            .execute(&mut *tx)
            .await?;
        }
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn insert_block(
        &self,
        block: &TimeBlock,
        now: NaiveDateTime,
    ) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO time_blocks (id, kind, starts_at, ends_at, label, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(block.id.to_string())
        .bind(block.kind.as_str())
        .bind(format_dt(block.starts_at))
        .bind(format_dt(block.ends_at))
        .bind(&block.label)
        .bind(format_dt(block.created_at))
        .execute(&mut *tx)
        .await?;
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn list_blocks_between(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
    ) -> Result<Vec<TimeBlock>, Error> {
        let rows = sqlx::query(
            "SELECT id, kind, starts_at, ends_at, label, created_at FROM time_blocks
             WHERE starts_at < ? AND ends_at > ?
             ORDER BY starts_at",
        )
        .bind(format_dt(end))
        .bind(format_dt(start))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let kind: String = row.try_get("kind")?;
                Ok(TimeBlock {
                    id: parse_id(row.try_get("id")?)?,
                    kind: BlockKind::parse(&kind).map_err(|_| bad_row("stored block kind"))?,
                    starts_at: parse_stored_dt(row.try_get("starts_at")?)?,
                    ends_at: parse_stored_dt(row.try_get("ends_at")?)?,
                    label: row.try_get("label")?,
                    created_at: parse_stored_dt(row.try_get("created_at")?)?,
                })
            })
            .collect()
    }

    pub(crate) async fn delete_block_row(
        &self,
        id: Uuid,
        now: NaiveDateTime,
    ) -> Result<bool, Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("DELETE FROM time_blocks WHERE id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub(crate) async fn load_settings(&self) -> Result<Settings, Error> {
        let rows = sqlx::query_as::<_, (String, String)>("SELECT key, value FROM settings")
            .fetch_all(&self.pool)
            .await?;
        let mut settings = Settings::default();
        for (key, value) in rows {
            match key.as_str() {
                "buffer_minutes" => {
                    if let Ok(parsed) = value.parse() {
                        settings.buffer_minutes = parsed;
                    }
                }
                "max_session_minutes" => {
                    if let Ok(parsed) = value.parse() {
                        settings.max_session_minutes = parsed;
                    }
                }
                "skip_flag_threshold" => {
                    if let Ok(parsed) = value.parse() {
                        settings.skip_flag_threshold = parsed;
                    }
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    pub(crate) async fn save_settings(
        &self,
        settings: &Settings,
        now: NaiveDateTime,
    ) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        for (key, value) in [
            ("buffer_minutes", settings.buffer_minutes.to_string()),
            (
                "max_session_minutes",
                settings.max_session_minutes.to_string(),
            ),
            (
                "skip_flag_threshold",
                settings.skip_flag_threshold.to_string(),
            ),
        ] {
            sqlx::query(
                "INSERT INTO settings (key, value) VALUES (?, ?)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )
            .bind(key)
            .bind(value)
            .execute(&mut *tx)
            .await?;
        }
        mark_changed_tx(&mut tx, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn changed_at(&self) -> Result<Option<NaiveDateTime>, Error> {
        let row =
            sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'changed_at'")
                .fetch_optional(&self.pool)
                .await?;
        row.map(|(value,)| parse_stored_dt(&value)).transpose()
    }

    pub(crate) async fn plan_meta(&self) -> Result<Option<PlanMeta>, Error> {
        let row =
            sqlx::query("SELECT range_start, range_end, generated_at FROM plan_meta WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(PlanMeta {
            range_start: parse_stored_date(row.try_get("range_start")?)?,
            range_end: parse_stored_date(row.try_get("range_end")?)?,
            generated_at: parse_stored_dt(row.try_get("generated_at")?)?,
        }))
    }

    pub(crate) async fn write_plan(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        generated_at: NaiveDateTime,
        blocks: &[SavedBlock],
        risks: &[Risk],
        unscheduled: &[Unscheduled],
    ) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM plan_blocks")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM risks").execute(&mut *tx).await?;
        sqlx::query("DELETE FROM unscheduled")
            .execute(&mut *tx)
            .await?;
        for block in blocks {
            sqlx::query(
                "INSERT INTO plan_blocks (
                    id, task_id, occurrence_date, starts_at, ends_at, minutes, created_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(block.task_id.to_string())
            .bind(block.occurrence_date.map(format_date))
            .bind(format_dt(block.start))
            .bind(format_dt(block.end))
            .bind(block.minutes)
            .bind(format_dt(generated_at))
            .execute(&mut *tx)
            .await?;
        }
        for risk in risks {
            sqlx::query(
                "INSERT INTO risks (id, task_id, occurrence_date, title, reason, detail)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(risk.task_id.to_string())
            .bind(risk.occurrence_date.map(format_date))
            .bind(&risk.title)
            .bind(risk.reason.as_str())
            .bind(&risk.detail)
            .execute(&mut *tx)
            .await?;
        }
        for item in unscheduled {
            sqlx::query(
                "INSERT INTO unscheduled (
                    id, task_id, occurrence_date, title, remaining_minutes, reason
                 ) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(item.task_id.to_string())
            .bind(item.occurrence_date.map(format_date))
            .bind(&item.title)
            .bind(item.remaining_minutes)
            .bind(item.reason.as_str())
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO plan_meta (id, range_start, range_end, generated_at) VALUES (1, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                range_start = excluded.range_start,
                range_end = excluded.range_end,
                generated_at = excluded.generated_at",
        )
        .bind(format_date(start))
        .bind(format_date(end))
        .bind(format_dt(generated_at))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn read_plan_blocks(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<StoredBlock>, Error> {
        let rows = sqlx::query(
            "SELECT b.id, b.task_id, b.occurrence_date, b.starts_at, b.ends_at, b.minutes,
                    t.title, t.priority, t.source, t.tags, t.deadline, t.estimate_minutes,
                    t.initial_estimate_minutes, t.notes, t.flagged, t.skip_count
             FROM plan_blocks b JOIN tasks t ON t.id = b.task_id
             WHERE b.starts_at >= ? AND b.starts_at < ?
             ORDER BY b.starts_at",
        )
        .bind(format_dt(crate::time::start_of_day(start)))
        .bind(format_dt(
            crate::time::start_of_day(end) + chrono::Duration::days(1),
        ))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(stored_block).collect()
    }

    pub(crate) async fn read_risks(&self) -> Result<Vec<Risk>, Error> {
        let rows = sqlx::query(
            "SELECT task_id, occurrence_date, title, reason, detail FROM risks ORDER BY title",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut risks = Vec::new();
        for row in &rows {
            let reason: String = row.try_get("reason")?;
            let Some(reason) = RiskReason::parse(&reason) else {
                continue;
            };
            let occurrence: Option<String> = row.try_get("occurrence_date")?;
            risks.push(Risk {
                task_id: parse_id(row.try_get("task_id")?)?,
                occurrence_date: occurrence.as_deref().map(parse_stored_date).transpose()?,
                title: row.try_get("title")?,
                reason,
                detail: row.try_get("detail")?,
            });
        }
        Ok(risks)
    }

    pub(crate) async fn read_unscheduled(&self) -> Result<Vec<Unscheduled>, Error> {
        let rows = sqlx::query(
            "SELECT task_id, occurrence_date, title, remaining_minutes, reason FROM unscheduled",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut items = Vec::new();
        for row in &rows {
            let reason: String = row.try_get("reason")?;
            let Some(reason) = RiskReason::parse(&reason) else {
                continue;
            };
            let occurrence: Option<String> = row.try_get("occurrence_date")?;
            items.push(Unscheduled {
                task_id: parse_id(row.try_get("task_id")?)?,
                occurrence_date: occurrence.as_deref().map(parse_stored_date).transpose()?,
                title: row.try_get("title")?,
                remaining_minutes: row.try_get::<i64, _>("remaining_minutes")? as i32,
                reason,
            });
        }
        Ok(items)
    }

    pub(crate) async fn next_block_for(
        &self,
        task_id: Uuid,
        now: NaiveDateTime,
    ) -> Result<Option<(NaiveDateTime, NaiveDateTime, i32)>, Error> {
        let row = sqlx::query(
            "SELECT starts_at, ends_at, minutes FROM plan_blocks
             WHERE task_id = ? AND ends_at > ?
             ORDER BY starts_at LIMIT 1",
        )
        .bind(task_id.to_string())
        .bind(format_dt(now))
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some((
            parse_stored_dt(row.try_get("starts_at")?)?,
            parse_stored_dt(row.try_get("ends_at")?)?,
            row.try_get::<i64, _>("minutes")? as i32,
        )))
    }
}

async fn mark_changed_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    now: NaiveDateTime,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES ('changed_at', ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(format_dt(now))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn history_from_row(row: &SqliteRow) -> Result<HistoryEntry, Error> {
    let occurrence: Option<String> = row.try_get("occurrence_date")?;
    Ok(HistoryEntry {
        id: parse_id(row.try_get("id")?)?,
        task_id: parse_id(row.try_get("task_id")?)?,
        title: row.try_get("title")?,
        occurrence_date: occurrence.as_deref().map(parse_stored_date).transpose()?,
        action: row.try_get("action")?,
        estimate_minutes: row
            .try_get::<Option<i64>, _>("estimate_minutes")?
            .map(|value| value as i32),
        actual_minutes: row
            .try_get::<Option<i64>, _>("actual_minutes")?
            .map(|value| value as i32),
        note: row.try_get("note")?,
        at: parse_stored_dt(row.try_get("at")?)?,
        source: row.try_get("source")?,
        priority: row.try_get::<i64, _>("priority")? as i32,
    })
}

fn stored_block(row: &SqliteRow) -> Result<StoredBlock, Error> {
    let occurrence: Option<String> = row.try_get("occurrence_date")?;
    let deadline: Option<String> = row.try_get("deadline")?;
    let tags: String = row.try_get("tags")?;
    Ok(StoredBlock {
        id: parse_id(row.try_get("id")?)?,
        task_id: parse_id(row.try_get("task_id")?)?,
        occurrence_date: occurrence.as_deref().map(parse_stored_date).transpose()?,
        start: parse_stored_dt(row.try_get("starts_at")?)?,
        end: parse_stored_dt(row.try_get("ends_at")?)?,
        minutes: row.try_get::<i64, _>("minutes")? as i32,
        title: row.try_get("title")?,
        priority: row.try_get::<i64, _>("priority")? as i32,
        source: row.try_get("source")?,
        tags: tags_from_json(&tags),
        deadline: deadline.as_deref().map(parse_stored_dt).transpose()?,
        estimate_minutes: row.try_get::<i64, _>("estimate_minutes")? as i32,
        initial_estimate_minutes: row.try_get::<i64, _>("initial_estimate_minutes")? as i32,
        notes: row.try_get("notes")?,
        flagged: row.try_get::<i64, _>("flagged")? != 0,
        skip_count: row.try_get::<i64, _>("skip_count")? as i32,
    })
}
