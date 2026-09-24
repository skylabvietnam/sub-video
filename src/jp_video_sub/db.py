import contextlib
import os
import sqlite3
import threading

_lock = threading.Lock()
_db_path = None


def init(base_dir):
    """Set the sqlite file location and create tables if needed."""
    global _db_path
    os.makedirs(base_dir, exist_ok=True)
    _db_path = os.path.join(base_dir, "db.sqlite3")

    with _lock, _connect() as conn:
        conn.execute("""
            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL
            )
        """)
        conn.execute("""
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                name TEXT NOT NULL,
                status TEXT NOT NULL,
                percent REAL NOT NULL DEFAULT 0,
                message TEXT,
                created_at TEXT NOT NULL
            )
        """)


@contextlib.contextmanager
def _connect():
    conn = sqlite3.connect(_db_path, timeout=30)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    try:
        yield conn
        conn.commit()
    finally:
        conn.close()


def create_project(project_id, name, created_at):
    with _lock, _connect() as conn:
        conn.execute(
            "INSERT INTO projects (id, name, created_at) VALUES (?, ?, ?)",
            (project_id, name, created_at),
        )


def get_project(project_id):
    with _lock, _connect() as conn:
        row = conn.execute("SELECT * FROM projects WHERE id = ?", (project_id,)).fetchone()
        return dict(row) if row else None


def list_projects():
    with _lock, _connect() as conn:
        rows = conn.execute("SELECT * FROM projects ORDER BY created_at DESC").fetchall()
        return [dict(r) for r in rows]


def create_job(job_id, project_id, name, status, percent, message, created_at):
    with _lock, _connect() as conn:
        conn.execute(
            """INSERT INTO jobs (id, project_id, name, status, percent, message, created_at)
               VALUES (?, ?, ?, ?, ?, ?, ?)""",
            (job_id, project_id, name, status, percent, message, created_at),
        )


def update_job(job_id, **fields):
    if not fields:
        return
    cols = ", ".join(f"{k} = ?" for k in fields)
    values = list(fields.values()) + [job_id]
    with _lock, _connect() as conn:
        conn.execute(f"UPDATE jobs SET {cols} WHERE id = ?", values)


def get_job(job_id):
    with _lock, _connect() as conn:
        row = conn.execute("SELECT * FROM jobs WHERE id = ?", (job_id,)).fetchone()
        return dict(row) if row else None


def list_jobs(project_id):
    with _lock, _connect() as conn:
        rows = conn.execute(
            "SELECT * FROM jobs WHERE project_id = ? ORDER BY created_at DESC",
            (project_id,),
        ).fetchall()
        return [dict(r) for r in rows]


def list_all_jobs():
    with _lock, _connect() as conn:
        rows = conn.execute("SELECT * FROM jobs").fetchall()
        return [dict(r) for r in rows]


def delete_job(job_id):
    with _lock, _connect() as conn:
        conn.execute("DELETE FROM jobs WHERE id = ?", (job_id,))
