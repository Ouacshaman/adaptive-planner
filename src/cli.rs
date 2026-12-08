use std::path::PathBuf;

use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use uuid::Uuid;

use crate::error::Error;
use crate::input::{new_task, time_block, window_from_clocks, RawTask};
use crate::models::{priority_label, DatePatch, Field, SettingsPatch, Task, TaskFilter, TaskPatch};
use crate::planner::{ActionResult, Plan, Planner};
use crate::present::{
    action_out, completion_out, history_out, overdue_out, plan_out, risk_out, settings_out,
    task_out, time_block_out, window_out,
};
use crate::time::{
    format_date, format_hhmm_dt, format_span, next_week, now_local, parse_date, parse_datetime,
    parse_weekday, pretty_date, rest_of_week, weekday_name,
};

pub async fn run_cli() -> u8 {
    init_tracing();
    let cli = Cli::parse();
    let path = match &cli.db {
        Some(path) if !path.as_os_str().is_empty() => path.clone(),
        _ => crate::default_db_path(),
    };
    if let Command::Serve { bind, port } = &cli.command {
        let planner = match Planner::open(&path).await {
            Ok(planner) => planner,
            Err(err) => return fail(cli.json, err),
        };
        return match crate::http::serve(planner, bind, *port).await {
            Ok(()) => 0,
            Err(err) => fail(cli.json, err),
        };
    }
    let planner = match Planner::open(&path).await {
        Ok(planner) => planner,
        Err(err) => return fail(cli.json, err),
    };
    match dispatch(&planner, cli.json, cli.command).await {
        Ok(()) => 0,
        Err(err) => fail(cli.json, err),
    }
}

async fn dispatch(planner: &Planner, json: bool, command: Command) -> Result<(), Error> {
    let now = now_local();
    match command {
        Command::Serve { .. } => Ok(()),
        Command::Task(TaskCommand::Add {
            title,
            notes,
            priority,
            minutes,
            deadline,
            recurrence,
            interval,
            source,
            tag,
            depends_on,
        }) => {
            let task = new_task(RawTask {
                title,
                notes,
                priority,
                estimate_minutes: minutes,
                deadline,
                recurrence,
                recurrence_interval: interval,
                anchor_date: None,
                source,
                tags: tag,
                depends_on,
            })?;
            let task = planner.create_task(task, now).await?;
            emit(json, &task_out(&task), &human_task(&task));
            Ok(())
        }
        Command::Task(TaskCommand::List {
            status,
            source,
            tag,
            q,
        }) => {
            let tasks = planner
                .list_tasks(TaskFilter {
                    status: blank(status),
                    source: blank(source),
                    tag: blank(tag),
                    query: blank(q),
                })
                .await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&tasks.iter().map(task_out).collect::<Vec<_>>())
                        .unwrap_or_else(|_| "[]".into())
                );
            } else if tasks.is_empty() {
                println!("No tasks.");
            } else {
                for task in &tasks {
                    println!("{}", human_task_line(task));
                }
            }
            Ok(())
        }
        Command::Task(TaskCommand::Show { id }) => {
            let task = planner.get_task(planner.resolve_id(&id).await?).await?;
            emit(json, &task_out(&task), &human_task(&task));
            Ok(())
        }
        Command::Task(TaskCommand::Edit {
            id,
            title,
            notes,
            priority,
            minutes,
            deadline,
            clear_deadline,
            recurrence,
            interval,
            source,
            tag,
            depends_on,
            clear_flag,
        }) => {
            let id = planner.resolve_id(&id).await?;
            let patch = TaskPatch {
                title: opt_field(title),
                notes: opt_field(notes),
                priority: opt_field(priority),
                deadline: if clear_deadline {
                    DatePatch::Clear
                } else if let Some(deadline) = deadline {
                    DatePatch::Set(parse_datetime(&deadline)?)
                } else {
                    DatePatch::Keep
                },
                estimate_minutes: opt_field(minutes),
                recurrence: match recurrence {
                    Some(value) => Field::Set(crate::models::Recurrence::parse(&value)?),
                    None => Field::Keep,
                },
                recurrence_interval: opt_field(interval),
                anchor_date: Field::Keep,
                source: opt_field(source),
                tags: match tag {
                    Some(values) if !values.is_empty() => Field::Set(values),
                    _ => Field::Keep,
                },
                depends_on: match depends_on {
                    Some(values) => Field::Set(resolve_many(planner, &values).await?),
                    None => Field::Keep,
                },
                clear_flag,
            };
            let task = planner.update_task(id, patch, now).await?;
            emit(json, &task_out(&task), &human_task(&task));
            Ok(())
        }
        Command::Task(TaskCommand::Delete { id }) => {
            let id = planner.resolve_id(&id).await?;
            planner.delete_task(id, now).await?;
            emit(
                json,
                &serde_json::json!({"deleted": true, "id": id}),
                "Deleted.",
            );
            Ok(())
        }
        Command::Today { date } => {
            let day = match date {
                Some(date) => parse_date(&date)?,
                None => now.date(),
            };
            let plan = planner.ensure_plan(day, day, now, false).await?;
            print_plan(json, &plan);
            Ok(())
        }
        Command::Plan(PlanCommand::Day { date }) => {
            let day = match date {
                Some(date) => parse_date(&date)?,
                None => now.date(),
            };
            let plan = planner.generate(day, day, now).await?;
            print_plan(json, &plan);
            Ok(())
        }
        Command::Plan(PlanCommand::Week { next, start }) => {
            let (range_start, range_end, show_start, show_end) =
                week_range(now.date(), next, start)?;
            let plan = planner.generate(range_start, range_end, now).await?;
            let shown = planner
                .ensure_plan(show_start, show_end, now, false)
                .await?;
            let _ = plan;
            print_plan(json, &shown);
            Ok(())
        }
        Command::Done { id, minutes, date } => {
            let id = planner.resolve_id(&id).await?;
            let occurrence = match date {
                Some(date) => Some(parse_date(&date)?),
                None => None,
            };
            let completion = planner.complete(id, minutes, occurrence, now).await?;
            emit(
                json,
                &completion_out(&completion),
                &format!(
                    "Done. Estimate {}m → {}m.",
                    completion.previous_estimate_minutes, completion.estimate_minutes
                ),
            );
            Ok(())
        }
        Command::Skip { id } => {
            let id = planner.resolve_id(&id).await?;
            let action = planner.skip(id, now).await?;
            emit(
                json,
                &action_out(&action),
                &human_action("Skipped", &action),
            );
            Ok(())
        }
        Command::Snooze { id, until } => {
            let id = planner.resolve_id(&id).await?;
            let until = parse_datetime(&until)?;
            let action = planner.snooze(id, until, now).await?;
            emit(
                json,
                &action_out(&action),
                &human_action("Snoozed", &action),
            );
            Ok(())
        }
        Command::Overdue => {
            let items = planner.overdue(now).await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &items.iter().map(overdue_out).collect::<Vec<_>>()
                    )
                    .unwrap_or_else(|_| "[]".into())
                );
            } else if items.is_empty() {
                println!("Nothing overdue.");
            } else {
                for item in &items {
                    let since = item
                        .task
                        .deadline
                        .map(|d| pretty_date(d.date()))
                        .unwrap_or_else(|| "recurring".into());
                    println!(
                        "{}  due {since}  {}",
                        short_id(item.task.id),
                        item.task.title
                    );
                }
            }
            Ok(())
        }
        Command::AtRisk => {
            let risks = planner.at_risk(now).await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&risks.iter().map(risk_out).collect::<Vec<_>>())
                        .unwrap_or_else(|_| "[]".into())
                );
            } else if risks.is_empty() {
                println!("Nothing at risk.");
            } else {
                for risk in &risks {
                    println!("{}  {}  {}", risk.reason.as_str(), risk.title, risk.detail);
                }
            }
            Ok(())
        }
        Command::Availability(AvailabilityCommand::List) => {
            let windows = planner.windows().await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "windows": windows.iter().map(window_out).collect::<Vec<_>>()
                    }))
                    .unwrap_or_else(|_| "{}".into())
                );
            } else if windows.is_empty() {
                println!("No weekly hours. The planner has nowhere to put work.");
            } else {
                for window in &windows {
                    println!(
                        "{}  {}–{}  {}",
                        weekday_name(window.weekday),
                        crate::time::format_clock_minutes(window.start_minute),
                        crate::time::format_clock_minutes(window.end_minute),
                        window.label
                    );
                }
            }
            Ok(())
        }
        Command::Availability(AvailabilityCommand::Set {
            day,
            start,
            end,
            label,
        }) => {
            let weekday = parse_weekday(&day)?;
            let window = window_from_clocks(weekday, &start, &end, &label)?;
            let windows = planner.set_weekday(weekday, Some(window), now).await?;
            emit(
                json,
                &serde_json::json!({"windows": windows.iter().map(window_out).collect::<Vec<_>>()}),
                "Hours updated.",
            );
            Ok(())
        }
        Command::Availability(AvailabilityCommand::Clear { day }) => {
            if day.eq_ignore_ascii_case("all") {
                let windows = planner.set_windows(Vec::new(), now).await?;
                emit(
                    json,
                    &serde_json::json!({"windows": windows.iter().map(window_out).collect::<Vec<_>>()}),
                    "Cleared every day.",
                );
                return Ok(());
            }
            let weekday = parse_weekday(&day)?;
            let windows = planner.set_weekday(weekday, None, now).await?;
            emit(
                json,
                &serde_json::json!({"windows": windows.iter().map(window_out).collect::<Vec<_>>()}),
                "Cleared that day.",
            );
            Ok(())
        }
        Command::Block(BlockCommand::Add {
            kind,
            start,
            end,
            label,
        }) => {
            let block = time_block(&kind, &start, &end, &label)?;
            let block = planner.add_block(block, now).await?;
            emit(json, &time_block_out(&block), "Block added.");
            Ok(())
        }
        Command::Block(BlockCommand::List { start, end }) => {
            let start = match start {
                Some(v) => parse_date(&v)?,
                None => now.date(),
            };
            let end = match end {
                Some(v) => parse_date(&v)?,
                None => start + chrono::Duration::days(14),
            };
            let blocks = planner.list_blocks(start, end).await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &blocks.iter().map(time_block_out).collect::<Vec<_>>()
                    )
                    .unwrap_or_else(|_| "[]".into())
                );
            } else if blocks.is_empty() {
                println!("No blocks.");
            } else {
                for block in &blocks {
                    println!(
                        "{}  {}  {} → {}  {}",
                        short_id(block.id),
                        block.kind.as_str(),
                        block.starts_at,
                        block.ends_at,
                        block.label
                    );
                }
            }
            Ok(())
        }
        Command::Block(BlockCommand::Delete { id }) => {
            let id = Uuid::parse_str(&id)
                .map_err(|_| Error::Invalid("block id must be a uuid".into()))?;
            planner.delete_block(id, now).await?;
            emit(
                json,
                &serde_json::json!({"deleted": true, "id": id}),
                "Block removed.",
            );
            Ok(())
        }
        Command::Settings {
            buffer,
            max_session,
            skip_flag,
        } => {
            if buffer.is_none() && max_session.is_none() && skip_flag.is_none() {
                let settings = planner.settings().await?;
                emit(
                    json,
                    &settings_out(&settings),
                    &format!(
                        "buffer {}m, max session {}m, flag after {} skips",
                        settings.buffer_minutes,
                        settings.max_session_minutes,
                        settings.skip_flag_threshold
                    ),
                );
                return Ok(());
            }
            let settings = planner
                .update_settings(
                    SettingsPatch {
                        buffer_minutes: buffer,
                        max_session_minutes: max_session,
                        skip_flag_threshold: skip_flag,
                    },
                    now,
                )
                .await?;
            emit(json, &settings_out(&settings), "Settings saved.");
            Ok(())
        }
        Command::History { id, limit } => {
            let task_id = match id {
                Some(id) => Some(planner.resolve_id(&id).await?),
                None => None,
            };
            let entries = planner.history(task_id, limit).await?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &entries.iter().map(history_out).collect::<Vec<_>>()
                    )
                    .unwrap_or_else(|_| "[]".into())
                );
            } else if entries.is_empty() {
                println!("No history.");
            } else {
                for entry in &entries {
                    println!(
                        "{}  {}  {}  {}",
                        entry.at,
                        entry.action,
                        entry.title,
                        entry
                            .actual_minutes
                            .map(|m| format!("{m}m"))
                            .unwrap_or_default()
                    );
                }
            }
            Ok(())
        }
    }
}

fn week_range(
    today: NaiveDate,
    next: bool,
    start: Option<String>,
) -> Result<(NaiveDate, NaiveDate, NaiveDate, NaiveDate), Error> {
    if let Some(start) = start {
        let start = parse_date(&start)?;
        let end = start + chrono::Duration::days(6);
        return Ok((start, end, start, end));
    }
    if next {
        let (monday, sunday) = next_week(today);
        // Keep today in the stored plan, but the printed week is next Monday–Sunday.
        Ok((today, sunday, monday, sunday))
    } else {
        let (start, end) = rest_of_week(today);
        Ok((start, end, start, end))
    }
}

fn print_plan(json: bool, plan: &Plan) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&plan_out(plan)).unwrap_or_else(|_| "{}".into())
        );
        return;
    }
    println!(
        "{} → {}",
        pretty_date(plan.range_start),
        pretty_date(plan.range_end)
    );
    for day in &plan.days {
        println!("\n{}", pretty_date(day.date));
        if day.blocks.is_empty() && day.gaps.is_empty() {
            println!("  (open)");
            continue;
        }
        for block in &day.blocks {
            println!(
                "  {}–{}  {}  {}  {}  {}",
                format_hhmm_dt(block.start),
                format_hhmm_dt(block.end),
                block.title,
                format_span(block.minutes),
                priority_label(block.priority),
                block.source
            );
        }
    }
    if !plan.unscheduled.is_empty() {
        println!("\nNot scheduled");
        for item in &plan.unscheduled {
            println!(
                "  {}  {} left",
                item.title,
                format_span(item.remaining_minutes)
            );
        }
    }
    if !plan.risks.is_empty() {
        println!("\nAt risk");
        for risk in &plan.risks {
            println!(
                "  {}  {}  {}",
                risk.reason.as_str(),
                risk.title,
                risk.detail
            );
        }
    }
}

fn human_task(task: &Task) -> String {
    format!("{}\n{}", task.id, human_task_line(task))
}

fn human_task_line(task: &Task) -> String {
    let due = task
        .deadline
        .map(|d| format!(" due {}", format_date(d.date())))
        .unwrap_or_default();
    let tags = if task.tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", task.tags.join(","))
    };
    format!(
        "{}  {}  {}  {}  {}{due}{tags}",
        short_id(task.id),
        task.title,
        format_span(task.estimate_minutes),
        priority_label(task.priority),
        task.source
    )
}

fn human_action(verb: &str, action: &ActionResult) -> String {
    match &action.next_block {
        Some(block) => format!(
            "{verb}. Next slot {}–{}.",
            format_hhmm_dt(block.starts_at),
            format_hhmm_dt(block.ends_at)
        ),
        None => format!("{verb}. No upcoming slot in the current plan."),
    }
}

fn emit(json: bool, value: &impl serde::Serialize, human: &str) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!("{human}");
    }
}

fn short_id(id: Uuid) -> String {
    id.simple().to_string().chars().take(8).collect()
}

fn blank(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn opt_field<T>(value: Option<T>) -> Field<T> {
    match value {
        Some(value) => Field::Set(value),
        None => Field::Keep,
    }
}

async fn resolve_many(planner: &Planner, values: &[String]) -> Result<Vec<Uuid>, Error> {
    let mut ids = Vec::new();
    for value in values {
        for part in value.split(',') {
            if part.trim().is_empty() {
                continue;
            }
            ids.push(planner.resolve_id(part.trim()).await?);
        }
    }
    Ok(ids)
}

fn fail(json: bool, err: Error) -> u8 {
    if err.status().is_server_error() {
        tracing::error!(error = %err, detail = ?err, "command failed");
    }
    if json {
        println!("{}", serde_json::json!({"error": err.to_string()}));
    } else {
        eprintln!("error: {err}");
    }
    1
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

#[derive(Parser)]
#[command(
    name = "planner",
    version,
    about = "Adaptive planner for one person and the assistants who help them.",
    arg_required_else_help = true
)]
struct Cli {
    /// SQLite file. Overrides DATABASE_PATH.
    #[arg(long, global = true, env = "DATABASE_PATH")]
    db: Option<PathBuf>,
    /// Print one JSON document on stdout. Errors are JSON too.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the web server.
    Serve {
        /// Bind address. Use 0.0.0.0 so a phone on the same network can open the app.
        #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1")]
        bind: String,
        #[arg(long, env = "PORT", default_value_t = 8080)]
        port: u16,
    },
    /// Create, list, edit, and delete tasks.
    #[command(subcommand)]
    Task(TaskCommand),
    /// Show today's plan, building one when the stored plan is missing or stale.
    Today {
        #[arg(long)]
        date: Option<String>,
    },
    /// Build a plan and store it.
    #[command(subcommand)]
    Plan(PlanCommand),
    /// Mark a task done. Pass --minutes to teach the duration estimate.
    Done {
        id: String,
        #[arg(long)]
        minutes: Option<i32>,
        /// Occurrence date for a repeating task, YYYY-MM-DD.
        #[arg(long)]
        date: Option<String>,
    },
    /// Skip a task. It is deferred an hour and the plan is rebuilt.
    Skip { id: String },
    /// Hide a task until a time. Use YYYY-MM-DD or YYYY-MM-DDTHH:MM.
    Snooze {
        id: String,
        #[arg(long)]
        until: String,
    },
    /// Open tasks whose deadline has passed, plus repeating tasks missed in the last week.
    Overdue,
    /// Scheduling risks: won't fit, lands after the deadline, blocked, or skipped often.
    #[command(name = "at-risk")]
    AtRisk,
    /// Weekly hours.
    #[command(subcommand)]
    Availability(AvailabilityCommand),
    /// One-off blocked time (a shift) or extra available time.
    #[command(subcommand)]
    Block(BlockCommand),
    /// Gap between tasks, longest session, and the skip flag threshold.
    Settings {
        #[arg(long)]
        buffer: Option<i32>,
        #[arg(long)]
        max_session: Option<i32>,
        #[arg(long)]
        skip_flag: Option<i32>,
    },
    /// Completion, skip, and snooze history.
    History {
        #[arg(long)]
        id: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Add a task. Titles are not unique.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        notes: String,
        /// 1 lowest, 5 urgent.
        #[arg(long, default_value_t = 3)]
        priority: i32,
        #[arg(long, default_value_t = 30)]
        minutes: i32,
        /// YYYY-MM-DD (end of that day) or YYYY-MM-DDTHH:MM.
        #[arg(long)]
        deadline: Option<String>,
        /// none, daily, weekdays, weekly, or monthly.
        #[arg(long, default_value = "none")]
        recurrence: String,
        #[arg(long, default_value_t = 1)]
        interval: i32,
        /// Who added it: steven, magna, claire, finn, or another short name.
        #[arg(long, default_value = "steven")]
        source: String,
        /// Repeat for several tags. Commas are split too.
        #[arg(long = "tag")]
        tag: Vec<String>,
        /// Task id this one must follow. Repeat for more than one.
        #[arg(long = "depends-on")]
        depends_on: Vec<String>,
    },
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        q: Option<String>,
    },
    Show {
        id: String,
    },
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        priority: Option<i32>,
        #[arg(long)]
        minutes: Option<i32>,
        #[arg(long)]
        deadline: Option<String>,
        #[arg(long)]
        clear_deadline: bool,
        #[arg(long)]
        recurrence: Option<String>,
        #[arg(long)]
        interval: Option<i32>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long = "tag")]
        tag: Option<Vec<String>>,
        #[arg(long = "depends-on")]
        depends_on: Option<Vec<String>>,
        #[arg(long)]
        clear_flag: bool,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
enum PlanCommand {
    /// Replace the stored plan with one day.
    Day {
        #[arg(long)]
        date: Option<String>,
    },
    /// Plan today through Sunday. --next extends the stored plan through next Sunday and prints that week.
    Week {
        #[arg(long)]
        next: bool,
        /// Plan seven days starting on this date instead.
        #[arg(long)]
        start: Option<String>,
    },
}

#[derive(Subcommand)]
enum AvailabilityCommand {
    List,
    /// Replace the hours for one day. Monday is 0, or use mon..sun.
    Set {
        #[arg(long)]
        day: String,
        #[arg(long)]
        start: String,
        #[arg(long)]
        end: String,
        #[arg(long, default_value = "")]
        label: String,
    },
    /// Remove one day, or every day with --day all.
    Clear {
        #[arg(long)]
        day: String,
    },
}

#[derive(Subcommand)]
enum BlockCommand {
    Add {
        #[arg(long, default_value = "blocked")]
        kind: String,
        #[arg(long)]
        start: String,
        #[arg(long)]
        end: String,
        #[arg(long, default_value = "")]
        label: String,
    },
    List {
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        end: Option<String>,
    },
    Delete {
        id: String,
    },
}
