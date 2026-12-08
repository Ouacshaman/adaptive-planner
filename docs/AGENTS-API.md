# Adaptive Planner for agents

This is the contract for a program that plans Steven's week. Magna is the usual caller. Claire (career) and Finn (finance) show up as the `source` on tasks they asked Magna to add. Steven's own items use `source=steven`.

The CLI and the HTTP API read and write one SQLite database. The server does not have to be running for the CLI.

## Install and run

From the repository:

```bash
cargo build --release
install -m 755 target/release/planner /usr/local/bin/planner   # optional
```

Database path, in order: `--db`, then `DATABASE_PATH`, then `~/.local/share/adaptive-planner/planner.db`.

```bash
planner --db /var/lib/planner/planner.db serve --bind 127.0.0.1 --port 8080
```

| Variable | Flag | Default |
| --- | --- | --- |
| `DATABASE_PATH` | `--db` | `~/.local/share/adaptive-planner/planner.db` |
| `BIND_ADDR` | `--bind` | `127.0.0.1` |
| `PORT` | `--port` | `8080` |

`--bind 0.0.0.0` is for Steven's phone on the same network. There is no login.

`--json` is global. Stdout is one JSON document. On failure stdout is `{"error":"..."}` and the process exits 1. Usage errors from Clap exit 2. Human text goes to stdout only when `--json` is absent; logs go to stderr.

A task id on the CLI may be the full UUID or a unique prefix of at least four hex characters. The HTTP API requires the full UUID.

## What the planner will do for you

Do not place tasks on the clock yourself if you can avoid it. Add the task with a duration, a deadline, a priority, and any dependency, then ask for a plan.

- Priority is an integer 1 (lowest) through 5 (urgent). Deadline comes first; priority breaks ties.
- A deadline of `YYYY-MM-DD` means 23:59 that day. `YYYY-MM-DDTHH:MM` is exact.
- `depends_on` must be ids of one-off tasks. Repeating tasks cannot be dependencies. A cycle is rejected.
- Repeating tasks (`daily`, `weekdays`, `weekly`, `monthly`) get one occurrence per matching day. `interval` is the step (every 2 weeks, every 3 days). Weekdays ignore the interval. The anchor is the deadline date if you set one at creation, otherwise the creation date. Weekly repeats on the anchor's weekday.
- Skip sets the task aside for one hour and rebuilds the plan, so it leaves the slot it was in. Three skips (`skip_flag_threshold`, default 3) set `flagged` and the task loses priority ties. It is not deleted.
- Snooze hides the task until the time you pass. That time must be in the future.
- `planner done ID --minutes N` records N and moves the estimate: 65% previous + 35% actual, rounded, clamped to 5–720 minutes. Omit `--minutes` and the estimate stays put.
- Open one-off work that does not fit today is placed in the next open slot, including after its deadline. That shows up as `scheduled_after_deadline` or `insufficient_time`.
- The stored plan is replaced by the range you generate. `planner today` and the web UI keep future days that were already planned when they rebuild.

Hours default to 08:00–21:00 every day until you change them. Weekday 0 is Monday.

## Suggested week

### Sunday plan

```bash
planner availability list --json
planner block list --json
planner task list --status open --json
planner plan week --next --json
planner at-risk --json
planner overdue --json
```

`--next` stores today through next Sunday and prints Monday–Sunday. Read `unscheduled` and `risks`. If something important does not fit, add an evening window, shorten another task, or move a deadline. Do not invent a start time the hours cannot hold.

Add Claire's and Finn's items as you receive them:

```bash
planner task add --title "Submit Acme application" --minutes 45 --priority 4 \
  --deadline 2026-12-16 --source claire --tag job
planner task add --title "Pay electric bill" --minutes 15 --priority 5 \
  --deadline 2026-12-11 --source finn --tag bills
```

### Daily check-in

```bash
planner today --json
planner overdue --json
planner at-risk --json
```

Tell Steven the first few blocks: title, start, duration, source. When he finishes something:

```bash
planner done <id> --minutes 35
```

When he will not do it now:

```bash
planner skip <id>
# or
planner snooze <id> --until 2026-12-09T18:00
```

`skip` and `snooze` return `next_block` when the rebuilt plan has a slot.

### End of day

```bash
planner today --json
```

Skip or snooze anything still sitting in the past that did not happen. Run `planner today --json` again and note what moved to tomorrow, plus any estimate that changed (`estimate_minutes` versus `initial_estimate_minutes`).

Filter another assistant's queue with `--source` and `--tag`:

```bash
planner task list --status open --source claire --tag job --json
planner task list --status open --source finn --json
```

## CLI

Global: `--db <path>`, `--json`.

### serve

```bash
planner serve --bind 127.0.0.1 --port 8080
```

### task

```bash
planner task add --title "Outline talk" --minutes 60 --priority 3 \
  --deadline 2026-12-12 --recurrence none --source steven --tag writing \
  --depends-on <other-id>
planner task list --status open --source magna --tag job --q outline
planner task show <id>
planner task edit <id> --title "Outline the talk" --priority 4 --clear-deadline --clear-flag
planner task delete <id>
```

`task add` defaults: priority 3, 30 minutes, recurrence `none`, interval 1, source `steven`. `--tag` repeats. Commas inside one `--tag` are split. `--depends-on` repeats.

`task edit` changes only the flags you pass. `--tag` replaces the whole tag list. `--clear-flag` resets `flagged` and `skip_count`.

### today, plan, done, skip, snooze

```bash
planner today
planner today --date 2026-12-09
planner plan day --date 2026-12-09
planner plan week
planner plan week --next
planner plan week --start 2026-12-15
planner done <id> --minutes 40 --date 2026-12-08
planner skip <id>
planner snooze <id> --until 2026-12-10T09:00
```

`today` shows the stored plan and builds one if it is missing or stale. `plan day` and `plan week` always rebuild and replace the stored range. `plan week` is today through Sunday. `plan week --next` stores today through next Sunday and prints the next Monday–Sunday. `--start` plans seven days from that date. `--date` on `done` is the occurrence date of a repeating task; omit it to complete today.

### overdue, at-risk, history, settings

```bash
planner overdue --json
planner at-risk --json
planner history --id <task> --limit 20 --json
planner settings
planner settings --buffer 10 --max-session 90 --skip-flag 3
```

Risk `reason` is one of `insufficient_time`, `scheduled_after_deadline`, `repeatedly_skipped`, `blocked_by_dependency`, `unscheduled`.

### availability, block

```bash
planner availability list
planner availability set --day mon --start 09:00 --end 12:00 --label focus
planner availability clear --day sun
planner availability clear --day all
planner block add --kind blocked --start 2026-12-09T09:00 --end 2026-12-09T17:00 --label "work shift"
planner block add --kind available --start 2026-12-13T14:00 --end 2026-12-13T16:00 --label "extra afternoon"
planner block list --start 2026-12-08 --end 2026-12-21
planner block delete <uuid>
```

`availability set` replaces that weekday with one window and leaves the other days. The HTTP `PUT /api/availability` replaces the whole week, which is what you want when sending all seven days. `block delete` needs the full id.

## HTTP API

Base URL `http://127.0.0.1:8080`. Send and receive JSON. Errors are `{"error":"..."}` with status 400 (bad input), 404 (missing), 409 (dependency cycle), or 500.

A successful create is **201** with a body. Titles may repeat.

### Tasks

`GET /api/tasks?status=open&source=claire&tag=job&q=outline`

`POST /api/tasks`

```bash
curl -sS -X POST http://127.0.0.1:8080/api/tasks \
  -H 'content-type: application/json' \
  -d '{"title":"Pay rent","estimate_minutes":30,"priority":4,"deadline":"2026-12-10","source":"finn","tags":["bills"],"depends_on":[]}'
```

Omitted fields default to priority 3, 30 minutes, recurrence `none`, source `steven`, no deadline. `deadline` may be `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.

`GET /api/tasks/{id}`

`PATCH /api/tasks/{id}` changes only the fields you send. `"deadline": null` or `""` clears it. `"clear_flag": true` resets the skip flag.

`DELETE /api/tasks/{id}` → `{"deleted": true, "id": "..."}`

`POST /api/tasks/{id}/complete`

```json
{"actual_minutes": 25, "occurrence_date": "2026-12-08"}
```

Both fields are optional. The response includes `previous_estimate_minutes`, `estimate_minutes`, `task`, and `next_block`.

`POST /api/tasks/{id}/skip` with `{}`.

`POST /api/tasks/{id}/snooze`

```json
{"until": "2026-12-09T18:00"}
```

### Plans

`POST /api/plan/generate` replaces the stored plan with this inclusive range.

```bash
curl -sS -X POST http://127.0.0.1:8080/api/plan/generate \
  -H 'content-type: application/json' \
  -d '{"start":"2026-12-08","end":"2026-12-14"}'
```

`days` may replace `end` (`"days": 7` means seven days starting at `start`).

`GET /api/plan?start=2026-12-08&end=2026-12-14&refresh=true`

`GET /api/plan/today` and `GET /api/plan/week` return the stored plan for that window, rebuilding when it is missing, stale, or `refresh=true`. `GET /api/plan/week?start=next` is next Monday through Sunday and keeps today in the stored range.

A plan looks like:

```json
{
  "start": "2026-12-08",
  "end": "2026-12-14",
  "generated_at": "2026-12-08T09:00:00",
  "days": [
    {
      "date": "2026-12-08",
      "blocks": [
        {
          "id": "...",
          "task_id": "...",
          "title": "Pay rent",
          "starts_at": "2026-12-08T09:00:00",
          "ends_at": "2026-12-08T09:30:00",
          "minutes": 30,
          "priority": 4,
          "source": "finn",
          "tags": ["bills"],
          "occurrence_date": null
        }
      ],
      "gaps": [
        {"starts_at": "2026-12-08T09:40:00", "ends_at": "2026-12-08T12:00:00", "minutes": 140}
      ]
    }
  ],
  "unscheduled": [],
  "risks": []
}
```

`occurrence_date` is set for a repeating task and null for a one-off.

### Hours, blocks, history, health

`GET /api/availability`

`PUT /api/availability` replaces every weekly window.

```json
{"windows": [{"weekday": 0, "start": "09:00", "end": "12:00", "label": "focus"}]}
```

`GET /api/blocks?start=2026-12-08&end=2026-12-21`

`POST /api/blocks`

```json
{"kind": "blocked", "starts_at": "2026-12-09T09:00", "ends_at": "2026-12-09T17:00", "label": "shift"}
```

`kind` is `blocked` or `available`. `DELETE /api/blocks/{id}`.

`GET /api/overdue` returns tasks with `missed_dates` (empty for a one-off; the deadline is on the task). Snoozed tasks are left out until the snooze ends.

`GET /api/at-risk` returns the current plan's risks. It rebuilds the rest of this week when the stored plan is stale.

`GET /api/history?task_id={id}&limit=50`

`GET /api/settings` and `PUT /api/settings` with any of `buffer_minutes` (0–180), `max_session_minutes` (15–720), `skip_flag_threshold` (1–100).

`GET /api/health` → `{"ok": true}`.

## Task object

```json
{
  "id": "uuid",
  "title": "Pay rent",
  "notes": "",
  "priority": 4,
  "priority_label": "High",
  "deadline": "2026-12-10T23:59:00",
  "estimate_minutes": 30,
  "initial_estimate_minutes": 30,
  "status": "open",
  "recurrence": "none",
  "recurrence_interval": 1,
  "anchor_date": "2026-12-08",
  "source": "finn",
  "tags": ["bills"],
  "depends_on": [],
  "snooze_until": null,
  "defer_until": null,
  "skip_count": 0,
  "flagged": false,
  "created_at": "2026-12-08T09:00:00",
  "updated_at": "2026-12-08T09:00:00",
  "completed_at": null
}
```

`status` is `open` or `completed`. A repeating task stays `open` after one occurrence is completed; the occurrence is recorded and will not be scheduled again. `defer_until` is the skip hold. `initial_estimate_minutes` is the first guess and does not move when the estimate is learned.
