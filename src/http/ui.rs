use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{Datelike, Duration, NaiveDateTime};
use serde::Deserialize;

use super::{json_err, AppState, Html};
use crate::error::Error;
use crate::input::{new_task, parse_ids, time_block, window_from_clocks, RawTask};
use crate::models::{DatePatch, Field, SettingsPatch, TaskFilter, TaskPatch};
use crate::time::{now_local, parse_date, parse_datetime, rest_of_week};
use crate::view::{self, notice_text};

#[derive(Deserialize, Default)]
pub(crate) struct PageQuery {
    #[serde(default)]
    notice: String,
    #[serde(default)]
    next: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    q: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct TaskForm {
    #[serde(default)]
    title: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    priority: String,
    #[serde(default)]
    estimate_minutes: String,
    #[serde(default)]
    deadline: String,
    #[serde(default)]
    recurrence: String,
    #[serde(default)]
    recurrence_interval: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    return_to: String,
    #[serde(default)]
    clear_flag: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct DoneForm {
    #[serde(default)]
    actual_minutes: String,
    #[serde(default)]
    occurrence_date: String,
    #[serde(default)]
    return_to: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct ReturnForm {
    #[serde(default)]
    return_to: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct SnoozeForm {
    #[serde(default)]
    preset: String,
    #[serde(default)]
    until: String,
    #[serde(default)]
    return_to: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct GenerateForm {
    #[serde(default)]
    return_to: String,
    #[serde(default)]
    horizon: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct HoursForm {
    #[serde(default)]
    window_id: Vec<String>,
    #[serde(default)]
    weekday: Vec<u8>,
    #[serde(default)]
    start: Vec<String>,
    #[serde(default)]
    end: Vec<String>,
    #[serde(default)]
    label: Vec<String>,
    #[serde(default)]
    delete: Vec<String>,
    #[serde(default)]
    buffer_minutes: Option<i32>,
    #[serde(default)]
    max_session_minutes: Option<i32>,
    #[serde(default)]
    skip_flag_threshold: Option<i32>,
    #[serde(default)]
    return_to: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct BlockForm {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    return_to: String,
}

pub(crate) async fn today(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    show(&state, "today", &query, "", false, &HeaderMap::new()).await
}

pub(crate) async fn upcoming(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    let page = if query.next == "1" {
        "upcoming-next"
    } else {
        "upcoming"
    };
    show(&state, page, &query, "", false, &HeaderMap::new()).await
}

pub(crate) async fn tasks(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    show(&state, "tasks", &query, "", false, &HeaderMap::new()).await
}

pub(crate) async fn completed(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    show(&state, "completed", &query, "", false, &HeaderMap::new()).await
}

pub(crate) async fn hours(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    show(&state, "hours", &query, "", false, &HeaderMap::new()).await
}

pub(crate) async fn not_found() -> Response {
    let now = now_local();
    let fragment = view::render_missing()
        .unwrap_or_else(|_| "<main id=\"page\"><h1>Not found</h1></main>".into());
    respond(StatusCode::NOT_FOUND, &fragment, "today", now, false)
}

pub(crate) async fn create_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<TaskForm>,
) -> Response {
    let now = now_local();
    let back = form.return_to.clone();
    let task = match form_to_new(&form) {
        Ok(task) => task,
        Err(err) => return fail(&state, &back, err, &headers).await,
    };
    if let Err(err) = state.planner.create_task(task, now).await {
        return fail(&state, &back, err, &headers).await;
    }
    succeed(&state, &back, "saved", &headers).await
}

pub(crate) async fn update_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<TaskForm>,
) -> Response {
    let now = now_local();
    let back = form.return_to.clone();
    let id = match parse_path(&id) {
        Ok(id) => id,
        Err(err) => return fail(&state, &back, err, &headers).await,
    };
    let patch = match form_to_patch(&form) {
        Ok(patch) => patch,
        Err(err) => return fail(&state, &back, err, &headers).await,
    };
    if let Err(err) = state.planner.update_task(id, patch, now).await {
        return fail(&state, &back, err, &headers).await;
    }
    succeed(&state, &back, "saved", &headers).await
}

pub(crate) async fn delete_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ReturnForm>,
) -> Response {
    act_id(
        &state,
        &headers,
        &id,
        &form.return_to,
        "deleted",
        |planner, id, now| Box::pin(async move { planner.delete_task(id, now).await.map(|_| ()) }),
    )
    .await
}

pub(crate) async fn done(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<DoneForm>,
) -> Response {
    let now = now_local();
    let id = match parse_path(&id) {
        Ok(id) => id,
        Err(err) => return fail(&state, &form.return_to, err, &headers).await,
    };
    let actual = match parse_optional_i32(&form.actual_minutes, "actual minutes") {
        Ok(value) => value,
        Err(err) => return fail(&state, &form.return_to, err, &headers).await,
    };
    let occurrence = if form.occurrence_date.trim().is_empty() {
        None
    } else {
        match parse_date(&form.occurrence_date) {
            Ok(date) => Some(date),
            Err(err) => return fail(&state, &form.return_to, err, &headers).await,
        }
    };
    if let Err(err) = state.planner.complete(id, actual, occurrence, now).await {
        return fail(&state, &form.return_to, err, &headers).await;
    }
    succeed(&state, &form.return_to, "done", &headers).await
}

pub(crate) async fn skip(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ReturnForm>,
) -> Response {
    let now = now_local();
    let id = match parse_path(&id) {
        Ok(id) => id,
        Err(err) => return fail(&state, &form.return_to, err, &headers).await,
    };
    if let Err(err) = state.planner.skip(id, now).await {
        return fail(&state, &form.return_to, err, &headers).await;
    }
    succeed(&state, &form.return_to, "skipped", &headers).await
}

pub(crate) async fn snooze(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<SnoozeForm>,
) -> Response {
    let now = now_local();
    let id = match parse_path(&id) {
        Ok(id) => id,
        Err(err) => return fail(&state, &form.return_to, err, &headers).await,
    };
    let until = match snooze_until(&state, &form, now).await {
        Ok(until) => until,
        Err(err) => return fail(&state, &form.return_to, err, &headers).await,
    };
    if let Err(err) = state.planner.snooze(id, until, now).await {
        return fail(&state, &form.return_to, err, &headers).await;
    }
    succeed(&state, &form.return_to, "snoozed", &headers).await
}

pub(crate) async fn generate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<GenerateForm>,
) -> Response {
    let now = now_local();
    let (start, end) = match form.horizon.as_str() {
        "next" => {
            let (_, sunday) = crate::time::next_week(now.date());
            (now.date(), sunday)
        }
        _ => rest_of_week(now.date()),
    };
    if let Err(err) = state.planner.ensure_plan(start, end, now, true).await {
        return fail(&state, &form.return_to, err, &headers).await;
    }
    succeed(&state, &form.return_to, "rebuilt", &headers).await
}

pub(crate) async fn save_hours(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<HoursForm>,
) -> Response {
    let now = now_local();
    let windows = match windows_from_form(&form) {
        Ok(windows) => windows,
        Err(err) => return fail(&state, "hours", err, &headers).await,
    };
    let patch = SettingsPatch {
        buffer_minutes: form.buffer_minutes,
        max_session_minutes: form.max_session_minutes,
        skip_flag_threshold: form.skip_flag_threshold,
    };
    let back = if form.return_to.is_empty() {
        "hours".to_string()
    } else {
        form.return_to.clone()
    };
    if let Err(err) = state.planner.update_settings(patch, now).await {
        return fail(&state, &back, err, &headers).await;
    }
    if let Err(err) = state.planner.set_windows(windows, now).await {
        return fail(&state, &back, err, &headers).await;
    }
    succeed(&state, &back, "saved", &headers).await
}

pub(crate) async fn add_block(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<BlockForm>,
) -> Response {
    let kind = if form.kind.is_empty() {
        "blocked"
    } else {
        form.kind.as_str()
    };
    let block = match time_block(kind, &form.start, &form.end, &form.label) {
        Ok(block) => block,
        Err(err) => return fail(&state, "hours", err, &headers).await,
    };
    let back = if form.return_to.is_empty() {
        "hours"
    } else {
        form.return_to.as_str()
    };
    if let Err(err) = state.planner.add_block(block, now_local()).await {
        return fail(&state, back, err, &headers).await;
    }
    succeed(&state, back, "saved", &headers).await
}

pub(crate) async fn delete_block(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(_form): Form<ReturnForm>,
) -> Response {
    let id = match parse_path(&id) {
        Ok(id) => id,
        Err(err) => return fail(&state, "hours", err, &headers).await,
    };
    if let Err(err) = state.planner.delete_block(id, now_local()).await {
        return fail(&state, "hours", err, &headers).await;
    }
    succeed(&state, "hours", "deleted", &headers).await
}

async fn act_id<F, Fut>(
    state: &AppState,
    headers: &HeaderMap,
    raw_id: &str,
    back: &str,
    notice: &str,
    action: F,
) -> Response
where
    F: FnOnce(crate::planner::Planner, uuid::Uuid, NaiveDateTime) -> Fut,
    Fut: std::future::Future<Output = Result<(), Error>>,
{
    let id = match parse_path(raw_id) {
        Ok(id) => id,
        Err(err) => return fail(state, back, err, headers).await,
    };
    if let Err(err) = action(state.planner.clone(), id, now_local()).await {
        return fail(state, back, err, headers).await;
    }
    succeed(state, back, notice, headers).await
}

async fn succeed(state: &AppState, back: &str, notice: &str, headers: &HeaderMap) -> Response {
    if !is_hx(headers) {
        return Redirect::to(&format!("{}?notice={notice}", return_path(back))).into_response();
    }
    let query = PageQuery {
        notice: notice.to_string(),
        next: if back == "upcoming-next" {
            "1".into()
        } else {
            String::new()
        },
        ..PageQuery::default()
    };
    show(state, back, &query, "", true, headers).await
}

async fn fail(state: &AppState, back: &str, err: Error, headers: &HeaderMap) -> Response {
    if err.status().is_server_error() {
        return json_err(err);
    }
    show(
        state,
        back,
        &PageQuery::default(),
        &err.to_string(),
        is_hx(headers),
        headers,
    )
    .await
}

async fn show(
    state: &AppState,
    page: &str,
    query: &PageQuery,
    error: &str,
    hx: bool,
    _headers: &HeaderMap,
) -> Response {
    let now = now_local();
    let notice = if error.is_empty() {
        notice_text(&query.notice)
    } else {
        ""
    };
    let fragment = match render_fragment(state, page, query, now, error, notice).await {
        Ok(html) => html,
        Err(err) => return json_err(err),
    };
    let status = if error.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    respond(status, &fragment, active_nav(page), now, hx)
}

async fn render_fragment(
    state: &AppState,
    page: &str,
    query: &PageQuery,
    now: NaiveDateTime,
    error: &str,
    notice: &str,
) -> Result<String, Error> {
    match page {
        "upcoming" | "upcoming-next" => {
            let next = page == "upcoming-next" || query.next == "1";
            let (start, end) = if next {
                crate::time::next_week(now.date())
            } else {
                rest_of_week(now.date())
            };
            let plan = state.planner.ensure_plan(start, end, now, false).await?;
            view::render_upcoming(&plan, now, next, error, notice)
                .map_err(|err| Error::Invalid(format!("could not render the page: {err}")))
        }
        "tasks" => {
            let filter = TaskFilter {
                status: Some("open".into()),
                source: none_if_empty(&query.source),
                tag: none_if_empty(&query.tag),
                query: none_if_empty(&query.q),
            };
            let tasks = state.planner.list_tasks(filter).await?;
            let open = state
                .planner
                .list_tasks(TaskFilter {
                    status: Some("open".into()),
                    ..TaskFilter::default()
                })
                .await?;
            view::render_tasks(
                &tasks,
                &open,
                &query.source,
                &query.tag,
                &query.q,
                error,
                notice,
            )
            .map_err(|err| Error::Invalid(format!("could not render the page: {err}")))
        }
        "completed" => {
            let entries = state.planner.history(None, 200).await?;
            view::render_completed(&entries)
                .map_err(|err| Error::Invalid(format!("could not render the page: {err}")))
        }
        "hours" => {
            let windows = state.planner.windows().await?;
            let blocks = state
                .planner
                .list_blocks(now.date(), now.date() + Duration::days(14))
                .await?;
            let settings = state.planner.settings().await?;
            view::render_hours(
                &windows,
                &blocks,
                settings.buffer_minutes,
                settings.max_session_minutes,
                settings.skip_flag_threshold,
                error,
                notice,
            )
            .map_err(|err| Error::Invalid(format!("could not render the page: {err}")))
        }
        _ => {
            let today = now.date();
            let plan = state.planner.ensure_plan(today, today, now, false).await?;
            let overdue = state.planner.overdue(now).await?;
            let open = state
                .planner
                .list_tasks(TaskFilter {
                    status: Some("open".into()),
                    ..TaskFilter::default()
                })
                .await?;
            view::render_today(&plan, &overdue, &open, now, error, notice)
                .map_err(|err| Error::Invalid(format!("could not render the page: {err}")))
        }
    }
}

fn respond(
    status: StatusCode,
    fragment: &str,
    active: &str,
    now: NaiveDateTime,
    hx: bool,
) -> Response {
    let html = if hx {
        fragment.to_string()
    } else {
        view::render_page(active, now, fragment).unwrap_or_else(|_| fragment.to_string())
    };
    (status, Html(html)).into_response()
}

fn form_to_new(form: &TaskForm) -> Result<crate::models::NewTask, Error> {
    let priority = parse_i32_or(&form.priority, 3, "priority")?;
    let minutes = parse_i32_or(&form.estimate_minutes, 30, "estimate")?;
    let interval = parse_i32_or(&form.recurrence_interval, 1, "interval")?;
    let recurrence = if form.recurrence.trim().is_empty() {
        "none".to_string()
    } else {
        form.recurrence.trim().to_string()
    };
    let source = if form.source.trim().is_empty() {
        "steven".into()
    } else {
        form.source.clone()
    };
    new_task(RawTask {
        title: form.title.clone(),
        notes: form.notes.clone(),
        priority,
        estimate_minutes: minutes,
        deadline: none_if_empty(&form.deadline),
        recurrence,
        recurrence_interval: interval,
        anchor_date: None,
        source,
        tags: vec![form.tags.clone()],
        depends_on: form.depends_on.clone(),
    })
}

fn form_to_patch(form: &TaskForm) -> Result<TaskPatch, Error> {
    let priority = parse_i32_or(&form.priority, 3, "priority")?;
    let minutes = parse_i32_or(&form.estimate_minutes, 30, "estimate")?;
    let interval = parse_i32_or(&form.recurrence_interval, 1, "interval")?;
    let recurrence = if form.recurrence.trim().is_empty() {
        "none"
    } else {
        form.recurrence.trim()
    };
    let deadline = if form.deadline.trim().is_empty() {
        DatePatch::Clear
    } else {
        DatePatch::Set(parse_datetime(&form.deadline)?)
    };
    Ok(TaskPatch {
        title: Field::Set(form.title.clone()),
        notes: Field::Set(form.notes.clone()),
        priority: Field::Set(priority),
        deadline,
        estimate_minutes: Field::Set(minutes),
        recurrence: Field::Set(crate::models::Recurrence::parse(recurrence)?),
        recurrence_interval: Field::Set(interval),
        anchor_date: Field::Keep,
        source: Field::Set(if form.source.trim().is_empty() {
            "steven".into()
        } else {
            form.source.clone()
        }),
        tags: Field::Set(vec![form.tags.clone()]),
        depends_on: Field::Set(parse_ids(&form.depends_on)?),
        clear_flag: form.clear_flag == "1" || form.clear_flag.eq_ignore_ascii_case("on"),
    })
}

fn windows_from_form(form: &HoursForm) -> Result<Vec<crate::models::NewWindow>, Error> {
    let count = form.weekday.len();
    if form.start.len() != count
        || form.end.len() != count
        || form.label.len() != count
        || form.window_id.len() != count
    {
        return Err(Error::Invalid(
            "the hours form was incomplete; reload and try again".into(),
        ));
    }
    let mut windows = Vec::new();
    for index in 0..count {
        let id = form.window_id[index].as_str();
        if form.delete.iter().any(|value| value == id) && !id.is_empty() {
            continue;
        }
        if form.start[index].trim().is_empty() && form.end[index].trim().is_empty() {
            continue;
        }
        windows.push(window_from_clocks(
            form.weekday[index],
            &form.start[index],
            &form.end[index],
            &form.label[index],
        )?);
    }
    Ok(windows)
}

async fn snooze_until(
    state: &AppState,
    form: &SnoozeForm,
    now: NaiveDateTime,
) -> Result<NaiveDateTime, Error> {
    match form.preset.as_str() {
        "2h" => Ok(now + Duration::hours(2)),
        "tomorrow" => {
            let windows = state.planner.windows().await?;
            let tomorrow = now.date().succ_opt().unwrap_or(now.date());
            let weekday = tomorrow.weekday().num_days_from_monday() as u8;
            let minute = windows
                .iter()
                .filter(|window| window.weekday == weekday)
                .map(|window| window.start_minute)
                .min()
                .unwrap_or(8 * 60);
            Ok(crate::time::start_of_day(tomorrow) + Duration::minutes(i64::from(minute)))
        }
        _ if !form.until.trim().is_empty() => parse_datetime(&form.until),
        _ => Err(Error::Invalid("choose a snooze time".into())),
    }
}

fn parse_optional_i32(value: &str, what: &str) -> Result<Option<i32>, Error> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    value
        .trim()
        .parse()
        .map(Some)
        .map_err(|_| Error::Invalid(format!("{what} must be a whole number")))
}

fn parse_i32_or(value: &str, default: i32, what: &str) -> Result<i32, Error> {
    if value.trim().is_empty() {
        return Ok(default);
    }
    value
        .trim()
        .parse()
        .map_err(|_| Error::Invalid(format!("{what} must be a whole number")))
}

fn parse_path(value: &str) -> Result<uuid::Uuid, Error> {
    uuid::Uuid::parse_str(value).map_err(|_| Error::NotFound)
}

fn none_if_empty(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn is_hx(headers: &HeaderMap) -> bool {
    headers.get("hx-request").is_some()
}

fn return_path(value: &str) -> &'static str {
    match value {
        "upcoming" => "/upcoming",
        "upcoming-next" => "/upcoming?next=1",
        "tasks" => "/tasks",
        "completed" => "/completed",
        "hours" => "/hours",
        _ => "/today",
    }
}

fn active_nav(page: &str) -> &'static str {
    match page {
        "upcoming" | "upcoming-next" => "upcoming",
        "tasks" => "tasks",
        "completed" => "completed",
        "hours" => "hours",
        _ => "today",
    }
}
