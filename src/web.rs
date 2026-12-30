//! Web UI: projects, video upload, progress, result download.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use chrono::{Local, NaiveDateTime, TimeDelta};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use crate::audio::PcmFile;
use crate::config::CONFIG;
use crate::db::{Db, Job, Project};
use crate::{asr, audio, live};

const INDEX_HTML: &str = include_str!("../static/index.html");
const CLEANUP_INTERVAL: Duration = Duration::from_secs(30 * 60);

pub type App = Arc<AppState>;

pub struct AppState {
    pub db: Db,
    data_dir: PathBuf,
    /// Limits how many videos are processed at once; later jobs queue in order.
    slots: Semaphore,
    active: Mutex<HashMap<String, Arc<ActiveJob>>>,
}

#[derive(Default)]
struct ActiveJob {
    cancelled: AtomicBool,
    /// Has left the queue. Only changed while holding the `active` lock.
    started: AtomicBool,
}

impl AppState {
    pub fn job_dir(&self, project_id: &str, job_id: &str) -> PathBuf {
        self.data_dir.join(project_id).join("jobs").join(job_id)
    }

    fn active(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<ActiveJob>>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Errors are sent to the client as `{"detail": "..."}`.
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "detail": self.1 }))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> ApiError {
        let e = e.into();
        eprintln!("❌ {e:#}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Server error".into())
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn not_found(what: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, what.into())
}

fn bad_request(why: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, why.into())
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

pub fn now() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

pub async fn serve(host: &str, port: u16) -> Result<()> {
    let data_dir = CONFIG.data_dir.clone();
    std::fs::create_dir_all(&data_dir).with_context(|| format!("Cannot create {}", data_dir.display()))?;
    let app = Arc::new(AppState {
        db: Db::open(&data_dir.join("db.sqlite3"))?,
        data_dir,
        slots: Semaphore::new(CONFIG.workers),
        active: Mutex::default(),
    });

    let cleaner = app.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(CLEANUP_INTERVAL);
        loop {
            tick.tick().await;
            if let Err(e) = delete_expired(&cleaner) {
                eprintln!("❌ Deleting expired jobs: {e:#}");
            }
        }
    });

    let listener = tokio::net::TcpListener::bind((host, port))
        .await
        .with_context(|| format!("Cannot listen on {host}:{port}"))?;
    println!("🌐 http://{}", listener.local_addr()?);
    tokio::select! {
        r = axum::serve(listener, router(app)) => r?,
        _ = shutdown() => {}
    }
    Ok(())
}

/// Ctrl-C, or SIGTERM from `docker stop`.
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn router(app: App) -> Router {
    Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .route("/index.html", get(|| async { Html(INDEX_HTML) }))
        .route("/api/projects", get(list_projects).post(create_project))
        .route("/api/projects/{project_id}", get(get_project))
        .route("/api/projects/{project_id}/videos", get(list_jobs).post(upload))
        .route("/api/projects/{project_id}/videos/{job_id}", get(get_job))
        .route("/api/projects/{project_id}/videos/{job_id}/cancel", post(cancel_job))
        .route("/api/projects/{project_id}/videos/{job_id}/download/{kind}", get(download))
        .route("/ws/projects/{project_id}/live", any(live::connect))
        .layer(DefaultBodyLimit::disable()) // videos can be several GB
        .with_state(app)
}

// --- projects -----------------------------------------------------------------

#[derive(Deserialize)]
struct NewProject {
    name: String,
}

async fn create_project(State(app): State<App>, Json(body): Json<NewProject>) -> ApiResult<Json<Project>> {
    let name = body.name.trim();
    if name.is_empty() {
        return Err(bad_request("Project name must not be empty"));
    }
    let project = Project { id: new_id(), name: name.into(), created_at: now() };
    app.db.create_project(&project)?;
    Ok(Json(project))
}

async fn list_projects(State(app): State<App>) -> ApiResult<Json<Vec<Project>>> {
    Ok(Json(app.db.projects()?))
}

async fn get_project(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Json<Project>> {
    Ok(Json(require_project(&app, &id)?))
}

fn require_project(app: &App, id: &str) -> ApiResult<Project> {
    app.db.project(id)?.ok_or_else(|| not_found("Project not found"))
}

// --- videos (jobs) in a project ------------------------------------------------

fn require_job(app: &App, project_id: &str, job_id: &str) -> ApiResult<Job> {
    app.db
        .job(job_id)?
        .filter(|j| j.project_id == project_id)
        .ok_or_else(|| not_found("Video not found"))
}

async fn list_jobs(State(app): State<App>, Path(project_id): Path<String>) -> ApiResult<Json<Vec<Job>>> {
    require_project(&app, &project_id)?;
    Ok(Json(app.db.jobs(&project_id)?))
}

async fn get_job(State(app): State<App>, Path((project_id, job_id)): Path<(String, String)>) -> ApiResult<Json<Job>> {
    Ok(Json(require_job(&app, &project_id, &job_id)?))
}

async fn upload(
    State(app): State<App>,
    Path(project_id): Path<String>,
    mut form: Multipart,
) -> ApiResult<Json<Job>> {
    require_project(&app, &project_id)?;
    while let Some(mut field) = form.next_field().await.map_err(|e| bad_request(&e.body_text()))? {
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().filter(|n| !n.is_empty()).unwrap_or("video").to_string();
        let job_id = new_id();
        let dir = app.job_dir(&project_id, &job_id);
        tokio::fs::create_dir_all(&dir).await?;
        let video = dir.join(format!("input.{}", extension(&name)));

        let saved: ApiResult<()> = async {
            let mut file = tokio::fs::File::create(&video).await?;
            while let Some(chunk) = field.chunk().await.map_err(|e| bad_request(&e.body_text()))? {
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            Ok(())
        }
        .await;
        if let Err(e) = saved {
            let _ = tokio::fs::remove_dir_all(&dir).await; // the directory just created for this failed upload
            return Err(e);
        }

        let job = Job {
            id: job_id,
            project_id,
            name,
            status: "queued".into(),
            percent: 0.0,
            message: Some("Waiting...".into()),
            created_at: now(),
            kind: "upload".into(),
        };
        app.db.create_job(&job)?;
        enqueue(&app, &job.id, dir, video);
        return Ok(Json(job));
    }
    Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "Missing file field".into()))
}

/// File extension sent by the client; letters and digits only, because it becomes part of a file name on disk.
fn extension(name: &str) -> &str {
    FsPath::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("mp4")
}

async fn cancel_job(
    State(app): State<App>,
    Path((project_id, job_id)): Path<(String, String)>,
) -> ApiResult<Json<Job>> {
    let job = require_job(&app, &project_id, &job_id)?;
    if matches!(job.status.as_str(), "done" | "error" | "cancelled") {
        return Err(bad_request("The video is already finished and cannot be cancelled"));
    }
    {
        let active = app.active();
        if let Some(a) = active.get(&job_id) {
            a.cancelled.store(true, Ordering::Relaxed);
            if a.started.load(Ordering::Relaxed) {
                // Running: the job stops itself at its next check.
                app.db.set_status(&job_id, "cancelling", "Cancelling...")?;
            } else {
                app.db.set_status(&job_id, "cancelled", "Cancelled")?;
            }
        }
    }
    Ok(Json(require_job(&app, &project_id, &job_id)?))
}

async fn download(
    State(app): State<App>,
    Path((project_id, job_id, kind)): Path<(String, String, String)>,
) -> ApiResult<Response> {
    let (file, suffix) = match kind.as_str() {
        "srt" => ("output.srt", ".srt"),
        "txt" => ("output.txt", ".txt"),
        "vi_txt" => ("output_vi.txt", "_vi.txt"),
        _ => return Err(bad_request("Invalid file type")),
    };
    let job = require_job(&app, &project_id, &job_id)?;
    let bytes = match tokio::fs::read(app.job_dir(&project_id, &job_id).join(file)).await {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_found("File is not ready")),
        Err(e) => return Err(e.into()),
    };
    let stem = FsPath::new(&job.name).file_stem().map_or("output".into(), |s| s.to_string_lossy());
    let name = format!("{stem}{suffix}");
    let disposition = format!("attachment; filename*=UTF-8''{}", utf8_percent_encode(&name, NON_ALPHANUMERIC));
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&disposition)?);
    Ok((headers, bytes).into_response())
}

// --- background processing -----------------------------------------------------

fn enqueue(app: &App, job_id: &str, dir: PathBuf, video: PathBuf) {
    let (app, job_id) = (app.clone(), job_id.to_string());
    let active = Arc::new(ActiveJob::default());
    app.active().insert(job_id.clone(), active.clone());
    tokio::spawn(async move {
        let Ok(_slot) = app.slots.acquire().await else { return };
        {
            let mut jobs = app.active();
            if active.cancelled.load(Ordering::Relaxed) {
                jobs.remove(&job_id);
                return;
            }
            active.started.store(true, Ordering::Relaxed);
        }
        let (worker_app, worker_id, worker_job) = (app.clone(), job_id.clone(), active.clone());
        let result = tokio::task::spawn_blocking(move || {
            process(&worker_app.db, &worker_id, &dir, &video, &worker_job.cancelled)
        })
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("Processing failed: {e}")));

        let mut jobs = app.active();
        let saved = match result {
            Ok(()) => app.db.set_progress(&job_id, 100.0, "").and_then(|()| app.db.set_status(&job_id, "done", "Done")),
            Err(_) if active.cancelled.load(Ordering::Relaxed) => app.db.set_status(&job_id, "cancelled", "Cancelled"),
            Err(e) => app.db.set_status(&job_id, "error", &format!("{e:#}")),
        };
        if let Err(e) = saved {
            eprintln!("❌ Cannot save the status of job {job_id}: {e:#}");
        }
        jobs.remove(&job_id);
    });
}

fn process(db: &Db, job_id: &str, dir: &FsPath, video: &FsPath, cancelled: &AtomicBool) -> Result<()> {
    let check = || if cancelled.load(Ordering::Relaxed) { bail!("Cancelled") } else { Ok(()) };

    db.set_status(job_id, "extracting", "Extracting audio...")?;
    let pcm = tempfile::Builder::new().prefix("audio").suffix(".pcm").tempfile_in(dir)?;
    audio::extract(video, pcm.path())?;
    let mut source = PcmFile::open(pcm.path())?;
    source.ensure_not_silent()?;
    check()?;

    db.set_status(job_id, "transcribing", "Loading model...")?;
    asr::models()?;
    check()?;

    db.set_progress(job_id, 0.0, "Recognizing speech...")?;
    let mut last_text = "Recognizing speech...".to_string();
    asr::transcribe(&mut source, &dir.join("output.srt"), &dir.join("output.txt"), |percent, text| {
        check()?;
        if let Some(t) = text {
            last_text = t.to_string();
        }
        db.set_progress(job_id, (f64::from(percent) * 10.0).round() / 10.0, &last_text)
    })
}

fn delete_expired(app: &App) -> Result<()> {
    let cutoff = Local::now().naive_local() - TimeDelta::hours(CONFIG.retention_hours);
    for job in app.db.all_jobs()? {
        let Ok(created) = job.created_at.parse::<NaiveDateTime>() else { continue };
        if created < cutoff {
            let _ = std::fs::remove_dir_all(app.job_dir(&job.project_id, &job.id));
            app.db.delete_job(&job.id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_extension_is_safe() {
        assert_eq!(extension("会議.MOV"), "MOV");
        assert_eq!(extension("video"), "mp4");
        assert_eq!(extension("a.b/../../x"), "mp4");
        assert_eq!(extension("a.m p4"), "mp4");
    }

    #[test]
    fn timestamps_round_trip_and_match_python_isoformat() {
        assert!(now().parse::<NaiveDateTime>().is_ok());
        assert!("2026-09-25T19:16:03.123456".parse::<NaiveDateTime>().is_ok());
    }
}
