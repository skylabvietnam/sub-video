//! Projects and jobs in SQLite. The schema matches the earlier Python version, so an existing `db.sqlite3` still works.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub status: String,
    pub percent: f64,
    pub message: Option<String>,
    pub created_at: String,
    pub kind: String,
}

pub struct Db(Mutex<Connection>);

const JOB_COLUMNS: &str = "id, project_id, name, status, percent, message, created_at, kind";

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                name TEXT NOT NULL,
                status TEXT NOT NULL,
                percent REAL NOT NULL DEFAULT 0,
                message TEXT,
                created_at TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'upload'
            );",
        )?;
        // Databases created before the live feature have no kind column.
        if !conn.column_exists(None, "jobs", "kind")? {
            conn.execute("ALTER TABLE jobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'upload'", [])?;
        }
        Ok(Db(Mutex::new(conn)))
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn create_project(&self, p: &Project) -> Result<()> {
        self.conn().execute(
            "INSERT INTO projects (id, name, created_at) VALUES (?, ?, ?)",
            params![p.id, p.name, p.created_at],
        )?;
        Ok(())
    }

    pub fn project(&self, id: &str) -> Result<Option<Project>> {
        let conn = self.conn();
        Ok(conn.query_row("SELECT id, name, created_at FROM projects WHERE id = ?", [id], project).optional()?)
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        let conn = self.conn();
        let mut q = conn.prepare("SELECT id, name, created_at FROM projects ORDER BY created_at DESC")?;
        Ok(q.query_map([], project)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_job(&self, j: &Job) -> Result<()> {
        self.conn().execute(
            &format!("INSERT INTO jobs ({JOB_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"),
            params![j.id, j.project_id, j.name, j.status, j.percent, j.message, j.created_at, j.kind],
        )?;
        Ok(())
    }

    pub fn set_status(&self, id: &str, status: &str, message: &str) -> Result<()> {
        self.conn().execute("UPDATE jobs SET status = ?, message = ? WHERE id = ?", params![status, message, id])?;
        Ok(())
    }

    pub fn set_progress(&self, id: &str, percent: f64, message: &str) -> Result<()> {
        self.conn().execute("UPDATE jobs SET percent = ?, message = ? WHERE id = ?", params![percent, message, id])?;
        Ok(())
    }

    pub fn job(&self, id: &str) -> Result<Option<Job>> {
        let conn = self.conn();
        Ok(conn.query_row(&format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?"), [id], job).optional()?)
    }

    pub fn jobs(&self, project_id: &str) -> Result<Vec<Job>> {
        let conn = self.conn();
        let mut q =
            conn.prepare(&format!("SELECT {JOB_COLUMNS} FROM jobs WHERE project_id = ? ORDER BY created_at DESC"))?;
        Ok(q.query_map([project_id], job)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn all_jobs(&self) -> Result<Vec<Job>> {
        let conn = self.conn();
        let mut q = conn.prepare(&format!("SELECT {JOB_COLUMNS} FROM jobs"))?;
        Ok(q.query_map([], job)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_job(&self, id: &str) -> Result<()> {
        self.conn().execute("DELETE FROM jobs WHERE id = ?", [id])?;
        Ok(())
    }
}

fn project(r: &Row) -> rusqlite::Result<Project> {
    Ok(Project { id: r.get(0)?, name: r.get(1)?, created_at: r.get(2)? })
}

fn job(r: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        status: r.get(3)?,
        percent: r.get(4)?,
        message: r.get(5)?,
        created_at: r.get(6)?,
        kind: r.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_a_database_without_the_kind_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite3");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE jobs (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, name TEXT NOT NULL,
                 status TEXT NOT NULL, percent REAL NOT NULL DEFAULT 0, message TEXT, created_at TEXT NOT NULL);
                 INSERT INTO jobs VALUES ('j', 'p', 'a.mp4', 'done', 100, NULL, '2026-01-01T00:00:00');",
            )
            .unwrap();
        let db = Db::open(&path).unwrap();
        let job = db.job("j").unwrap().unwrap();
        assert_eq!((job.kind.as_str(), job.percent, job.message), ("upload", 100.0, None));
        db.set_progress("j", 12.5, "x").unwrap();
        db.set_status("j", "error", "y").unwrap();
        let job = db.jobs("p").unwrap().remove(0);
        assert_eq!((job.status.as_str(), job.percent, job.message.as_deref()), ("error", 12.5, Some("y")));
        db.delete_job("j").unwrap();
        assert!(db.all_jobs().unwrap().is_empty());
    }
}
