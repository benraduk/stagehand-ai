//! Song sections (intro, verse, chorus...): found by an audio-capable LLM that is told the song's
//! tempo and numbered bars, then snapped onto our own bar lines so every section starts on a bar.
//! Stored in `sections.json` next to `beats.json`; later cut decisions (auto-cut, Claude, an AI cut
//! pass) use them.

use crate::beats::Beats;
use crate::transcript::fmt_ts;

/// `m:ss.d`
fn ts(ms: u64) -> String {
    format!("{}:{:02}.{}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 100)
}
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Section {
    /// "intro", "verse 1", "pre-chorus 1", "chorus 1", "bridge", "outro"...
    pub label: String,
    /// The kind without its number: "verse", "chorus"...
    pub kind: String,
    pub start_ms: u64,
    pub end_ms: u64,
    /// 1-based bar the section starts on (0 when the song has no bars).
    #[serde(default)]
    pub start_bar: usize,
    /// "low", "medium" or "high".
    #[serde(default)]
    pub energy: String,
    /// What happens in it, in a few words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Sections {
    pub sections: Vec<Section>,
    /// Which model found them ("by hand" once edited).
    #[serde(default)]
    pub source: String,
    /// The genre the model heard, which shapes the section names it used.
    #[serde(default)]
    pub genre: String,
}

/// Common section kinds, given to the model as examples only: it may name others that fit the
/// genre ("build", "drop", "breakdown", "hook", "rap verse", "guitar solo"...).
pub const EXAMPLE_KINDS: &[&str] = &["intro", "verse", "pre-chorus", "chorus", "post-chorus", "bridge", "build", "drop", "breakdown", "solo", "instrumental", "outro"];

pub fn sections_file(dir: &Path) -> PathBuf {
    dir.join("sections.json")
}
pub fn load(dir: &Path) -> Option<Sections> {
    crate::store::read_json(&sections_file(dir)).ok()
}
pub fn save(dir: &Path, s: &Sections) -> Result<(), String> {
    crate::store::write_json(&sections_file(dir), s)
}

/// The prompt: what to listen for, plus the song's length, tempo and bar start times.
pub fn prompt(len_ms: u64, beats: Option<&Beats>) -> String {
    let mut s = String::from(
        "You are a music producer marking up a song's structure for a music video editor. Listen to the whole song and split it into its sections, in order, covering the song from start to end with no gaps.\n\
         First name the song's genre. Then name each section the way someone in that genre would: common kinds are intro, verse, pre-chorus, chorus, post-chorus, bridge, build, drop, breakdown, solo, instrumental and outro, but use whatever fits the genre (an EDM build and drop, a metal breakdown, a hip-hop hook, a guitar solo...). Number repeated kinds in order (verse 1, verse 2, drop 1, drop 2...). A section is usually 4, 8 or 16 bars.\n\
         For each section give its label, its kind (the label without its number, lower case), the bar it starts on, its energy (low, medium or high), and a few words on what happens in it.\n",
    );
    s.push_str(&format!("The song is {} long.\n", fmt_ts(len_ms)));
    match beats.filter(|b| !b.downbeats_ms.is_empty()) {
        Some(b) => {
            s.push_str(&format!("Its tempo is about {:.0} BPM in 4/4. Our beat tracker found these bars (bar number, start time). Start every section on one of these bar numbers:\n", b.bpm));
            for (i, d) in b.downbeats_ms.iter().enumerate() {
                s.push_str(&format!("{} {}\n", i + 1, ts(*d)));
            }
        }
        None => s.push_str("No bar grid is known: give each section's start in seconds (start_s) instead of a bar.\n"),
    }
    s
}

/// The JSON shape the model must answer in.
pub fn schema() -> Value {
    json!({
        "type": "OBJECT",
        "properties": {
            "genre": {"type": "STRING"},
            "sections": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "label": {"type": "STRING"},
                        "kind": {"type": "STRING"},
                        "start_bar": {"type": "INTEGER"},
                        "start_s": {"type": "NUMBER"},
                        "energy": {"type": "STRING", "enum": ["low", "medium", "high"]},
                        "notes": {"type": "STRING"}
                    },
                    "required": ["label", "kind", "energy"]
                }
            }
        },
        "required": ["sections"]
    })
}

/// The kind of a section: what the model said, else its label without a trailing number
/// ("Drop 2" is a "drop").
fn kind_of(label: &str, kind: &str) -> String {
    let k = kind.trim().to_lowercase();
    if !k.is_empty() {
        return k;
    }
    let l = label.trim().to_lowercase();
    let l = l.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '#');
    if l.is_empty() { "section".to_string() } else { l.to_string() }
}

/// Turn the model's answer into sections that start on bar lines and tile `[0, len_ms)`.
pub fn from_answer(v: &Value, len_ms: u64, beats: Option<&Beats>) -> Result<Vec<Section>, String> {
    let arr = v["sections"].as_array().ok_or("the answer had no sections")?;
    let downs: &[u64] = beats.map_or(&[], |b| &b.downbeats_ms[..]);
    // the bar nearest a time
    let nearest_bar = |t: u64| -> Option<usize> { (0..downs.len()).min_by_key(|&i| (downs[i] as i64 - t as i64).unsigned_abs()) };
    let mut raw: Vec<(u64, usize, String, String, String, String)> = Vec::new();
    for s in arr {
        let label = s["label"].as_str().unwrap_or("").trim().to_string();
        let kind = kind_of(&label, s["kind"].as_str().unwrap_or(""));
        let energy = s["energy"].as_str().unwrap_or("").to_lowercase();
        let (t, bar) = match (s["start_bar"].as_u64(), s["start_s"].as_f64()) {
            (Some(b), _) if !downs.is_empty() => {
                let i = (b.max(1) as usize - 1).min(downs.len() - 1);
                (downs[i], i + 1)
            }
            (_, Some(sec)) => {
                let t = (sec.max(0.0) * 1000.0) as u64;
                match nearest_bar(t) {
                    Some(i) => (downs[i], i + 1),
                    None => (t, 0),
                }
            }
            _ => continue,
        };
        let notes = s["notes"].as_str().unwrap_or("").trim().to_string();
        raw.push((t, bar, if label.is_empty() { kind.clone() } else { label }, kind, energy, notes));
    }
    raw.sort_by_key(|r| r.0);
    raw.dedup_by_key(|r| r.0);
    raw.retain(|r| r.0 < len_ms);
    if raw.is_empty() {
        return Err("the answer had no usable sections".into());
    }
    // the first section starts the song; music before the first bar belongs to it
    raw[0].0 = 0;
    let mut out = Vec::new();
    for (i, r) in raw.iter().enumerate() {
        let end = raw.get(i + 1).map_or(len_ms, |n| n.0);
        out.push(Section { label: r.2.clone(), kind: r.3.clone(), start_ms: r.0, end_ms: end, start_bar: r.1, energy: r.4.clone(), notes: r.5.clone() });
    }
    Ok(out)
}

/// The bar line nearest `t` and its 1-based number, or `t` itself (bar 0) when there are no bars.
fn snap(t: u64, beats: Option<&Beats>) -> (u64, usize) {
    let downs: &[u64] = beats.map_or(&[], |b| &b.downbeats_ms[..]);
    match (0..downs.len()).min_by_key(|&i| (downs[i] as i64 - t as i64).unsigned_abs()) {
        Some(i) => (downs[i], i + 1),
        None => (t, 0),
    }
}

/// The shortest a section can be after an edit by hand.
pub const MIN_SECTION_MS: u64 = 1_000;

impl Sections {
    fn edited(&mut self) {
        if !self.source.ends_with("(edited)") && !self.source.is_empty() {
            self.source = format!("{} (edited)", self.source);
        }
    }

    /// Move the start of section `i` (not the first) to the bar line nearest `t`; the section
    /// before it ends there. Refused when either would get shorter than [`MIN_SECTION_MS`].
    pub fn move_start(&mut self, i: usize, t: u64, beats: Option<&Beats>) -> bool {
        if i == 0 || i >= self.sections.len() {
            return false;
        }
        let (t, bar) = snap(t, beats);
        let (lo, hi) = (self.sections[i - 1].start_ms + MIN_SECTION_MS, self.sections[i].end_ms.saturating_sub(MIN_SECTION_MS));
        if t < lo || t > hi || t == self.sections[i].start_ms {
            return false;
        }
        self.sections[i - 1].end_ms = t;
        self.sections[i].start_ms = t;
        self.sections[i].start_bar = bar;
        self.edited();
        true
    }

    /// Split the section under `t` at the bar line nearest it. The new second half is labelled
    /// like the first, with a prime ("Chorus 1'"), to be renamed. Returns its index.
    pub fn split_at(&mut self, t: u64, beats: Option<&Beats>) -> Option<usize> {
        let (t, bar) = snap(t, beats);
        let i = self.sections.iter().position(|x| t >= x.start_ms + MIN_SECTION_MS && t + MIN_SECTION_MS <= x.end_ms)?;
        let mut b = self.sections[i].clone();
        b.start_ms = t;
        b.start_bar = bar;
        b.label = format!("{}'", b.label);
        self.sections[i].end_ms = t;
        self.sections.insert(i + 1, b);
        self.edited();
        Some(i + 1)
    }

    /// Join section `i` with the one after it, keeping the first one's name.
    pub fn merge_next(&mut self, i: usize) -> bool {
        if i + 1 >= self.sections.len() {
            return false;
        }
        let b = self.sections.remove(i + 1);
        self.sections[i].end_ms = b.end_ms;
        self.edited();
        true
    }

    /// Rename section `i`; its kind follows the new name.
    pub fn rename(&mut self, i: usize, label: &str) -> bool {
        let label = label.trim();
        let Some(x) = self.sections.get_mut(i) else { return false };
        if label.is_empty() || x.label == label {
            return false;
        }
        x.label = label.to_string();
        x.kind = kind_of(label, "");
        self.edited();
        true
    }
}

/// The section containing `t`.
pub fn at(s: &[Section], t: u64) -> Option<&Section> {
    s.iter().find(|x| t >= x.start_ms && t < x.end_ms)
}

/// One line per section, for Claude and the CLI.
pub fn table(s: &Sections) -> String {
    let mut o = String::new();
    for x in &s.sections {
        let bars = if x.start_bar > 0 { format!("  bar {}", x.start_bar) } else { String::new() };
        let notes = if x.notes.is_empty() { String::new() } else { format!(" · {}", x.notes) };
        o.push_str(&format!("{}–{}  {}{}  ({} energy){notes}\n", ts(x.start_ms), ts(x.end_ms), x.label, bars, if x.energy.is_empty() { "?" } else { &x.energy }));
    }
    o
}

/// Listen to the project's song with the user's Gemini key and store its sections.
pub fn find(dir: &Path, p: &crate::project::Project) -> Result<Sections, String> {
    let m = p.master.as_ref().ok_or("Song sections need a music project (a song plus takes).")?;
    let cfg = crate::llm::config()?;
    let pcm = crate::master_project::decode_portable(Path::new(&m.path))?;
    let wav = crate::llm::wav_bytes(&pcm, crate::audio::SYNC_RATE);
    let beats = crate::master_project::load_beats(dir);
    let len = p.timeline_len();
    let answer = crate::llm::ask_about_audio(&cfg, &wav, &prompt(len, beats.as_ref()), &schema())?;
    let genre = answer["genre"].as_str().unwrap_or("").trim().to_string();
    let s = Sections { sections: from_answer(&answer, len, beats.as_ref())?, source: cfg.model.clone(), genre };
    save(dir, &s)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beats() -> Beats {
        // a bar every 2 s from 0.5 s, 30 bars
        let d: Vec<u64> = (0..30).map(|i| 500 + i * 2_000).collect();
        Beats { bpm: 120.0, beats_ms: d.clone(), downbeats_ms: d, confidence: 0.9 }
    }

    #[test]
    fn sections_can_be_fixed_by_hand() {
        let b = beats();
        let mut s = Sections { sections: from_answer(&json!({"sections": [
            {"label": "Intro", "start_bar": 1}, {"label": "Verse 1", "start_bar": 5}, {"label": "Chorus 1", "start_bar": 13}
        ]}), 60_000, Some(&b)).unwrap(), source: "gemini".into(), genre: String::new() };
        // bar 5 starts at 8.5 s; drag it near bar 7 (12.5 s)
        assert!(s.move_start(1, 12_300, Some(&b)));
        assert_eq!((s.sections[0].end_ms, s.sections[1].start_ms, s.sections[1].start_bar), (12_500, 12_500, 7));
        assert_eq!(s.source, "gemini (edited)");
        assert!(!s.move_start(0, 5_000, Some(&b)), "the first section always starts the song");
        assert!(!s.move_start(1, 30_000, Some(&b)), "not past the next section");
        let k = s.split_at(40_000, Some(&b)).unwrap();
        assert_eq!((s.sections[k].label.as_str(), s.sections[k].start_ms, s.sections[k - 1].end_ms), ("Chorus 1'", 40_500, 40_500));
        assert!(s.rename(k, "Drop 2"));
        assert_eq!(s.sections[k].kind, "drop");
        assert!(s.merge_next(k - 1));
        assert_eq!((s.sections.len(), s.sections[2].label.as_str(), s.sections[2].end_ms), (3, "Chorus 1", 60_000));
        assert!(!s.merge_next(2));
    }

    #[test]
    fn the_prompt_lists_the_bars() {
        let p = prompt(60_000, Some(&beats()));
        assert!(p.contains("120 BPM"));
        assert!(p.contains("1 0:00.5\n") && p.contains("30 0:58.5\n"), "{p}");
        assert!(prompt(60_000, None).contains("start_s"));
        assert!(p.contains("EDM build and drop") && p.contains("genre"));
        assert!(schema()["properties"]["sections"]["items"]["properties"]["kind"].get("enum").is_none(), "any kind the genre needs");
    }

    #[test]
    fn sections_land_on_bars_and_tile_the_song() {
        let a = json!({"sections": [
            {"label": "Chorus 1", "kind": "chorus", "start_bar": 9, "energy": "high"},
            {"label": "Intro", "kind": "intro", "start_bar": 1, "energy": "Low"},
            {"label": "Verse 1", "kind": "verse", "start_s": 9.1, "energy": "medium"},
            {"label": "Drop 2", "kind": "", "start_bar": 99, "energy": "high", "notes": "full band"},
            {"label": "nothing"}
        ]});
        let s = from_answer(&a, 60_000, Some(&beats())).unwrap();
        let got: Vec<(&str, u64, u64, usize)> = s.iter().map(|x| (x.label.as_str(), x.start_ms, x.end_ms, x.start_bar)).collect();
        assert_eq!(got, vec![("Intro", 0, 8_500, 1), ("Verse 1", 8_500, 16_500, 5), ("Chorus 1", 16_500, 58_500, 9), ("Drop 2", 58_500, 60_000, 30)]);
        assert_eq!(s[1].kind, "verse");
        assert_eq!(s[3].kind, "drop", "kind taken from the label");
        assert_eq!(s[3].notes, "full band");
        assert_eq!(s[0].energy, "low");
        assert_eq!(at(&s, 20_000).unwrap().label, "Chorus 1");
        assert!(table(&Sections { sections: s, source: "x".into(), genre: "rock".into() }).contains("Chorus 1  bar 9  (high energy)"));
    }

    #[test]
    fn without_bars_times_are_kept() {
        let a = json!({"sections": [{"label": "intro", "kind": "intro", "start_s": 0, "energy": "low"}, {"label": "verse 1", "kind": "verse", "start_s": 12.5, "energy": "medium"}]});
        let s = from_answer(&a, 30_000, None).unwrap();
        assert_eq!((s[1].start_ms, s[1].start_bar, s[1].end_ms), (12_500, 0, 30_000));
        assert!(from_answer(&json!({"sections": []}), 30_000, None).is_err());
    }

    /// The whole round trip against a stand-in for the Gemini API on localhost.
    #[test]
    fn finding_sections_end_to_end() {
        use std::io::{Read, Write};
        let _g = crate::store::TEST_HOME.lock().unwrap_or_else(|e| e.into_inner());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            // read headers and the body
            let mut buf = Vec::new();
            let mut tmp = [0u8; 65536];
            let (head_end, len) = loop {
                let n = c.read(&mut tmp).unwrap();
                buf.extend_from_slice(&tmp[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).map_or(0, |v| v.trim().parse().unwrap());
                    break (i + 4, len);
                }
            };
            while buf.len() < head_end + len {
                let n = c.read(&mut tmp).unwrap();
                buf.extend_from_slice(&tmp[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let body: Value = serde_json::from_slice(&buf[head_end..]).unwrap();
            let answer = json!({"genre": "metalcore", "sections": [{"label": "Intro", "kind": "intro", "start_bar": 1, "energy": "low"}, {"label": "Chorus 1", "kind": "chorus", "start_bar": 3, "energy": "high"}]});
            let reply = json!({"candidates": [{"content": {"parts": [{"text": answer.to_string()}]}}]}).to_string();
            write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", reply.len(), reply).unwrap();
            (head, body)
        });

        let tmp = std::env::temp_dir().join(format!("sh-sections-{}", crate::project::new_id("")));
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("STAGEHAND_HOME", &tmp);
        // a 10 s song as a WAV file
        let song = tmp.join("song.wav");
        std::fs::write(&song, crate::llm::wav_bytes(&vec![0.1f32; 160_000], 16_000)).unwrap();
        let dir = tmp.join("song.stagehand");
        std::fs::create_dir_all(&dir).unwrap();
        let d: Vec<u64> = (0..5).map(|i| i * 2_000).collect();
        crate::store::write_json(&crate::master_project::beats_file(&dir), &Beats { bpm: 120.0, beats_ms: d.clone(), downbeats_ms: d, confidence: 1.0 }).unwrap();
        let p = crate::project::Project { master: Some(crate::project::Master { path: song.display().to_string(), duration_ms: 10_000, sample_rate: 16_000, channels: 1 }), ..Default::default() };
        std::env::set_var("GEMINI_API_KEY", "test-key");
        std::env::set_var("GEMINI_MODEL", "gemini-test");
        std::env::set_var("GEMINI_BASE_URL", format!("http://127.0.0.1:{port}"));
        let s = find(&dir, &p);
        std::env::remove_var("GEMINI_API_KEY");
        std::env::remove_var("GEMINI_MODEL");
        std::env::remove_var("GEMINI_BASE_URL");
        let s = s.unwrap();
        let (head, body) = server.join().unwrap();
        assert!(head.starts_with("POST /v1beta/models/gemini-test:generateContent"), "{head}");
        assert!(head.to_lowercase().contains("x-goog-api-key: test-key"));
        assert_eq!(body["contents"][0]["parts"][0]["inline_data"]["mime_type"], "audio/wav");
        assert!(body["contents"][0]["parts"][1]["text"].as_str().unwrap().contains("3 0:04.0"));
        assert_eq!(body["generationConfig"]["responseMimeType"], "application/json");
        assert_eq!(s.sections.len(), 2);
        assert_eq!(s.genre, "metalcore");
        assert_eq!((s.sections[1].start_ms, s.sections[1].end_ms), (4_000, 10_000));
        assert_eq!(load(&dir).unwrap(), s, "stored next to beats.json");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
