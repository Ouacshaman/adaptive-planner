use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Duration;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{json_err, AppState};
use crate::error::Error;
use crate::input::{new_task, optional_date, parse_ids, time_block, window_from_clocks, RawTask};
use crate::models::{DatePatch, Field, SettingsPatch, TaskFilter, TaskPatch};
use crate::present::{
    action_out, completion_out, history_out, overdue_out, plan_out, risk_out, settings_out,
    task_out, time_block_out, window_out,
};
use crate::time::{now_local, parse_date, rest_of_week};

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    status: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    q: String,
}

#[derive(Deserialize)]
pub(crate) struct CreateBody {
    title: String,
    #[serde(default)]
    notes: String,
    #[serde(default = "default_priority")]
    priority: i32,
    #[serde(default = "default_minutes")]
    estimate_minutes: i32,
    #[serde(default)]
    deadline: Option<String>,
    #[serde(default)]
    recurrence: String,
    #[serde(default = "default_interval")]
    recurrence_interval: i32,
    #[serde(default)]
    anchor_date: Option<String>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct PatchBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    estimate_minutes: Option<i32>,
    #[serde(default, deserialize_with = "optional_clear")]
    deadline: Option<Option<String>>,
    #[serde(default)]
    recurrence: Option<String>,
    #[serde(default)]
    recurrence_interval: Option<i32>,
    #[serde(default)]
    anchor_date: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    depends_on: Option<Vec<String>>,
    #[serde(default)]
    clear_flag: bool,
}

#[derive(Deserialize, Default)]
pub(crate) struct CompleteBody {
    #[serde(default)]
    actual_minutes: Option<i32>,
    #[serde(default)]
    occurrence_date: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SnoozeBody {
    until: String,
}

#[derive(Deserialize)]
pub(crate) struct GenerateBody {
    start: String,
    #[serde(default)]
    end: Option<String>,
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Deserialize)]
pub(crate) struct PlanQuery {
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
    #[serde(default)]
    refresh: String,
}

#[derive(Deserialize)]
pub(crate) struct AvailabilityBody {
    windows: Vec<WindowIn>,
}

#[derive(Deserialize)]
pub(crate) struct WindowIn {
    weekday: u8,
    start: String,
    end: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub(crate) struct BlockIn {
    #[serde(default = "blocked_kind")]
    kind: String,
    starts_at: String,
    ends_at: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub(crate) struct RangeQuery {
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
}

#[derive(Deserialize)]
pub(crate) struct HistoryQuery {
    #[serde(default)]
    task_id: String,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Deserialize, Default)]
pub(crate) struct SettingsBody {
    #[serde(default)]
    buffer_minutes: Option<i32>,
    #[serde(default)]
    max_session_minutes: Option<i32>,
    #[serde(default)]
    skip_flag_threshold: Option<i32>,
}

fn default_priority() -> i32 {
    3
}
fn default_minutes() -> i32 {
    30
}
fn default_interval() -> i32 {
    1
}
fn blocked_kind() -> String {
    "blocked".into()
}

fn optional_clear<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

pub(crate) async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

pub(crate) async fn list_tasks(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Response {
    let filter = TaskFilter {
        status: none_if_empty(query.status),
        source: none_if_empty(query.source),
        tag: none_if_empty(query.tag),
        query: none_if_empty(query.q),
    };
    match state.planner.list_tasks(filter).await {
        Ok(tasks) => Json(tasks.iter().map(task_out).collect::<Vec<_>>()).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn create_task(
    State(state): State<AppState>,
    body: Result<Json<CreateBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let source = if body.source.is_empty() {
        "steven".into()
    } else {
        body.source
    };
    let task = match new_task(RawTask {
        title: body.title,
        notes: body.notes,
        priority: body.priority,
        estimate_minutes: body.estimate_minutes,
        deadline: body.deadline,
        recurrence: body.recurrence,
        recurrence_interval: body.recurrence_interval,
        anchor_date: body.anchor_date,
        source,
        tags: body.tags,
        depends_on: body.depends_on,
    }) {
        Ok(task) => task,
        Err(err) => return json_err(err),
    };
    match state.planner.create_task(task, now_local()).await {
        Ok(task) => (StatusCode::CREATED, Json(task_out(&task))).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn get_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    match state.planner.get_task(id).await {
        Ok(task) => Json(task_out(&task)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn update_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<PatchBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let patch = match patch_from(body) {
        Ok(patch) => patch,
        Err(err) => return json_err(err),
    };
    match state.planner.update_task(id, patch, now_local()).await {
        Ok(task) => Json(task_out(&task)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn delete_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    match state.planner.delete_task(id, now_local()).await {
        Ok(()) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn complete_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<CompleteBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    let body = match body {
        Ok(Json(body)) => body,
        Err(err) => {
            let message = err.to_string();
            if message.contains("missing") || message.contains("EOF") || message.contains("empty") {
                CompleteBody::default()
            } else {
                return json_err(Error::Invalid(format!("invalid JSON: {err}")));
            }
        }
    };
    let occurrence = match optional_date(body.occurrence_date) {
        Ok(date) => date,
        Err(err) => return json_err(err),
    };
    match state
        .planner
        .complete(id, body.actual_minutes, occurrence, now_local())
        .await
    {
        Ok(completion) => Json(completion_out(&completion)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn skip_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    match state.planner.skip(id, now_local()).await {
        Ok(action) => Json(action_out(&action)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn snooze_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<SnoozeBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let until = match crate::time::parse_datetime(&body.until) {
        Ok(until) => until,
        Err(err) => return json_err(err),
    };
    match state.planner.snooze(id, until, now_local()).await {
        Ok(action) => Json(action_out(&action)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn overdue(State(state): State<AppState>) -> Response {
    match state.planner.overdue(now_local()).await {
        Ok(items) => Json(items.iter().map(overdue_out).collect::<Vec<_>>()).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn at_risk(State(state): State<AppState>) -> Response {
    match state.planner.at_risk(now_local()).await {
        Ok(risks) => Json(risks.iter().map(risk_out).collect::<Vec<_>>()).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn get_plan(
    State(state): State<AppState>,
    Query(query): Query<PlanQuery>,
) -> Response {
    let now = now_local();
    let start = if query.start.is_empty() {
        now.date()
    } else {
        match parse_date(&query.start) {
            Ok(date) => date,
            Err(err) => return json_err(err),
        }
    };
    let end = if query.end.is_empty() {
        rest_of_week(start).1
    } else {
        match parse_date(&query.end) {
            Ok(date) => date,
            Err(err) => return json_err(err),
        }
    };
    let refresh = matches!(query.refresh.as_str(), "1" | "true" | "yes");
    match state.planner.ensure_plan(start, end, now, refresh).await {
        Ok(plan) => Json(plan_out(&plan)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn plan_today(
    State(state): State<AppState>,
    Query(query): Query<PlanQuery>,
) -> Response {
    let now = now_local();
    let refresh = matches!(query.refresh.as_str(), "1" | "true" | "yes");
    match state
        .planner
        .ensure_plan(now.date(), now.date(), now, refresh)
        .await
    {
        Ok(plan) => Json(plan_out(&plan)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn plan_week(
    State(state): State<AppState>,
    Query(query): Query<PlanQuery>,
) -> Response {
    let now = now_local();
    let (start, end) = if query.start == "next" {
        let (_, sunday) = crate::time::next_week(now.date());
        (crate::time::next_week(now.date()).0, sunday)
    } else {
        rest_of_week(now.date())
    };
    let refresh = matches!(query.refresh.as_str(), "1" | "true" | "yes");
    match state.planner.ensure_plan(start, end, now, refresh).await {
        Ok(plan) => Json(plan_out(&plan)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn generate_plan(
    State(state): State<AppState>,
    body: Result<Json<GenerateBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let start = match parse_date(&body.start) {
        Ok(date) => date,
        Err(err) => return json_err(err),
    };
    let end = match (body.end, body.days) {
        (Some(end), _) => match parse_date(&end) {
            Ok(date) => date,
            Err(err) => return json_err(err),
        },
        (None, Some(days)) if days >= 1 => start + Duration::days(days - 1),
        _ => {
            return json_err(Error::Invalid(
                "provide end (YYYY-MM-DD) or days (how many days, including start)".into(),
            ))
        }
    };
    match state.planner.generate(start, end, now_local()).await {
        Ok(plan) => Json(plan_out(&plan)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn get_availability(State(state): State<AppState>) -> Response {
    match state.planner.windows().await {
        Ok(windows) => Json(json!({
            "windows": windows.iter().map(window_out).collect::<Vec<_>>()
        }))
        .into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn put_availability(
    State(state): State<AppState>,
    body: Result<Json<AvailabilityBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let mut windows = Vec::new();
    for window in body.windows {
        match window_from_clocks(window.weekday, &window.start, &window.end, &window.label) {
            Ok(window) => windows.push(window),
            Err(err) => return json_err(err),
        }
    }
    match state.planner.set_windows(windows, now_local()).await {
        Ok(windows) => Json(json!({
            "windows": windows.iter().map(window_out).collect::<Vec<_>>()
        }))
        .into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn list_blocks(
    State(state): State<AppState>,
    Query(query): Query<RangeQuery>,
) -> Response {
    let now = now_local();
    let start = if query.start.is_empty() {
        now.date()
    } else {
        match parse_date(&query.start) {
            Ok(date) => date,
            Err(err) => return json_err(err),
        }
    };
    let end = if query.end.is_empty() {
        start + Duration::days(14)
    } else {
        match parse_date(&query.end) {
            Ok(date) => date,
            Err(err) => return json_err(err),
        }
    };
    match state.planner.list_blocks(start, end).await {
        Ok(blocks) => Json(blocks.iter().map(time_block_out).collect::<Vec<_>>()).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn create_block(
    State(state): State<AppState>,
    body: Result<Json<BlockIn>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let block = match time_block(&body.kind, &body.starts_at, &body.ends_at, &body.label) {
        Ok(block) => block,
        Err(err) => return json_err(err),
    };
    match state.planner.add_block(block, now_local()).await {
        Ok(block) => (StatusCode::CREATED, Json(time_block_out(&block))).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn delete_block(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let id = match parse_path_id(&id) {
        Ok(id) => id,
        Err(err) => return json_err(err),
    };
    match state.planner.delete_block(id, now_local()).await {
        Ok(()) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn history(
    State(state): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> Response {
    let task_id = if query.task_id.is_empty() {
        None
    } else {
        match Uuid::parse_str(&query.task_id) {
            Ok(id) => Some(id),
            Err(_) => return json_err(Error::Invalid("task_id must be a uuid".into())),
        }
    };
    match state
        .planner
        .history(task_id, query.limit.unwrap_or(100))
        .await
    {
        Ok(entries) => Json(entries.iter().map(history_out).collect::<Vec<_>>()).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn get_settings(State(state): State<AppState>) -> Response {
    match state.planner.settings().await {
        Ok(settings) => Json(settings_out(&settings)).into_response(),
        Err(err) => json_err(err),
    }
}

pub(crate) async fn put_settings(
    State(state): State<AppState>,
    body: Result<Json<SettingsBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return json_err(Error::Invalid(format!("invalid JSON: {err}"))),
    };
    let patch = SettingsPatch {
        buffer_minutes: body.buffer_minutes,
        max_session_minutes: body.max_session_minutes,
        skip_flag_threshold: body.skip_flag_threshold,
    };
    match state.planner.update_settings(patch, now_local()).await {
        Ok(settings) => Json(settings_out(&settings)).into_response(),
        Err(err) => json_err(err),
    }
}

fn none_if_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn parse_path_id(value: &str) -> Result<Uuid, Error> {
    Uuid::parse_str(value).map_err(|_| Error::Invalid("task id must be a uuid".into()))
}

fn patch_from(body: PatchBody) -> Result<TaskPatch, Error> {
    let deadline = match body.deadline {
        None => DatePatch::Keep,
        Some(None) => DatePatch::Clear,
        Some(Some(text)) if text.trim().is_empty() => DatePatch::Clear,
        Some(Some(text)) => DatePatch::Set(crate::time::parse_datetime(&text)?),
    };
    Ok(TaskPatch {
        title: opt_set(body.title),
        notes: opt_set(body.notes),
        priority: opt_set(body.priority),
        deadline,
        estimate_minutes: opt_set(body.estimate_minutes),
        recurrence: match body.recurrence {
            Some(value) => Field::Set(crate::models::Recurrence::parse(&value)?),
            None => Field::Keep,
        },
        recurrence_interval: opt_set(body.recurrence_interval),
        anchor_date: match body.anchor_date {
            Some(value) => Field::Set(parse_date(&value)?),
            None => Field::Keep,
        },
        source: opt_set(body.source),
        tags: opt_set(body.tags),
        depends_on: match body.depends_on {
            Some(ids) => Field::Set(parse_ids(&ids)?),
            None => Field::Keep,
        },
        clear_flag: body.clear_flag,
    })
}

fn opt_set<T>(value: Option<T>) -> Field<T> {
    match value {
        Some(value) => Field::Set(value),
        None => Field::Keep,
    }
}
