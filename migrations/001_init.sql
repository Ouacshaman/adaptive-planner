-- Local planner schema. Titles are not unique: recurring chores and
-- repeated errands are allowed to share a name. Identity is the id.

CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    priority INTEGER NOT NULL DEFAULT 3 CHECK (priority BETWEEN 1 AND 5),
    deadline TEXT,
    estimate_minutes INTEGER NOT NULL CHECK (estimate_minutes BETWEEN 1 AND 1440),
    initial_estimate_minutes INTEGER NOT NULL CHECK (initial_estimate_minutes BETWEEN 1 AND 1440),
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'completed')),
    recurrence TEXT NOT NULL DEFAULT 'none' CHECK (recurrence IN ('none', 'daily', 'weekdays', 'weekly', 'monthly')),
    recurrence_interval INTEGER NOT NULL DEFAULT 1 CHECK (recurrence_interval BETWEEN 1 AND 366),
    anchor_date TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'steven',
    tags TEXT NOT NULL DEFAULT '[]',
    snooze_until TEXT,
    defer_until TEXT,
    skip_count INTEGER NOT NULL DEFAULT 0 CHECK (skip_count >= 0),
    flagged INTEGER NOT NULL DEFAULT 0 CHECK (flagged IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT
);

CREATE INDEX idx_tasks_status ON tasks(status);
CREATE INDEX idx_tasks_source ON tasks(source);
CREATE INDEX idx_tasks_deadline ON tasks(deadline);

CREATE TABLE task_dependencies (
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    depends_on_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, depends_on_id),
    CHECK (task_id <> depends_on_id)
);

-- weekday: 0 = Monday ... 6 = Sunday. Minutes are from local midnight.
CREATE TABLE availability_windows (
    id TEXT PRIMARY KEY,
    weekday INTEGER NOT NULL CHECK (weekday BETWEEN 0 AND 6),
    start_minute INTEGER NOT NULL CHECK (start_minute >= 0 AND start_minute < 1440),
    end_minute INTEGER NOT NULL CHECK (end_minute > 0 AND end_minute <= 1440),
    label TEXT NOT NULL DEFAULT '',
    CHECK (end_minute > start_minute)
);

CREATE TABLE time_blocks (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('blocked', 'available')),
    starts_at TEXT NOT NULL,
    ends_at TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    CHECK (ends_at > starts_at)
);

CREATE INDEX idx_time_blocks_start ON time_blocks(starts_at);

CREATE TABLE plan_blocks (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    occurrence_date TEXT,
    starts_at TEXT NOT NULL,
    ends_at TEXT NOT NULL,
    minutes INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_plan_blocks_start ON plan_blocks(starts_at);
CREATE INDEX idx_plan_blocks_task ON plan_blocks(task_id);

CREATE TABLE occurrences (
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    occurrence_date TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('completed', 'skipped')),
    PRIMARY KEY (task_id, occurrence_date)
);

CREATE TABLE history (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    occurrence_date TEXT,
    action TEXT NOT NULL CHECK (action IN ('completed', 'skipped', 'snoozed')),
    estimate_minutes INTEGER,
    actual_minutes INTEGER,
    note TEXT NOT NULL DEFAULT '',
    at TEXT NOT NULL
);

CREATE INDEX idx_history_at ON history(at);

CREATE TABLE risks (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    occurrence_date TEXT,
    title TEXT NOT NULL,
    reason TEXT NOT NULL,
    detail TEXT NOT NULL
);

CREATE TABLE unscheduled (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    occurrence_date TEXT,
    title TEXT NOT NULL,
    remaining_minutes INTEGER NOT NULL,
    reason TEXT NOT NULL
);

CREATE TABLE plan_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    range_start TEXT NOT NULL,
    range_end TEXT NOT NULL,
    generated_at TEXT NOT NULL
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

INSERT INTO settings (key, value) VALUES
    ('buffer_minutes', '10'),
    ('max_session_minutes', '90'),
    ('skip_flag_threshold', '3');

-- 08:00–21:00 every day so the app is usable before hours are customized.
INSERT INTO availability_windows (id, weekday, start_minute, end_minute, label) VALUES
    ('00000000-0000-4000-8000-000000000001', 0, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000002', 1, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000003', 2, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000004', 3, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000005', 4, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000006', 5, 480, 1260, ''),
    ('00000000-0000-4000-8000-000000000007', 6, 480, 1260, '');
