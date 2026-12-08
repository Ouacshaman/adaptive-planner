# Adaptive Planner

A local planner that builds a day and a week from the time you actually have, then rebuilds the plan when you finish, skip, or snooze something.

It is one Rust binary. The same SQLite file backs the phone-friendly web UI, the JSON API, and the `planner` command, so a script or an assistant can drive it without the server running. Nothing leaves the machine.

## What it does

Tasks have a priority, a deadline, a duration, optional dependencies, and an optional repeat. You also set the hours you can work and block out shifts or appointments. The planner then:

1. Puts earlier deadlines first. Priority (1 lowest, 5 urgent) breaks ties. Skipping a task three times flags it and makes it lose those ties.
2. Waits to schedule a task until the one-off tasks it depends on have a slot.
3. Cuts long work into sessions that fit the open hours, with a short gap after each session.
4. Rolls unfinished one-off work into the next open slot. A repeating chore stays on its own day; skipping it moves it later that day when there is still time, and flags it when the skips add up.
5. Nudges the duration estimate toward the time you actually report. Each completion is 35% of the new time and 65% of the previous estimate.

A date-only deadline means the end of that day (23:59). Task names are not unique. Every task has a real id, and a failed request returns a JSON error instead of an empty success.

## Architecture

```text
CLI  ──┐
       ├── Planner ── scheduler (pure) ── SQLite
HTTP ──┘     use cases     no clock, no database
```

| Piece | Role |
| --- | --- |
| `src/scheduler` | Ordering, dependencies, fitting work into open hours, risks. Tested without a database. |
| `src/planner` | Loads tasks and hours, calls the scheduler, stores the plan, learns durations. |
| `src/http` | Axum JSON API and Askama HTML. HTMX updates the page you are on. |
| `src/cli.rs` | The `planner` command. `--json` prints one JSON document. |
| `migrations/` | SQLite schema, applied when the database is opened. |

The web UI is server-rendered HTML: Today, Upcoming, Tasks, Completed, and Hours. Static files, including HTMX, are compiled into the binary, so the interface does not fetch anything from the internet.

## Build and run

Install a current stable Rust toolchain, then from this directory:

```bash
cargo run -- serve
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080). The database is created at `~/.local/share/adaptive-planner/planner.db` (or `./planner.db` when `HOME` is unset).

| Variable | Flag | Default |
| --- | --- | --- |
| `DATABASE_PATH` | `--db` | `~/.local/share/adaptive-planner/planner.db` |
| `BIND_ADDR` | `--bind` | `127.0.0.1` |
| `PORT` | `--port` | `8080` |

```bash
cargo run -- serve --bind 0.0.0.0 --port 8080
```

Binding `0.0.0.0` is how a phone on the same Wi-Fi opens the planner. There is no login. Use a network you trust. The server prints a likely LAN address when it can see one.

On an iPhone: open that address in Safari, tap Share, then Add to Home Screen. The installed icon opens the planner full screen. The computer running `planner serve` has to stay on; the phone is a window onto that local database, not a second copy.

Release build:

```bash
cargo build --release
./target/release/planner serve
```

## Using it

The Hours page is the weekly template (Monday is weekday 0) plus one-off blocks. A **blocked** block is time you cannot use, such as a shift. An **available** block adds time outside the template.

Add a task from the Today or Tasks page, or from the shell:

```bash
planner task add --title "Pay rent" --minutes 30 --priority 4 \
  --deadline 2026-12-10 --source finn --tag bills
planner plan week
planner today
planner done <id> --minutes 20
planner skip <id>
```

`--json` on any command prints machine-readable output. Ids in the CLI can be the full UUID or a unique prefix of at least four hex characters. The HTTP API always uses the full id.

`source` is a short name for who added the task: `steven`, `magna`, `claire`, `finn`, or any other single token. `tags` are free labels. Both can be filtered.

Commands, endpoints, and a Sunday / morning / evening workflow for an assistant are in [docs/AGENTS-API.md](docs/AGENTS-API.md).

## Tests

```bash
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

Scheduler tests cover deadline and priority order, dependencies, blocked time, skipped work, overdue rollover, splitting long tasks, recurrence, and duration learning. API tests cover create, duplicate titles, JSON errors, update, complete, skip, plans, hours, and the HTML shell.

## License

MIT. See [LICENSE](LICENSE). Copyright (c) 2026 Ouacshaman.

HTMX 2.0.4 is vendored under `static/js` (BSD-2-Clause). See `static/js/LICENSE.htmx.txt`.
