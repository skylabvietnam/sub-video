//! Splits timed words into subtitles and writes .srt/.txt.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use tinyasr::Word;

/// A subtitle stays for at least this many seconds unless the next one starts earlier.
const MIN_SECONDS: f32 = 1.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// From this many characters on, break at the next comma.
    comma_chars: usize,
    max_chars: usize,
    max_seconds: f32,
    /// A pause longer than this many seconds starts a new subtitle.
    max_gap: f32,
}

impl Limits {
    pub const SUBTITLE: Limits = Limits { comma_chars: 18, max_chars: 40, max_seconds: 8.0, max_gap: 1.5 };
    /// Breaks only at sentence ends, so whole sentences get translated.
    pub const SENTENCE: Limits =
        Limits { comma_chars: usize::MAX, max_chars: usize::MAX, max_seconds: f32::MAX, max_gap: f32::MAX };
}

pub struct Splitter {
    limits: Limits,
    words: Vec<Word>,
}

impl Splitter {
    pub fn new(limits: Limits) -> Splitter {
        Splitter { limits, words: Vec::new() }
    }

    /// Adds a word; finished subtitles go to `out`.
    pub fn push(&mut self, w: Word, out: &mut Vec<Cue>) {
        let l = self.limits;
        if self.words.last().is_some_and(|last| w.start - last.end > l.max_gap) {
            self.finish(out);
        }
        if let Some(first) = self.words.first() {
            let too_long = chars(&self.words) + w.text.chars().count() > l.max_chars;
            if too_long || w.end - first.start > l.max_seconds {
                let rest = self.words.split_off(break_point(&self.words, &w));
                self.finish(out);
                self.words = rest;
            }
        }
        let comma = w.text.ends_with(['、', ',']);
        let end = is_sentence_end(&w.text);
        self.words.push(w);
        if end || comma && chars(&self.words) >= l.comma_chars {
            self.finish(out);
        }
    }

    /// Puts what is left into `out`.
    pub fn finish(&mut self, out: &mut Vec<Cue>) {
        let words = std::mem::take(&mut self.words);
        let text = join(&words);
        // Punctuation alone is not a subtitle.
        if let (Some(first), Some(last), true) = (words.first(), words.last(), text.contains(char::is_alphanumeric)) {
            out.push(Cue { start: first.start, end: last.end, text });
        }
    }
}

/// Where to break `words` when adding `next` makes it too long: after the last comma, else at the last phrase
/// boundary (hiragana followed by kanji/katakana/Latin), both in the second half only; else before `next`.
fn break_point(words: &[Word], next: &Word) -> usize {
    let half = words.len() / 2;
    let first_char = |i: usize| words.get(i).unwrap_or(next).text.chars().next();
    let candidates = || (half.max(1)..=words.len()).rev();
    candidates()
        .find(|&i| words[i - 1].text.ends_with(['、', ',']))
        .or_else(|| {
            candidates().find(|&i| {
                let before = words[i - 1].text.chars().next_back();
                let new_word = !words.get(i).unwrap_or(next).join;
                new_word || before.is_some_and(is_hiragana) && first_char(i).is_some_and(|c| c.is_alphanumeric() && !is_hiragana(c))
            })
        })
        .unwrap_or(words.len())
}

/// Whether the word ends with a sentence-ending mark, optionally followed by a closing bracket or quote.
pub fn is_sentence_end(text: &str) -> bool {
    text.trim_end_matches(['」', '』', '）', ')', '"', '”']).ends_with(['。', '？', '！', '.', '?', '!', '…'])
}

fn is_hiragana(c: char) -> bool {
    ('\u{3040}'..='\u{309F}').contains(&c)
}

/// Japanese/Chinese letters and punctuation, written without spaces.
fn is_cjk(c: char) -> bool {
    ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c) || ('\u{FF00}'..='\u{FFEF}').contains(&c)
}

fn chars(words: &[Word]) -> usize {
    words.iter().map(|w| w.text.chars().count()).sum()
}

fn join(words: &[Word]) -> String {
    let mut text = String::new();
    for w in words {
        let touches_cjk = text.chars().next_back().is_none_or(is_cjk) || w.text.chars().next().is_none_or(is_cjk);
        if !w.join && !touches_cjk {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    text.trim().to_string()
}

pub fn format_time(seconds: f32) -> String {
    let ms = (f64::from(seconds.max(0.0)) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Writes subtitles to .srt and the text to .txt (one subtitle per line). Very short subtitles are extended, and
/// one that runs into the next is cut.
pub fn write(cues: &mut [Cue], srt: &Path, txt: &Path) -> Result<()> {
    for i in 0..cues.len() {
        let next = cues.get(i + 1).map_or(f32::MAX, |c| c.start);
        let c = &mut cues[i];
        c.end = c.end.max(c.start + MIN_SECONDS);
        if next > c.start {
            c.end = c.end.min(next);
        }
    }
    let (mut s, mut t) = (String::new(), String::new());
    for (i, c) in cues.iter().enumerate() {
        writeln!(s, "{}\n{} --> {}\n{}\n", i + 1, format_time(c.start), format_time(c.end), c.text)?;
        writeln!(t, "{}", c.text)?;
    }
    fs::write(srt, s).with_context(|| format!("Cannot write {}", srt.display()))?;
    fs::write(txt, t).with_context(|| format!("Cannot write {}", txt.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each character is a 0.1 second word and punctuation joins the one before it, as tinyasr returns Japanese.
    fn split(text: &str, limits: Limits) -> Vec<String> {
        let mut words: Vec<Word> = Vec::new();
        for (i, c) in text.chars().enumerate() {
            match words.last_mut() {
                Some(w) if "、。？".contains(c) => w.text.push(c),
                _ => words.push(Word { text: c.into(), start: i as f32 * 0.1, end: (i + 1) as f32 * 0.1, join: i > 0 }),
            }
        }
        cues(words, limits).into_iter().map(|c| c.text).collect()
    }

    fn cues(words: Vec<Word>, limits: Limits) -> Vec<Cue> {
        let (mut s, mut out) = (Splitter::new(limits), Vec::new());
        words.into_iter().for_each(|w| s.push(w, &mut out));
        s.finish(&mut out);
        out
    }

    fn word(text: &str, start: f32, end: f32, join: bool) -> Word {
        Word { text: text.into(), start, end, join }
    }

    #[test]
    fn splits_at_sentence_ends() {
        assert_eq!(split("はい。大丈夫ですか？では", Limits::SUBTITLE), ["はい。", "大丈夫ですか？", "では"]);
    }

    #[test]
    fn long_sentence_breaks_at_a_comma() {
        let text = "今日の作業はこれで全部終わりましたので、明日の朝にもう一度確認します。";
        assert_eq!(split(text, Limits::SUBTITLE), ["今日の作業はこれで全部終わりましたので、", "明日の朝にもう一度確認します。"]);
        assert_eq!(split(text, Limits::SENTENCE), [text]);
    }

    #[test]
    fn without_a_comma_breaks_between_phrases() {
        let text = "昨日の会議で決まった内容をもとにして新しい画面の設計書を作成したあとにレビューを依頼する予定です";
        let out = split(text, Limits::SUBTITLE);
        assert_eq!(out, ["昨日の会議で決まった内容をもとにして新しい画面の設計書を作成したあとにレビューを", "依頼する予定です"]);
    }

    #[test]
    fn a_pause_starts_a_new_cue() {
        let words = vec![word("は", 0.0, 0.1, false), word("い", 0.1, 0.2, true), word("次", 2.0, 2.1, true)];
        assert_eq!(cues(words, Limits::SUBTITLE).len(), 2);
    }

    #[test]
    fn spaces_only_between_latin_words() {
        let words = [word("Hello,", 0.0, 0.1, false), word("world", 0.1, 0.2, false), word("です", 0.2, 0.3, false)];
        assert_eq!(join(&words), "Hello, worldです");
    }

    #[test]
    fn punctuation_alone_is_not_a_cue() {
        assert!(cues(vec![word("。", 0.0, 0.1, false)], Limits::SUBTITLE).is_empty());
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(3725.5), "01:02:05,500");
        assert_eq!(format_time(59.9996), "00:01:00,000");
    }

    #[test]
    fn writes_srt_without_overlaps_or_flashing_cues() {
        let dir = tempfile::tempdir().unwrap();
        let (srt, txt) = (dir.path().join("a.srt"), dir.path().join("a.txt"));
        let cue = |start, end, text: &str| Cue { start, end, text: text.into() };
        write(&mut [cue(1.0, 1.25, "はい。"), cue(1.5, 2.5, "次。"), cue(2.25, 2.5, "終。")], &srt, &txt).unwrap();
        assert_eq!(
            fs::read_to_string(srt).unwrap(),
            "1\n00:00:01,000 --> 00:00:01,500\nはい。\n\n2\n00:00:01,500 --> 00:00:02,250\n次。\n\n\
             3\n00:00:02,250 --> 00:00:03,250\n終。\n\n"
        );
        assert_eq!(fs::read_to_string(txt).unwrap(), "はい。\n次。\n終。\n");
    }
}
