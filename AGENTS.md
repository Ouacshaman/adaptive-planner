# Adaptive Planner

## Architecture

- Rust is the application language. One binary serves the site, the JSON API, and the CLI.
- SQLite is the database. Schema changes go in `migrations/` and run when the database opens.
- The scheduler in `src/scheduler` is pure: it must not read the clock, the environment, or the database. Pass "now" in.
- `src/planner` is the use-case layer shared by HTTP and the CLI.
- HTML is server-rendered with Askama. HTMX is for partial updates. Keep JavaScript in `static/js/app.js` small.
- Do not add a frontend framework, Node, or a second datastore.

## Interface

- Semantic HTML. The UI has to work on a phone and a laptop, including by keyboard.
- Put HTMX attributes on the control that triggers them.
- Bind `127.0.0.1` unless the operator asks for LAN access. There is no authentication.

## Changes

- Keep a change small and in the layer that owns it.
- A new scheduling rule needs a unit test in `src/scheduler` that does not open a database.
- After Rust changes, run `cargo test`, `cargo clippy -- -D warnings`, and `cargo fmt --check`.
