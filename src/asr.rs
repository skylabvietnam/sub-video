//! Speech recognition with tinyasr.

use std::sync::{Mutex, OnceLock};

use anyhow::{Result, anyhow};
use tinyasr::{Models, Transcription, Word};

use crate::audio::{RATE, Source};
use crate::config::CONFIG;
use crate::subtitle::{self, is_sentence_end};

/// Samples read at a time (10 seconds).
const READ: usize = 10 * RATE;
/// A gap at least this long (seconds) is decoded again: at the start of the file or after a sentence end (a short
/// sentence may be missing), and inside a sentence. A low threshold there turns hesitations into junk text.
const MIN_GAP_AFTER_SENTENCE: f32 = 1.2;
const MIN_GAP: f32 = 2.0;
/// Seconds of silence put before the audio: the model drops the first phrase if speech starts at the very first sample.
const LEAD_IN: f32 = 0.5;
/// Audio kept before a gap when decoding it again, so the first word is not cut.
const GAP_LEAD: f32 = 0.3;
/// A fragment shorter than this that touches the next word is the start of that same word, heard twice.
const MIN_FRAGMENT_CHARS: usize = 3;
const FRAGMENT_REACH: f32 = 0.5;

/// Models shared by all jobs; the first call downloads and loads them.
pub fn models() -> Result<&'static Models> {
    static MODELS: OnceLock<Models> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    let _guard = LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = MODELS.get() {
        return Ok(m);
    }
    let (asr, vad) = crate::models::asr_files()?;
    let mut m = Models::load_file(asr, vad).map_err(|e| anyhow!("Cannot load the recognition model: {e}"))?;
    m.set_threads(CONFIG.threads);
    Ok(MODELS.get_or_init(|| m))
}

/// Recognizes all of `src`. `emit(seconds processed, new words)` is called in time order, and with an empty list
/// after every 10 seconds of audio read; return an error from `emit` to stop early.
///
/// On hard-to-hear audio this model's beam search often leaves out whole sentences, while greedy decoding of just
/// that part usually finds them. So every long enough gap between words (see [`MIN_GAP`]) is decoded again greedily.
/// Real silence is skipped by the VAD and costs almost nothing.
pub fn recognize(src: &mut dyn Source, mut emit: impl FnMut(f32, Vec<Word>) -> Result<()>) -> Result<()> {
    let m = models()?;
    let total = src.len();
    let mut pass = start(m, CONFIG.beam)?;
    let glossary: Vec<&str> = CONFIG.glossary.iter().map(String::as_str).collect();
    pass.set_context_phrases(&glossary, tinyasr::DEFAULT_CONTEXT_SCORE);

    let mut read = 0;
    let mut heard = Heard { until: 0.0, sentence_ended: true };
    loop {
        while let Some(piece) = pass.next() {
            let piece = clean(piece, 0.0);
            let mut out = Vec::with_capacity(piece.len());
            for (i, w) in piece.iter().enumerate() {
                if heard.gap_before(w.start) {
                    out.extend(refill(m, src, heard, w.start, &piece[i..])?);
                }
                heard.add(w);
                out.push(w.clone());
            }
            emit(position(&pass), out)?;
        }
        if read >= total {
            break;
        }
        let end = (read + READ).min(total);
        pass.push(&src.read(read, end)?);
        read = end;
        if read == total {
            pass.finish();
        }
        emit(position(&pass), Vec::new())?;
    }

    let duration = total as f32 / RATE as f32;
    if heard.gap_before(duration) {
        let tail = refill(m, src, heard, duration, &[])?;
        emit(duration, tail)?;
    }
    Ok(())
}

/// How far text has been found.
#[derive(Clone, Copy)]
struct Heard {
    until: f32,
    sentence_ended: bool,
}

impl Heard {
    fn add(&mut self, w: &Word) {
        self.until = self.until.max(w.end);
        self.sentence_ended = is_sentence_end(&w.text);
    }

    /// Whether the time from here to second `next` is long enough to decode again.
    fn gap_before(&self, next: f32) -> bool {
        next - self.until >= if self.sentence_ended { MIN_GAP_AFTER_SENTENCE } else { MIN_GAP }
    }
}

/// Words heard between `after` and second `to` when that part is decoded on its own, greedily. One pass usually
/// recovers only one of the missing sentences, so what is still empty is decoded again until no more text comes out.
fn refill(m: &Models, src: &mut dyn Source, after: Heard, to: f32, next: &[Word]) -> Result<Vec<Word>> {
    let from = after.until;
    let offset = (from - GAP_LEAD).max(0.0);
    let (mut read, end) = ((offset * RATE as f32) as usize, ((to * RATE as f32) as usize).min(src.len()));
    let mut pass = start(m, 1)?;
    let mut words = Vec::new();
    while read < end {
        let stop = (read + READ).min(end);
        pass.push(&src.read(read, stop)?);
        read = stop;
        if read == end {
            pass.finish();
        }
        for piece in pass.by_ref() {
            words.extend(clean(piece, offset));
        }
    }
    words.retain(|w| (from..to).contains(&((w.start + w.end) / 2.0)));
    drop_overlap(&mut words, next, to);
    if words.is_empty() {
        return Ok(words);
    }

    let mut out = Vec::with_capacity(words.len());
    // A sub-gap must be clearly shorter, or a zero-length word at the edge would decode the same gap forever.
    let shorter = |start: f32, end: f32| end - start < to - from - 0.1;
    let mut heard = after;
    for (i, w) in words.iter().enumerate() {
        if heard.gap_before(w.start) && shorter(heard.until, w.start) {
            out.extend(refill(m, src, heard, w.start, &words[i..])?);
        }
        heard.add(w);
        out.push(w.clone());
    }
    if heard.gap_before(to) && shorter(heard.until, to) {
        out.extend(refill(m, src, heard, to, next)?);
    }
    Ok(out)
}

/// A new decoding pass that already has [`LEAD_IN`] seconds of silence at its start.
fn start(m: &Models, beam: usize) -> Result<Transcription<'_>> {
    let mut pass = Transcription::new(m, &CONFIG.language, beam).map_err(|e| anyhow!(e))?;
    pass.push(&vec![0.0; (LEAD_IN * RATE as f32) as usize]);
    Ok(pass)
}

/// Seconds of real audio `pass` has processed.
fn position(pass: &Transcription) -> f32 {
    (pass.position() - LEAD_IN).max(0.0)
}

/// Moves times back to the original audio (`offset`: the second where the pass started). The model adds "..." when
/// the audio stops inside a sentence; nobody said that, so it is removed.
fn clean(piece: Vec<Word>, offset: f32) -> Vec<Word> {
    let shift = |t: f32| (t - LEAD_IN).max(0.0) + offset;
    piece
        .into_iter()
        .map(|w| Word { text: w.text.trim_end_matches("...").into(), start: shift(w.start), end: shift(w.end), ..w })
        .filter(|w| !w.text.trim().is_empty())
        .collect()
}

/// Drops the end of a re-decoded gap that repeats the start of `next` (which begins at second `to`).
fn drop_overlap(words: &mut Vec<Word>, next: &[Word], to: f32) {
    if next.is_empty() {
        return;
    }
    let next: Vec<char> = letters(next).take(16).collect();
    let overlap = (0..words.len()).find(|&i| {
        let tail: Vec<char> = letters(&words[i..]).collect();
        !tail.is_empty() && next.starts_with(&tail)
    });
    if let Some(i) = overlap {
        words.truncate(i);
    }

    // The last fragment: everything after the latest pause or sentence end.
    let start = (1..words.len())
        .rev()
        .find(|&i| words[i].start - words[i - 1].end > FRAGMENT_REACH || is_sentence_end(&words[i - 1].text))
        .unwrap_or(0);
    let near = words.last().is_some_and(|w| to - w.end < FRAGMENT_REACH);
    if near && letters(&words[start..]).count() < MIN_FRAGMENT_CHARS {
        words.truncate(start);
    }
}

fn letters(words: &[Word]) -> impl Iterator<Item = char> + '_ {
    words.iter().flat_map(|w| w.text.chars()).filter(|c| c.is_alphanumeric())
}

/// Writes .srt and .txt from `src`. `on_progress(percent, text just recognized)`; return an error to stop early.
pub fn transcribe(
    src: &mut dyn Source,
    srt: &std::path::Path,
    txt: &std::path::Path,
    mut on_progress: impl FnMut(f32, Option<&str>) -> Result<()>,
) -> Result<()> {
    let duration = (src.len() as f32 / RATE as f32).max(0.001);
    let mut splitter = subtitle::Splitter::new(subtitle::Limits::SUBTITLE);
    let mut cues = Vec::new();
    recognize(src, |position, words| {
        let percent = (position / duration * 100.0).min(100.0);
        let known = cues.len();
        for w in words {
            splitter.push(w, &mut cues);
        }
        if cues.len() == known {
            return on_progress(percent, None);
        }
        cues[known..].iter().try_for_each(|c: &subtitle::Cue| on_progress(percent, Some(&c.text)))
    })?;
    splitter.finish(&mut cues);
    subtitle::write(&mut cues, srt, txt)?;
    on_progress(100.0, None)
}

/// Recognizes a short live chunk, split into sentences. Times count from the start of the chunk.
pub fn transcribe_chunk(mut pcm: Vec<f32>) -> Result<Vec<subtitle::Cue>> {
    let mut splitter = subtitle::Splitter::new(subtitle::Limits::SENTENCE);
    let mut cues = Vec::new();
    recognize(&mut pcm, |_, words| {
        words.into_iter().for_each(|w| splitter.push(w, &mut cues));
        Ok(())
    })?;
    splitter.finish(&mut cues);
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[(&str, f32, f32)]) -> Vec<Word> {
        items.iter().map(|&(t, start, end)| Word { text: t.into(), start, end, join: true }).collect()
    }

    fn text(words: &[Word]) -> String {
        words.iter().map(|w| w.text.as_str()).collect()
    }

    #[test]
    fn repeated_start_of_next_word_is_dropped() {
        let mut w = words(&[("は", 1.0, 1.1), ("い。", 1.1, 1.3), ("宮", 4.7, 4.8), ("城", 4.8, 4.9)]);
        drop_overlap(&mut w, &words(&[("宮", 5.0, 5.1), ("城", 5.1, 5.2), ("さ", 5.2, 5.3)]), 5.0);
        assert_eq!(text(&w), "はい。");
    }

    #[test]
    fn short_fragment_touching_next_word_is_dropped() {
        let mut w = words(&[("は", 1.0, 1.1), ("い。", 1.1, 1.3), ("ト", 4.7, 4.8), ("ミ", 4.8, 4.9)]);
        drop_overlap(&mut w, &words(&[("宮", 5.0, 5.1)]), 5.0);
        assert_eq!(text(&w), "はい。");
    }

    #[test]
    fn short_answer_away_from_next_word_is_kept() {
        let mut w = words(&[("は", 1.0, 1.1), ("い。", 1.1, 1.3)]);
        drop_overlap(&mut w, &words(&[("宮", 5.0, 5.1)]), 5.0);
        assert_eq!(text(&w), "はい。");
    }

    #[test]
    fn times_are_relative_to_the_original_audio() {
        let w = clean(words(&[("は", 0.4, 0.75)]), 10.0);
        assert_eq!((w[0].start, w[0].end), (10.0, 10.25));
    }

    #[test]
    fn unfinished_mark_is_removed() {
        assert_eq!(text(&clean(words(&[("で", 0.0, 0.1), ("す...", 0.1, 0.2), ("...", 0.2, 0.3)]), 0.0)), "です");
    }
}
