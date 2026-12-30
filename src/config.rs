//! Settings read from the `JP_VIDEO_SUB_*` environment variables.

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::LazyLock;

/// Technical and katakana words that are often misheard (e.g. in developer meetings). The beam search favors
/// them. Override with `JP_VIDEO_SUB_INITIAL_PROMPT`, separated by 、 or commas.
const DEFAULT_GLOSSARY: &str = "DEV環境、ステージング環境、本番環境、バックエンドAPI、フロントエンド、\
PR、プルリクエスト、レビュー、マージ、デプロイ、リリース、リポジトリ、\
Organization、要件定義、優先度、バグ、チケット、スプリント";

pub struct Config {
    pub language: String,
    /// Model file name in `models/` of the TinyASR repository, without `.tzf.gz`.
    pub asr_model: String,
    pub threads: usize,
    pub beam: usize,
    pub glossary: Vec<String>,
    /// A file whose maximum volume is below this (dB) counts as silent (e.g. Bandicam recorded from the
    /// wrong input device). Recordings with speech usually peak near 0 dB; a silent file measured
    /// about -67 dB.
    pub silence_max_db: f64,
    pub translate_src: String,
    pub translate_tgt: String,
    pub model_dir: PathBuf,
    pub data_dir: PathBuf,
    /// Videos processed at the same time; further jobs wait with status "queued".
    pub workers: usize,
    /// Videos and results are deleted after this many hours so the disk does not fill up.
    pub retention_hours: i64,
}

pub static CONFIG: LazyLock<Config> = LazyLock::new(|| {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let language = text("JP_VIDEO_SUB_LANGUAGE", "ja");
    Config {
        asr_model: text("JP_VIDEO_SUB_ASR_MODEL", &language),
        language,
        threads: number("JP_VIDEO_SUB_THREADS", cpus.min(4)).max(1),
        beam: number("JP_VIDEO_SUB_BEAM", tinyasr::DEFAULT_BEAM).max(1),
        glossary: split_glossary(
            &std::env::var("JP_VIDEO_SUB_INITIAL_PROMPT").unwrap_or_else(|_| DEFAULT_GLOSSARY.into()),
        ),
        silence_max_db: number("JP_VIDEO_SUB_SILENCE_MAX_DB", -50.0),
        translate_src: text("JP_VIDEO_SUB_TRANSLATE_SRC_LANG", "jpn_Jpan"),
        translate_tgt: text("JP_VIDEO_SUB_TRANSLATE_TGT_LANG", "vie_Latn"),
        model_dir: std::env::var_os("JP_VIDEO_SUB_MODEL_DIR").map_or_else(default_model_dir, PathBuf::from),
        data_dir: std::env::var_os("JP_VIDEO_SUB_DATA_DIR").map_or_else(|| "web_projects".into(), PathBuf::from),
        workers: number("JP_VIDEO_SUB_WORKERS", 2).max(1),
        retention_hours: number("JP_VIDEO_SUB_RETENTION_HOURS", 24),
    }
});

fn text(name: &str, default: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| default.into())
}

/// An invalid value stops the program and names the variable instead of silently using the default.
fn number<T: FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v.trim().parse().unwrap_or_else(|_| {
            eprintln!("❌ {name}={v:?} is not a valid number");
            std::process::exit(2);
        }),
        _ => default,
    }
}

fn default_model_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join(".cache/jp-video-sub/models")
}

fn split_glossary(s: &str) -> Vec<String> {
    s.split(['、', ',', '，', '\n']).map(str::trim).filter(|w| !w.is_empty()).map(Into::into).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glossary_accepts_both_commas() {
        assert_eq!(split_glossary("DEV環境、PR, バグ,,"), ["DEV環境", "PR", "バグ"]);
        assert!(split_glossary(" ").is_empty());
    }
}
