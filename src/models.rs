//! Downloads models to `JP_VIDEO_SUB_MODEL_DIR` on first use and reuses them afterwards.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::config::CONFIG;

// Each repository is pinned to a commit so the models never change unexpectedly.
const TINYASR: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models";
const NLLB: &str =
    "https://huggingface.co/JustFrederik/nllb-200-distilled-600M-ct2-int8/resolve/302d78f00e6fdb50a1064059df7c392b735e9d05";

const JA_SHA256: &str = "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7";
const VAD_SHA256: &str = "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13";
const NLLB_FILES: [(&str, Option<&str>); 4] = [
    ("config.json", None),
    ("shared_vocabulary.txt", None),
    ("tokenizer.json", Some("e316b82de11d0f951f370943b3c438311629547285129b0b81dadabd01bca665")),
    ("model.bin", Some("ed1beaf75134de7505315a5223162f56acff397eff6b50638a500d3936fe707b")),
];

/// Paths of (recognition model, Silero VAD), downloaded if missing.
pub fn asr_files() -> Result<(PathBuf, PathBuf)> {
    let name = &CONFIG.asr_model;
    let sha = (name == "ja").then_some(JA_SHA256);
    let asr = CONFIG.model_dir.join(format!("{name}.tzf"));
    let vad = CONFIG.model_dir.join("silero_vad.onnx");
    fetch(&format!("{TINYASR}/{name}.tzf.gz"), &asr, sha, true)?;
    fetch(&format!("{TINYASR}/silero_vad.onnx.gz"), &vad, Some(VAD_SHA256), true)?;
    Ok((asr, vad))
}

/// Directory of the NLLB-200 600M translation model (CTranslate2 int8, ~640 MB), downloaded if missing.
pub fn translator_dir() -> Result<PathBuf> {
    let dir = CONFIG.model_dir.join("nllb-200-distilled-600M-ct2-int8");
    for (name, sha) in NLLB_FILES {
        fetch(&format!("{NLLB}/{name}"), &dir.join(name), sha, false)?;
    }
    Ok(dir)
}

struct HashingReader<R> {
    inner: R,
    hash: Sha256,
    bytes: u64,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
}

/// Writes to a temporary file and renames it, so a file at `dest` is always complete and has the right hash.
fn fetch(url: &str, dest: &Path, sha256: Option<&str>, gzipped: bool) -> Result<()> {
    if dest.exists() {
        return Ok(());
    }
    let dir = dest.parent().context("invalid model path")?;
    fs::create_dir_all(dir).with_context(|| format!("Cannot create directory {}", dir.display()))?;
    eprintln!("⬇️  Downloading model {}...", dest.file_name().unwrap_or_default().to_string_lossy());

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut response = agent.get(url).call().with_context(|| format!("Cannot download the model from {url}"))?;
    let expected_len = response.body().content_length();
    let mut body = HashingReader { inner: response.body_mut().as_reader(), hash: Sha256::new(), bytes: 0 };

    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let copied = if gzipped {
        io::copy(&mut GzDecoder::new(&mut body), &mut tmp)
    } else {
        io::copy(&mut body, &mut tmp)
    };
    copied.with_context(|| format!("Download interrupted: {url}"))?;
    io::copy(&mut body, &mut io::sink())?;

    ensure!(expected_len.is_none_or(|n| n == body.bytes), "Incomplete download: {url}");
    if let Some(expected) = sha256 {
        let actual: String = body.hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        ensure!(actual == expected, "Wrong SHA-256 for {url}: {actual}");
    }
    tmp.flush()?;
    make_readable(tmp.as_file())?;
    tmp.persist(dest).with_context(|| format!("Cannot write {}", dest.display()))?;
    Ok(())
}

/// Temporary files are readable by their owner only; models in a shared volume need normal read permission.
fn make_readable(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
    Ok(())
}
