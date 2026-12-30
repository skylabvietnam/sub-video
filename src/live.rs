//! Live capture: the browser cuts audio at silences and sends each part as WAV over a WebSocket. Each part is
//! recognized, translated sentence by sentence and added to a kind="live" job, downloadable like an upload once stopped.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path as FsPath;

use anyhow::Result;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use chrono::Local;
use serde_json::json;

use crate::audio::{self, RATE};
use crate::db::Job;
use crate::subtitle::{Cue, format_time};
use crate::web::{App, new_id, now};
use crate::{asr, translate};

pub async fn connect(ws: WebSocketUpgrade, State(app): State<App>, Path(project_id): Path<String>) -> Response {
    ws.on_upgrade(move |socket| async move {
        if let Err(e) = run(socket, app, project_id).await {
            eprintln!("❌ Live: {e:#}");
        }
    })
}

/// Result files, appended after every sentence so a lost connection keeps what was already recognized.
struct Output {
    srt: File,
    txt: File,
    vi: File,
    count: usize,
}

impl Output {
    fn create(dir: &FsPath) -> Result<Output> {
        std::fs::create_dir_all(dir)?;
        let open = |name| OpenOptions::new().create(true).append(true).open(dir.join(name));
        Ok(Output { srt: open("output.srt")?, txt: open("output.txt")?, vi: open("output_vi.txt")?, count: 0 })
    }

    fn append(&mut self, start: f32, end: f32, text: &str, translated: &str) -> Result<()> {
        self.count += 1;
        let (from, to) = (format_time(start), format_time(end));
        write!(self.srt, "{}\n{from} --> {to}\n{text}\n{translated}\n\n", self.count)?;
        writeln!(self.txt, "{text}")?;
        writeln!(self.vi, "{translated}")?;
        Ok(())
    }
}

async fn run(mut socket: WebSocket, app: App, project_id: String) -> Result<()> {
    if app.db.project(&project_id)?.is_none() {
        let frame = CloseFrame { code: 4004, reason: "Project not found".into() };
        let _ = socket.send(Message::Close(Some(frame))).await;
        return Ok(());
    }
    let job_id = new_id();
    let mut output = Output::create(&app.job_dir(&project_id, &job_id))?;
    app.db.create_job(&Job {
        id: job_id.clone(),
        project_id,
        name: format!("Live {}", Local::now().format("%H:%M %d/%m")),
        status: "live".into(),
        percent: 0.0,
        message: Some("Recording live...".into()),
        created_at: now(),
        kind: "live".into(),
    })?;

    let result = receive(&mut socket, &app, &job_id, &mut output).await;
    app.db.set_progress(&job_id, 100.0, "")?;
    app.db.set_status(&job_id, "done", "Live session ended")?;
    result
}

async fn receive(socket: &mut WebSocket, app: &App, job_id: &str, output: &mut Output) -> Result<()> {
    let mut offset = 0.0f32;
    // The client closing the connection (recv returns None or an error) is the normal end of a live session.
    while let Some(Ok(message)) = socket.recv().await {
        let Message::Binary(wav) = message else { continue };
        let recognized = tokio::task::spawn_blocking(move || -> Result<(Vec<Cue>, f32)> {
            let pcm = audio::decode_bytes(wav.into())?;
            let seconds = pcm.len() as f32 / RATE as f32;
            Ok((asr::transcribe_chunk(pcm)?, seconds))
        })
        .await?;
        let (sentences, seconds) = match recognized {
            Ok(r) => r,
            Err(e) => {
                eprintln!("❌ Live: {e:#}");
                let _ = socket.send(Message::Text(json!({ "error": format!("{e:#}") }).to_string().into())).await;
                continue;
            }
        };
        for s in sentences {
            let (start, end, text) = (offset + s.start, offset + s.end, s.text);
            let source = text.clone();
            let translated = match tokio::task::spawn_blocking(move || translate::translate(&source)).await? {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("❌ Translation: {e:#}");
                    String::new()
                }
            };
            output.append(start, end, &text, &translated)?;
            // The client may be gone; keep going because the results are in the files.
            let event = json!({ "text": text, "translated": translated, "start": start, "end": end });
            let _ = socket.send(Message::Text(event.to_string().into())).await;
        }
        offset += seconds;
        app.db.set_status(job_id, "live", &format!("Recording live... ({})", format_time(offset)))?;
    }
    Ok(())
}
