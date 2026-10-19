//! Word-level transcript, sentence segmentation and the compact text form handed to Claude.

use serde::{Deserialize, Serialize};

/// One spoken word: text (punctuation attached), start ms, end ms. Serialises as `["word",t0,t1]`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Word(pub String, pub u32, pub u32);

impl Word {
    pub fn text(&self) -> &str {
        &self.0
    }
    pub fn t0(&self) -> u32 {
        self.1
    }
    pub fn t1(&self) -> u32 {
        self.2
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Transcript {
    pub model: String,
    pub words: Vec<Word>,
}

/// A run of words ending in sentence punctuation or a long pause.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Sentence {
    /// first word index
    pub w0: u32,
    /// last word index (inclusive)
    pub w1: u32,
    pub t0: u32,
    pub t1: u32,
}

/// Make raw recogniser output safe to work with: trimmed text, no empty words, monotone times.
pub fn clean_words(raw: Vec<Word>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::with_capacity(raw.len());
    for Word(text, mut t0, mut t1) in raw {
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        if let Some(prev) = out.last_mut() {
            if t0 < prev.1 {
                t0 = prev.1;
            }
            if t0 < prev.2 {
                // overlap: trim the previous word, unless that would erase it
                if t0 >= prev.1 + 40 {
                    prev.2 = t0;
                } else {
                    t0 = prev.2;
                }
            }
        }
        t1 = t1.max(t0 + 40);
        out.push(Word(text, t0, t1));
    }
    out
}

const ABBREV: &[&str] = &["mr.", "mrs.", "ms.", "dr.", "st.", "vs.", "jr.", "sr.", "e.g.", "i.e.", "etc.", "no.", "u.s."];

fn ends_sentence(w: &str) -> bool {
    let t = w.trim_end_matches(['"', '\'', ')', ']', '”', '’']);
    if !(t.ends_with('.') || t.ends_with('?') || t.ends_with('!') || t.ends_with('…')) {
        return false;
    }
    let low = t.to_lowercase();
    !ABBREV.contains(&low.as_str())
}

/// Split into sentences at terminal punctuation, long pauses, or (as a last resort) very long runs.
pub fn sentences(words: &[Word]) -> Vec<Sentence> {
    let mut out = Vec::new();
    if words.is_empty() {
        return out;
    }
    let mut start = 0usize;
    for i in 0..words.len() {
        let last = i + 1 == words.len();
        let gap = if last { 0 } else { words[i + 1].1.saturating_sub(words[i].2) };
        let len = i + 1 - start;
        let brk = last
            || ends_sentence(&words[i].0)
            || gap > 1100
            || (len >= 40 && (words[i].0.ends_with(',') || gap > 450))
            || len >= 60;
        if brk {
            out.push(Sentence { w0: start as u32, w1: i as u32, t0: words[start].1, t1: words[i].2 });
            start = i + 1;
        }
    }
    out
}

pub fn join(words: &[Word]) -> String {
    let mut s = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&w.0);
    }
    s
}

/// `m:ss`, or `h:mm:ss` past an hour.
pub fn fmt_ts(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
