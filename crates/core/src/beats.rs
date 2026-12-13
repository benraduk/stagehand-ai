//! Song tempo, beats and bar lines from the master track, portable and dependency-light.
//!
//! Onset strength is log spectral flux at 100 frames/s; tempo is the autocorrelation peak of
//! that envelope (60–200 BPM, gently preferring ~120); beats are tracked with dynamic
//! programming (Ellis 2007); bar lines assume 4/4 and pick the beat phase where the low end hits
//! hardest. A learned tracker (beat_this, MIT) can replace this later behind the same output.

use rustfft::{num_complex::Complex, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::audio::SYNC_RATE;
use crate::project::Project;
use crate::sections::Section;

/// Onset envelope frames per second.
const FPS: f64 = 100.0;
const HOP: usize = (SYNC_RATE as usize) / 100;
const WIN: usize = 1024;
/// Spectral flux jumps as an attack enters the analysis window, which starts `WIN` samples
/// before the attack reaches the window's end: report the attack itself (measured on drum hits).
const LATENCY_MS: f64 = 50.0;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Beats {
    pub bpm: f64,
    /// Every beat, ms into the song.
    pub beats_ms: Vec<u64>,
    /// The first beat of each bar (4/4 assumed).
    pub downbeats_ms: Vec<u64>,
    /// How clearly the song has a steady pulse, 0..1 (low: rubato, ambient, speech).
    pub confidence: f32,
}

impl Beats {
    /// The beat nearest `t_ms`.
    pub fn nearest_beat(&self, t_ms: u64) -> Option<u64> {
        self.beats_ms.iter().copied().min_by_key(|&b| b.abs_diff(t_ms))
    }
}

/// The tempo grid the user set: beats per minute, beats per bar and where bar 1 starts. When a
/// project has one ([`Project::tempo`]) it replaces the detected bar lines everywhere: the ruler,
/// snapping, auto-cut, the AI cut, song sections and MCP all read [`crate::master_project::load_beats`]
/// or [`Project::song_beats`], which apply it. Beats before the first downbeat are a pickup (bar 0).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Tempo {
    pub bpm: f64,
    /// Beats in a bar (the time signature's top number; the beat is a quarter note).
    #[serde(default = "four")]
    pub beats_per_bar: u32,
    /// The first downbeat (start of bar 1), ms into the song.
    #[serde(default)]
    pub downbeat_ms: u64,
}

fn four() -> u32 {
    4
}

/// Tempo the app accepts from a person.
pub const MIN_BPM: f64 = 30.0;
pub const MAX_BPM: f64 = 300.0;

impl Tempo {
    /// A tempo with its fields clamped to what the grid supports.
    pub fn clamped(self) -> Tempo {
        Tempo { bpm: if self.bpm.is_finite() { self.bpm.clamp(MIN_BPM, MAX_BPM) } else { 120.0 }, beats_per_bar: self.beats_per_bar.clamp(1, 16), downbeat_ms: self.downbeat_ms }
    }

    /// Start from what was detected (4/4, its first bar line), or 120 BPM at 0 without analysis.
    pub fn from_detected(b: Option<&Beats>) -> Tempo {
        match b {
            Some(b) if b.bpm > 0.0 => Tempo { bpm: b.bpm, beats_per_bar: 4, downbeat_ms: b.downbeats_ms.first().copied().unwrap_or(0) },
            _ => Tempo { bpm: 120.0, beats_per_bar: 4, downbeat_ms: 0 },
        }
    }

    /// Every beat and bar line of a song `len_ms` long on this grid. `confidence` is 1: the person
    /// said so.
    pub fn grid(&self, len_ms: u64) -> Beats {
        let t = self.clamped();
        let beat = 60_000.0 / t.bpm;
        let first = t.downbeat_ms as f64;
        // the earliest beat at or after 0 on this grid, counted from bar 1's downbeat
        let k0 = -(first / beat).floor() as i64;
        let (mut beats_ms, mut downbeats_ms) = (Vec::new(), Vec::new());
        let mut k = k0;
        loop {
            let ms = first + k as f64 * beat;
            if ms >= len_ms as f64 {
                break;
            }
            if ms >= 0.0 {
                let ms = ms.round() as u64;
                beats_ms.push(ms);
                if k >= 0 && k % t.beats_per_bar as i64 == 0 {
                    downbeats_ms.push(ms);
                }
            }
            k += 1;
        }
        Beats { bpm: t.bpm, beats_ms, downbeats_ms, confidence: 1.0 }
    }
}

impl Project {
    /// The song's beats as everything should use them: the user's tempo grid when set, else
    /// `detected` (from `beats.json`).
    pub fn song_beats(&self, detected: Option<Beats>) -> Option<Beats> {
        match (self.tempo, self.master.as_ref()) {
            (Some(t), Some(m)) => Some(t.grid(m.duration_ms)),
            _ => detected,
        }
    }

    /// Beats in a bar (4 unless the user set another time signature).
    pub fn beats_per_bar(&self) -> u32 {
        self.tempo.map_or(4, |t| t.clamped().beats_per_bar)
    }
}

/// Onset strength envelopes: (full band, low band under ~200 Hz), one value per 10 ms.
fn onset_envelopes(pcm: &[f32]) -> (Vec<f32>, Vec<f32>) {
    if pcm.len() < WIN {
        return (Vec::new(), Vec::new());
    }
    let frames = (pcm.len() - WIN) / HOP + 1;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WIN);
    let window: Vec<f32> = (0..WIN).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / WIN as f32).cos()).collect();
    let bins = WIN / 2;
    let low_bins = ((200.0 * WIN as f64 / SYNC_RATE as f64).ceil() as usize).max(2);
    let mut prev = vec![0.0f32; bins];
    let mut buf = vec![Complex::new(0.0f32, 0.0); WIN];
    let (mut full, mut low) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    for f in 0..frames {
        let s = &pcm[f * HOP..f * HOP + WIN];
        for i in 0..WIN {
            buf[i] = Complex::new(s[i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        let (mut fl, mut lo) = (0.0f32, 0.0f32);
        for k in 1..bins {
            let m = (1.0 + 1000.0 * buf[k].norm()).ln();
            let d = (m - prev[k]).max(0.0);
            fl += d;
            if k < low_bins {
                lo += d;
            }
            prev[k] = m;
        }
        full.push(fl);
        low.push(lo);
    }
    // remove the slowly moving level so only attacks remain
    let detrend = |x: &[f32]| -> Vec<f32> {
        let w = 50usize;
        let mut out = Vec::with_capacity(x.len());
        let mut acc = 0.0f64;
        for i in 0..x.len() {
            acc += x[i] as f64;
            if i >= w {
                acc -= x[i - w] as f64;
            }
            let mean = acc / (w.min(i + 1)) as f64;
            out.push((x[i] as f64 - mean).max(0.0) as f32);
        }
        let sd = (out.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / out.len().max(1) as f64).sqrt().max(1e-9);
        out.iter().map(|v| (*v as f64 / sd) as f32).collect()
    };
    (detrend(&full), detrend(&low))
}

/// Beat period in envelope frames, and how strong the pulse is (0..1).
fn tempo(env: &[f32]) -> (f64, f32) {
    let (lo, hi) = ((FPS * 60.0 / 200.0) as usize, (FPS * 60.0 / 60.0) as usize);
    if env.len() < hi * 4 {
        return (FPS * 60.0 / 120.0, 0.0);
    }
    let ac = |lag: usize| -> f64 { env.iter().zip(&env[lag..]).map(|(a, b)| (*a as f64) * (*b as f64)).sum::<f64>() / (env.len() - lag) as f64 };
    let zero = ac(0).max(1e-9);
    let raw: Vec<f64> = (0..=hi + 1).map(|l| if l < lo.saturating_sub(1) { 0.0 } else { ac(l) }).collect();
    // prefer the common tempo range a little (log-Gaussian around 120 BPM, wide)
    let weight = |lag: f64| (-0.5 * ((60.0 * FPS / lag / 120.0).log2() / 1.0).powi(2)).exp();
    let mut best = lo;
    for l in lo..=hi {
        if raw[l] * weight(l as f64) > raw[best] * weight(best as f64) {
            best = l;
        }
    }
    // parabolic refinement of the peak
    let (a, b, c) = (raw[best - 1], raw[best], raw[best + 1]);
    let den = a - 2.0 * b + c;
    let off = if den.abs() > 1e-12 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
    ((best as f64 + off), (raw[best] / zero).clamp(0.0, 1.0) as f32)
}

/// Dynamic-programming beat tracker: frames of each beat.
fn track(env: &[f32], period: f64) -> Vec<usize> {
    let n = env.len();
    if n == 0 {
        return Vec::new();
    }
    let tightness = 100.0;
    let mut score = vec![0.0f64; n];
    let mut back = vec![usize::MAX; n];
    let (pmin, pmax) = ((period / 2.0).round() as usize, (period * 2.0).round() as usize);
    for t in 0..n {
        let mut best = 0.0f64;
        let mut arg = usize::MAX;
        if t >= pmin {
            for prev in t.saturating_sub(pmax)..=t - pmin {
                let d = ((t - prev) as f64 / period).ln();
                let s = score[prev] - tightness * d * d;
                if arg == usize::MAX || s > best {
                    best = s;
                    arg = prev;
                }
            }
        }
        score[t] = env[t] as f64 + if arg == usize::MAX { 0.0 } else { best };
        back[t] = arg;
    }
    // start from the best-scoring frame within the last period
    let tail = n.saturating_sub(period.ceil() as usize);
    let mut t = (tail..n).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(n - 1);
    let mut beats = vec![t];
    while back[t] != usize::MAX {
        t = back[t];
        beats.push(t);
    }
    beats.reverse();
    beats
}

/// Analyse a song: mono samples at [`SYNC_RATE`].
pub fn analyse(pcm: &[f32]) -> Beats {
    let (env, low) = onset_envelopes(pcm);
    if env.is_empty() {
        return Beats::default();
    }
    let (period, confidence) = tempo(&env);
    let frames = track(&env, period);
    // bar lines: the beat phase (of 4) where the low end hits hardest
    let phase = (0..4)
        .max_by(|&a, &b| {
            let s = |p: usize| frames.iter().skip(p).step_by(4).map(|&f| low.get(f).copied().unwrap_or(0.0) as f64).sum::<f64>() / frames.iter().skip(p).step_by(4).count().max(1) as f64;
            s(a).total_cmp(&s(b))
        })
        .unwrap_or(0);
    let ms = |f: usize| (f as f64 * 1000.0 / FPS + LATENCY_MS).round() as u64;
    let beats_ms: Vec<u64> = frames.iter().map(|&f| ms(f)).collect();
    let downbeats_ms = beats_ms.iter().skip(phase).step_by(4).copied().collect();
    Beats { bpm: 60.0 * FPS / period, beats_ms, downbeats_ms, confidence }
}

/// A baseline first cut for a music project: a cut on every `bars`-th bar line, each section shown
/// by a placed take that covers it, never the same take twice in a row when another fits.
/// With song sections, every section starts on a cut and the pace follows the section (see
/// [`bars_in`]). Returns switch points (ms, take) for [`Project::from_switches`].
pub fn first_cut(p: &Project, beats: &Beats, bars: usize, sections: &[Section]) -> Vec<(u64, usize)> {
    let usable: Vec<usize> = (0..p.angles.len()).filter(|&i| p.usable(i)).collect();
    let spans: Vec<(u64, u64)> = usable.iter().map(|&i| p.angles[i].span()).collect();
    cut_on_bars(p.timeline_len(), beats, bars, sections, &spans).into_iter().map(|(t, k)| (t, usable[k])).collect()
}

/// Bars per shot inside a section: half the base in high-energy sections, double in low ones.
/// Without an energy, the kind decides (choruses, drops and breakdowns fast; intros, verses,
/// bridges and outros slow); anything else keeps the base.
pub fn bars_in(sec: &Section, base: usize) -> usize {
    let base = base.max(1);
    let fast = (base / 2).max(1);
    let slow = base * 2;
    match sec.energy.as_str() {
        "high" => return fast,
        "low" => return slow,
        "medium" => return base,
        _ => {}
    }
    let k = sec.kind.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| k.contains(x));
    if has(&["chorus", "drop", "breakdown", "hook", "climax", "solo"]) {
        fast
    } else if has(&["intro", "verse", "bridge", "outro", "interlude", "break"]) {
        slow
    } else {
        base
    }
}

/// Where the cuts go: 0, then every `bars`-th bar line; with sections, each section's start and
/// then every [`bars_in`] bars inside it.
pub fn cut_points(len: u64, beats: &Beats, bars: usize, sections: &[Section]) -> Vec<u64> {
    let downs: Vec<u64> = beats.downbeats_ms.iter().copied().filter(|&d| d < len).collect();
    let mut cuts: Vec<u64> = vec![0];
    if sections.is_empty() {
        cuts.extend(downs.iter().copied().step_by(bars.max(1)).filter(|&d| d > 0));
    } else {
        for sec in sections.iter().filter(|x| x.start_ms < len) {
            cuts.push(sec.start_ms);
            let n = bars_in(sec, bars);
            // the bar lines after the section's start, inside it
            let inner: Vec<u64> = downs.iter().copied().filter(|&d| d > sec.start_ms + 100 && d < sec.end_ms.min(len)).collect();
            cuts.extend(inner.iter().copied().skip(n - 1).step_by(n));
        }
        cuts.sort_unstable();
    }
    cuts.dedup();
    cuts
}

/// The same cut over any set of choices (takes, or camera groups), each given by the stretch of the
/// song it can show. Returns switch points (ms, index into `spans`).
pub fn cut_on_bars(len: u64, beats: &Beats, bars: usize, sections: &[Section], spans: &[(u64, u64)]) -> Vec<(u64, usize)> {
    if spans.is_empty() || len == 0 {
        return Vec::new();
    }
    let cuts = cut_points(len, beats, bars, sections);
    let mut out: Vec<(u64, usize)> = Vec::new();
    let mut used = vec![0usize; spans.len()];
    for (k, &a) in cuts.iter().enumerate() {
        let b = cuts.get(k + 1).copied().unwrap_or(len);
        let covered = |i: usize| -> u64 {
            let (s, e) = spans[i];
            e.min(b).saturating_sub(s.max(a))
        };
        let prev = out.last().map(|x| x.1);
        // most of the section covered first, then the choice used least, then not the last one
        let pick = (0..spans.len())
            .filter(|&i| covered(i) > 0)
            .max_by_key(|&i| (covered(i) * 10 / (b - a).max(1), Some(i) != prev, std::cmp::Reverse(used[i]), std::cmp::Reverse(i)));
        if let Some(i) = pick {
            used[i] += 1;
            if prev != Some(i) {
                out.push((a, i));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_grid_from_bpm_meter_and_downbeat() {
        // 120 BPM in 3/4, bar 1 at 1.25 s: a pickup beat at 0.25 s, bars every 1.5 s
        let g = Tempo { bpm: 120.0, beats_per_bar: 3, downbeat_ms: 1250 }.grid(6_000);
        assert_eq!(g.beats_ms, vec![250, 750, 1250, 1750, 2250, 2750, 3250, 3750, 4250, 4750, 5250, 5750]);
        assert_eq!(g.downbeats_ms, vec![1250, 2750, 4250, 5750], "bar 1 is the user's downbeat; the pickup is bar 0");
        assert_eq!(g.bpm, 120.0);
        // nonsense is clamped, never a panic or an endless grid
        let g = Tempo { bpm: 0.0, beats_per_bar: 0, downbeat_ms: 0 }.grid(10_000);
        assert_eq!(g.bpm, MIN_BPM);
        assert_eq!(g.downbeats_ms.len(), g.beats_ms.len(), "one beat per bar at the floor");
    }

    #[test]
    fn project_tempo_replaces_the_detected_grid_and_round_trips() {
        use crate::project::Master;
        let detected = Beats { bpm: 87.0, beats_ms: vec![0, 690], downbeats_ms: vec![0], confidence: 0.4 };
        let mut p = Project { master: Some(Master { path: "s.wav".into(), duration_ms: 8_000, ..Default::default() }), ..Default::default() };
        assert_eq!(p.song_beats(Some(detected.clone())), Some(detected.clone()), "no tempo set: what was detected");
        assert_eq!(p.beats_per_bar(), 4);
        let t = Tempo::from_detected(Some(&detected));
        assert_eq!((t.bpm, t.beats_per_bar, t.downbeat_ms), (87.0, 4, 0));
        p.tempo = Some(Tempo { bpm: 90.0, beats_per_bar: 4, downbeat_ms: 0 });
        let b = p.song_beats(Some(detected)).unwrap();
        assert_eq!(b.bpm, 90.0);
        assert_eq!(&b.downbeats_ms[..3], &[0, 2667, 5333]);
        // persisted with the project; an old project without it loads unchanged
        let json = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tempo, p.tempo);
        let old: Project = serde_json::from_str(&json.replace(r#","tempo":{"bpm":90.0,"beats_per_bar":4,"downbeat_ms":0}"#, "")).unwrap();
        assert_eq!(old.tempo, None);
        assert!(!json.is_empty() && !serde_json::to_string(&old).unwrap().contains("tempo"), "nothing new written for old projects");
    }

    /// A drum pattern at `bpm`: a kick on every bar start, a snare-like hit on other beats, noise.
    fn song(bpm: f64, secs: f64, start_ms: f64) -> (Vec<f32>, Vec<f64>) {
        let sr = SYNC_RATE as f64;
        let n = (secs * sr) as usize;
        let mut x = vec![0.0f32; n];
        let mut seed = 99u64;
        let mut rnd = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        for v in x.iter_mut() {
            *v = 0.02 * rnd();
        }
        let period = 60.0 / bpm;
        let mut beats = Vec::new();
        let mut k = 0;
        loop {
            let t = start_ms / 1000.0 + k as f64 * period;
            if t >= secs - 0.3 {
                break;
            }
            beats.push(t * 1000.0);
            let i0 = (t * sr) as usize;
            let kick = k % 4 == 0;
            for j in 0..(0.12 * sr) as usize {
                if i0 + j >= n {
                    break;
                }
                let tt = j as f64 / sr;
                let env = (-tt * 30.0).exp() as f32;
                x[i0 + j] += if kick { 0.9 * env * (2.0 * std::f64::consts::PI * 60.0 * tt).sin() as f32 } else { 0.35 * env * rnd() * 2.0 };
            }
            k += 1;
        }
        (x, beats)
    }

    fn check(bpm: f64, start_ms: f64) {
        let (x, truth) = song(bpm, 40.0, start_ms);
        let b = analyse(&x);
        assert!((b.bpm - bpm).abs() < 1.5, "tempo {} vs {bpm}", b.bpm);
        // most true beats have a detected beat within 30 ms
        let hit = truth.iter().filter(|&&t| b.beats_ms.iter().any(|&d| (d as f64 - t).abs() <= 30.0)).count();
        assert!(hit as f64 >= truth.len() as f64 * 0.9, "{hit}/{} beats found at {bpm} BPM", truth.len());
        // bar lines on the kicks
        let kicks: Vec<f64> = truth.iter().step_by(4).copied().collect();
        let on = b.downbeats_ms.iter().filter(|&&d| kicks.iter().any(|&k| (d as f64 - k).abs() <= 30.0)).count();
        assert!(on as f64 >= b.downbeats_ms.len() as f64 * 0.8, "{on}/{} bar lines on kicks", b.downbeats_ms.len());
        assert!(b.confidence > 0.1, "{}", b.confidence);
    }

    #[test]
    fn finds_tempo_beats_and_bars_at_120() {
        check(120.0, 500.0);
    }

    #[test]
    fn finds_tempo_beats_and_bars_at_87() {
        check(87.0, 1230.0);
    }

    #[test]
    fn finds_tempo_beats_and_bars_at_142() {
        check(142.0, 260.0);
    }

    #[test]
    fn first_cut_changes_take_on_bar_lines() {
        use crate::project::{Angle, Master, SyncStatus};
        let mut p = Project { master: Some(Master { path: "s.wav".into(), duration_ms: 32_000, ..Default::default() }), ..Default::default() };
        for (off, dur, st) in [(0, 32_000, SyncStatus::Confident), (0, 32_000, SyncStatus::Confident), (16_000, 16_000, SyncStatus::Confident), (0, 32_000, SyncStatus::Ambiguous)] {
            p.angles.push(Angle { offset_ms: off, duration_ms: dur, sync_status: st, has_audio: true, ..Default::default() });
        }
        // 120 BPM: a bar every 2 s
        let beats = Beats { bpm: 120.0, beats_ms: (0..64).map(|k| k * 500).collect(), downbeats_ms: (0..16).map(|k| k * 2000).collect(), confidence: 0.5 };
        let sw = first_cut(&p, &beats, 2, &[]);
        assert_eq!(sw.first().map(|s| s.0), Some(0));
        assert!(sw.iter().all(|s| s.0 % 4000 == 0), "cuts on every second bar: {sw:?}");
        assert!(sw.windows(2).all(|w| w[0].1 != w[1].1), "no repeats: {sw:?}");
        assert!(sw.iter().all(|s| s.1 != 3), "never the unplaced take");
        assert!(sw.iter().all(|s| s.1 != 2 || s.0 >= 16_000), "only where the take has footage");
        assert!(sw.iter().any(|s| s.1 == 2), "the late take gets used");
        p.reset_edit(0);
        p.from_switches(&sw, &[]);
        assert_eq!(p.out_len(), 32_000);
    }

    #[test]
    fn sections_set_the_pace() {
        let sec = |label: &str, kind: &str, a: u64, b: u64, energy: &str| Section {
            label: label.into(), kind: kind.into(), start_ms: a, end_ms: b, start_bar: 0, energy: energy.into(), notes: String::new(),
        };
        // a bar every 2 s, 20 bars; a verse that starts off a 4-bar line, then a drop
        let beats = Beats { bpm: 120.0, beats_ms: (0..80).map(|k| k * 500).collect(), downbeats_ms: (0..20).map(|k| k * 2000).collect(), confidence: 0.9 };
        let secs = [sec("Intro", "intro", 0, 6_000, ""), sec("Verse 1", "verse", 6_000, 22_000, "low"), sec("Drop", "drop", 22_000, 40_000, "")];
        assert_eq!(bars_in(&secs[1], 4), 8);
        assert_eq!(bars_in(&secs[2], 4), 2);
        assert_eq!(bars_in(&sec("Hook", "hook", 0, 1, "medium"), 4), 4, "energy wins over kind");
        assert_eq!(bars_in(&sec("Drop", "drop", 0, 1, ""), 1), 1);
        let c = cut_points(40_000, &beats, 4, &secs);
        // intro: 3 bars, slow (8) -> just its start; verse at 6 s every 8 bars -> 6, 22 (the drop); drop every 2 bars
        assert_eq!(c, vec![0, 6_000, 22_000, 26_000, 30_000, 34_000, 38_000], "{c:?}");
        assert_eq!(cut_points(40_000, &beats, 4, &[]), vec![0, 8_000, 16_000, 24_000, 32_000]);
    }

    #[test]
    fn silence_gives_no_confident_pulse() {
        let b = analyse(&vec![0.0; SYNC_RATE as usize * 10]);
        assert!(b.confidence < 0.05, "{b:?}");
    }
}
