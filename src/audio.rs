//! Extracts audio with ffmpeg as 16 kHz mono PCM and reads it back in parts.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail, ensure};

use crate::config::CONFIG;

pub const RATE: usize = tinyasr::SAMPLE_RATE as usize;

/// 16-bit little-endian PCM, 16 kHz mono, no header.
const PCM_ARGS: [&str; 7] = ["-vn", "-ac", "1", "-ar", "16000", "-f", "s16le"];

/// Audio readable by sample range, so a long file does not have to fit in RAM.
pub trait Source {
    /// Total number of samples.
    fn len(&self) -> usize;
    /// Samples `start..end`, in [-1, 1].
    fn read(&mut self, start: usize, end: usize) -> Result<Vec<f32>>;
}

pub struct PcmFile {
    file: File,
    len: usize,
}

impl PcmFile {
    pub fn open(path: &Path) -> Result<PcmFile> {
        let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
        let len = file.metadata()?.len() as usize / 2;
        Ok(PcmFile { file, len })
    }

    /// Volume (mean, max) in dB, computed the same way as ffmpeg's volumedetect filter.
    pub fn volume(&mut self) -> Result<(f64, f64)> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut reader = BufReader::new(&self.file);
        let (mut buf, mut max, mut power) = (vec![0u8; 1 << 16], 0i32, 0f64);
        loop {
            let n = read_full(&mut reader, &mut buf)?;
            if n == 0 {
                break;
            }
            for s in samples(&buf[..n]) {
                max = max.max(i32::from(s).abs());
                power += f64::from(s) * f64::from(s);
            }
        }
        let mean = power / self.len.max(1) as f64;
        Ok((10.0 * (mean / 32768f64.powi(2)).log10(), 20.0 * (f64::from(max) / 32768.0).log10()))
    }

    /// Fails if the whole file is almost silent, to avoid a pointless recognition run. Not used for live
    /// chunks: a short silent chunk is normal there.
    pub fn ensure_not_silent(&mut self) -> Result<(f64, f64)> {
        let (mean, max) = self.volume()?;
        ensure!(
            max >= CONFIG.silence_max_db,
            "The audio is almost silent (mean {mean:.1} dB, max {max:.1} dB, threshold {:.0} dB). \
             Check the audio input device used for the recording.",
            CONFIG.silence_max_db
        );
        Ok((mean, max))
    }
}

impl Source for PcmFile {
    fn len(&self) -> usize {
        self.len
    }

    fn read(&mut self, start: usize, end: usize) -> Result<Vec<f32>> {
        let end = end.min(self.len);
        let mut buf = vec![0u8; end.saturating_sub(start) * 2];
        self.file.seek(SeekFrom::Start(start as u64 * 2))?;
        self.file.read_exact(&mut buf)?;
        Ok(to_f32(&buf))
    }
}

impl Source for Vec<f32> {
    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn read(&mut self, start: usize, end: usize) -> Result<Vec<f32>> {
        Ok(self.get(start..end.min(Vec::len(self))).unwrap_or_default().to_vec())
    }
}

/// Extracts the audio of `input` into the PCM file `output`.
pub fn extract(input: &Path, output: &Path) -> Result<()> {
    if !has_audio(input)? {
        bail!("The video has no audio stream, so subtitles cannot be created.");
    }
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(input)
        .args(PCM_ARGS)
        .arg(output)
        .output()
        .map_err(|e| missing("ffmpeg", e))?;
    ensure!(out.status.success(), "ffmpeg error: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

/// Converts short audio held in RAM (WAV from the browser) to 16 kHz mono samples.
pub fn decode_bytes(input: Vec<u8>) -> Result<Vec<f32>> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-i", "pipe:0"])
        .args(PCM_ARGS)
        .arg("pipe:1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| missing("ffmpeg", e))?;
    let mut stdin = child.stdin.take().context("ffmpeg has no stdin")?;
    // Written from another thread: ffmpeg reads and writes at once, so writing everything first would block on a full pipe.
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output()?;
    let _ = writer.join(); // fails if ffmpeg stops early; the reason is in stderr below
    ensure!(out.status.success(), "ffmpeg error: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(to_f32(&out.stdout))
}

fn has_audio(input: &Path) -> Result<bool> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"])
        .arg(input)
        .output()
        .map_err(|e| missing("ffprobe", e))?;
    ensure!(out.status.success(), "Cannot read the file: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(!out.stdout.trim_ascii().is_empty())
}

fn missing(program: &str, e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        anyhow!("{program} not found. Install ffmpeg first.")
    } else {
        anyhow!("Cannot run {program}: {e}")
    }
}

fn samples(bytes: &[u8]) -> impl Iterator<Item = i16> + '_ {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))
}

fn to_f32(bytes: &[u8]) -> Vec<f32> {
    samples(bytes).map(|s| f32::from(s) / 32768.0).collect()
}

/// Fills `buf` (unless the file ends), so a 2-byte sample is never split between two reads.
fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match reader.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm_file(samples: &[i16]) -> (tempfile::NamedTempFile, PcmFile) {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        for s in samples {
            f.write_all(&s.to_le_bytes()).unwrap();
        }
        let pcm = PcmFile::open(f.path()).unwrap();
        (f, pcm)
    }

    #[test]
    fn volume_of_square_wave() {
        let wave: Vec<i16> = (0..40_000).map(|i| if i % 2 == 0 { 16384 } else { -16384 }).collect();
        let (mean, max) = pcm_file(&wave).1.volume().unwrap();
        assert!((mean + 6.02).abs() < 0.01 && (max + 6.02).abs() < 0.01, "{mean} {max}");
    }

    #[test]
    fn silence_is_rejected() {
        assert!(pcm_file(&[0; 1000]).1.ensure_not_silent().is_err());
        assert!(pcm_file(&[0, 20000, 0]).1.ensure_not_silent().is_ok());
    }

    #[test]
    fn reads_a_range_and_clamps_the_end() {
        let (_f, mut pcm) = pcm_file(&[0, 16384, -16384, -32768]);
        assert_eq!(pcm.read(1, 3).unwrap(), [0.5, -0.5]);
        assert_eq!(pcm.read(3, 99).unwrap(), [-1.0]);
    }
}
