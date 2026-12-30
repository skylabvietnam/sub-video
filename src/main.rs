mod asr;
mod audio;
mod config;
mod db;
mod live;
mod models;
mod subtitle;
mod translate;
mod web;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};

use crate::config::CONFIG;

const MEDIA_EXTENSIONS: [&str; 6] = ["mp4", "mkv", "avi", "mov", "webm", "m4a"];

const USAGE: &str = "\
Usage:
  jp-video-sub [FILE]                          Write .srt and .txt next to FILE; without FILE, use the
                                               only video/audio file in . or video/
  jp-video-sub serve [--host H] [--port P]     Run the web UI (default 127.0.0.1:8000)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["serve", options @ ..] => serve(options),
        [] => find_media().and_then(|f| transcribe(&f)),
        [file] => transcribe(Path::new(file)),
        _ => Err(anyhow::anyhow!("Invalid arguments\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("❌ {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn serve(options: &[&str]) -> Result<()> {
    let (mut host, mut port) = ("127.0.0.1", 8000);
    for pair in options.chunks(2) {
        match pair {
            ["--host", h] => host = h,
            ["--port", p] => port = p.parse().with_context(|| format!("Invalid port: {p}"))?,
            _ => bail!("Invalid arguments\n{USAGE}"),
        }
    }
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(web::serve(host, port));
    // Do not wait for a running job, or Ctrl-C would hang until recognition finishes.
    runtime.shutdown_background();
    result
}

fn find_media() -> Result<PathBuf> {
    for dir in [".", "video"] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| is_media(p)).collect())
            .unwrap_or_default();
        files.sort();
        match files.len() {
            0 => continue,
            1 => return Ok(files.remove(0)),
            _ => {
                let list: String = files.iter().map(|f| format!("\n - {}", f.display())).collect();
                bail!("More than one video/audio file:{list}");
            }
        }
    }
    bail!("No video/audio file found")
}

fn is_media(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MEDIA_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn transcribe(input: &Path) -> Result<()> {
    ensure!(input.is_file(), "File does not exist: {}", input.display());
    println!("🎬 Input: {}", input.display());

    println!("🔊 Extracting audio...");
    let t = Instant::now();
    let pcm = tempfile::Builder::new().prefix("jp-video-sub").suffix(".pcm").tempfile()?;
    audio::extract(input, pcm.path())?;
    println!("✅ Audio extracted ({:.1}s)", t.elapsed().as_secs_f32());
    let mut source = audio::PcmFile::open(pcm.path())?;
    let (mean, max) = source.ensure_not_silent()?;
    println!("🔈 Volume: mean {mean:.1} dB, max {max:.1} dB");

    println!("🧠 Loading tinyasr model '{}'...", CONFIG.asr_model);
    let t = Instant::now();
    asr::models()?;
    println!("✅ Model ready ({:.1}s)", t.elapsed().as_secs_f32());

    println!("📝 Recognizing speech...");
    let t = Instant::now();
    let (srt, txt) = (input.with_extension("srt"), input.with_extension("txt"));
    asr::transcribe(&mut source, &srt, &txt, |percent, text| {
        if let Some(text) = text {
            println!("  ({percent:.1}% | {:.1}s) {text}", t.elapsed().as_secs_f32());
        }
        Ok(())
    })?;
    println!("✅ Recognition finished ({:.1}s)", t.elapsed().as_secs_f32());
    println!("✅ Done → {}", srt.display());
    println!("✅ Done → {}", txt.display());
    Ok(())
}
