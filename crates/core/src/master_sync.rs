//! Syncing performance takes to the master track (Stagehand).
//!
//! Each take's camera microphone heard the song being played back in the room, so the take's
//! sound is a degraded copy of part of the master. We find where it belongs in three steps:
//!
//! 1. **Coarse:** GCC-PHAT ([`crate::sync::correlate`]) of the whole take against the whole song.
//! 2. **Ambiguity:** songs repeat. A take that only covers a chorus can match every chorus equally
//!    well, and the peak height alone cannot tell (see `spikes/editai-sync`). If another peak more
//!    than 50 ms away is nearly as strong, the take is *ambiguous*: we keep the candidates and never
//!    place it automatically.
//! 3. **Refine:** short windows of the take are matched near the coarse answer; a robust line
//!    through them gives the offset, the camera's clock drift and the stretch of the song the take
//!    really covers (count-ins, talking and silence drop out).
//!
//! All signals are the 4 kHz output of [`crate::sync::prepare_secs`].

use crate::project::{SyncCandidate, SyncStatus};
use crate::sync::{correlate, Correlation, GOOD_SCORE, RATE};

/// Longest song or take considered (seconds of audio).
pub const MAX_SECS: usize = 1800;
/// A second peak at least this fraction of the best one (in z-score) makes a take ambiguous.
pub const AMBIGUOUS_RATIO: f32 = 0.8;
/// Peaks closer than this are the same match.
pub const PEAK_SEPARATION_MS: i64 = 50;
/// Refinement window length and hop.
pub const WINDOW_MS: i64 = 8_000;
pub const HOP_MS: i64 = 4_000;
/// How far around the coarse answer each window searches.
pub const SEARCH_MS: i64 = 250;
/// A window counts if its own match scores at least this.
pub const WINDOW_SCORE: f32 = 7.0;
/// Windows further than this from the fitted line are outliers.
pub const INLIER_MS: f64 = 5.0;
/// Fit residual (RMS) above which a match is not trusted: a quarter of a 24 fps frame.
pub const MAX_RESIDUAL_MS: f64 = 10.4;
/// Below [`GOOD_SCORE`] the whole-take peak alone is not proof (musicians playing loudly over the
/// playback, a close mic on one player, talking between takes all bury it). Peaks down to this
/// height get a second check: the take's short windows must agree on the same place.
pub const WEAK_SCORE: f32 = 5.0;
/// How many of the strongest peaks get that second check.
pub const WEAK_PEAKS: usize = 6;
/// A weak peak is accepted when at least this many windows, and this share of them, line up on
/// it within [`INLIER_MS`]. A wrong place usually gets none; a repeat of the same music elsewhere in
/// the song can get a few (6 of 44 on a real take), so the share matters as much as the count.
pub const WEAK_MIN_WINDOWS: usize = 6;
pub const WEAK_MIN_SHARE: f32 = 0.25;

#[derive(Clone, Debug, PartialEq)]
pub struct MasterMatch {
    pub status: SyncStatus,
    /// Where the take's first sample sits on the master (ms; negative: before the song starts).
    pub offset_ms: i64,
    /// Camera clock error, parts per million (positive: the camera clock runs fast).
    pub drift_ppm: f64,
    /// Ranges of the master (ms) where the take agrees with the song.
    pub coverage: Vec<(u64, u64)>,
    /// Coarse peak height in standard deviations (EditAI's score).
    pub score: f32,
    /// 0..1, how much to trust the match.
    pub confidence: f32,
    /// For ambiguous takes, every place it could belong, best first.
    pub candidates: Vec<SyncCandidate>,
    /// RMS distance of the agreeing windows from the fitted line.
    pub residual_ms: f64,
    pub windows_used: usize,
    pub windows_total: usize,
}

impl MasterMatch {
    fn failed(score: f32) -> Self {
        MasterMatch {
            status: SyncStatus::Failed,
            offset_ms: 0,
            drift_ppm: 0.0,
            coverage: Vec::new(),
            score,
            confidence: 0.0,
            candidates: Vec::new(),
            residual_ms: 0.0,
            windows_used: 0,
            windows_total: 0,
        }
    }
}

fn ms_to_samples(ms: i64) -> i64 {
    ms * RATE as i64 / 1000
}

fn samples_to_ms(s: f64) -> f64 {
    s * 1000.0 / RATE as f64
}

/// Distinct peaks of a correlation, strongest first, as (lag in samples, z-score).
fn peaks(c: &Correlation, max: usize) -> Vec<(i64, f32)> {
    let (mean, sd) = c.stats();
    let sep = ms_to_samples(PEAK_SEPARATION_MS);
    let mut order: Vec<usize> = (0..c.values.len()).collect();
    order.sort_unstable_by(|&a, &b| c.values[b].total_cmp(&c.values[a]));
    let mut out: Vec<(i64, f32)> = Vec::new();
    for i in order {
        let k = c.lo + i as i64;
        if out.iter().any(|&(p, _)| (p - k).abs() <= sep) {
            continue;
        }
        out.push((k, ((c.values[i] as f64 - mean) / sd) as f32));
        if out.len() >= max {
            break;
        }
    }
    out
}

/// Place one take on the master. `master` and `take` come from `prepare_secs(pcm, MAX_SECS)`.
pub fn match_to_master(master: &[f32], take: &[f32]) -> MasterMatch {
    if master.len() < RATE as usize || take.len() < RATE as usize {
        return MasterMatch::failed(0.0);
    }
    let Some(c) = correlate(master, take, master.len().max(take.len())) else { return MasterMatch::failed(0.0) };
    let found = peaks(&c, WEAK_PEAKS.max(4));
    let Some(&(best_k, best_z)) = found.first() else { return MasterMatch::failed(0.0) };
    if best_z < GOOD_SCORE {
        return weak_match(master, take, &c, &found, best_z);
    }
    let found = &found[..4.min(found.len())];
    let rivals: Vec<(i64, f32)> = found.iter().copied().filter(|&(_, z)| z >= best_z * AMBIGUOUS_RATIO && z >= GOOD_SCORE).collect();
    let ambiguous = rivals.len() > 1;
    let candidates = if ambiguous {
        rivals.iter().map(|&(k, z)| SyncCandidate { offset_ms: samples_to_ms(c.refine(k)).round() as i64, peak: z / best_z }).collect()
    } else {
        Vec::new()
    };

    let coarse = c.refine(best_k); // samples: take starts here on the master
    let mut m = refine(master, take, coarse, best_z);
    if ambiguous {
        m.status = SyncStatus::Ambiguous;
        m.candidates = candidates;
        // one of these is right, but we cannot say which: never trust it on its own
        m.confidence = m.confidence.min(1.0 - best_z.min(rivals[1].1) / best_z).min(0.2);
    }
    m
}

/// No peak is tall enough on its own: check the strongest few against the take's windows and keep
/// the places where enough of them agree. One such place is a match; two or more far apart (a
/// repeated chorus) are ambiguous; none is a failure.
fn weak_match(master: &[f32], take: &[f32], c: &Correlation, found: &[(i64, f32)], best_z: f32) -> MasterMatch {
    let sep = PEAK_SEPARATION_MS;
    let mut good: Vec<MasterMatch> = Vec::new();
    for &(k, z) in found.iter().filter(|p| p.1 >= WEAK_SCORE).take(WEAK_PEAKS) {
        let m = refine(master, take, c.refine(k), z);
        let agree = m.windows_used >= WEAK_MIN_WINDOWS && m.windows_used as f32 >= WEAK_MIN_SHARE * m.windows_total as f32;
        if m.status == SyncStatus::Confident && agree && !good.iter().any(|g| (g.offset_ms - m.offset_ms).abs() <= sep) {
            good.push(m);
        }
    }
    // most agreeing windows first
    good.sort_by(|a, b| b.windows_used.cmp(&a.windows_used));
    let Some(mut m) = good.first().cloned() else { return MasterMatch::failed(best_z) };
    // the peak was weak, so trust it less than a clear one even when the windows agree
    m.confidence = m.confidence.min(0.6);
    if good.len() > 1 {
        let most = m.windows_used.max(1) as f32;
        m.status = SyncStatus::Ambiguous;
        m.candidates = good.iter().map(|g| SyncCandidate { offset_ms: g.offset_ms, peak: g.windows_used as f32 / most }).collect();
        m.confidence = m.confidence.min(0.2);
    }
    m
}

/// Windowed refinement around a coarse offset (in samples).
fn refine(master: &[f32], take: &[f32], coarse: f64, score: f32) -> MasterMatch {
    let win = ms_to_samples(WINDOW_MS) as usize;
    let hop = ms_to_samples(HOP_MS) as usize;
    let search = ms_to_samples(SEARCH_MS);
    // (take position of the window start, master position it matched), both in samples
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut total = 0usize;
    let mut start = 0usize;
    while start + win <= take.len() || (start == 0 && take.len() >= RATE as usize) {
        let end = (start + win).min(take.len());
        let expect = coarse + start as f64; // master sample where this window should start
        let m0 = (expect.floor() as i64 - search).max(0);
        let m1 = (expect.ceil() as i64 + (end - start) as i64 + search).min(master.len() as i64);
        if m1 - m0 > (end - start) as i64 / 2 {
            total += 1;
            let w = &take[start..end];
            let seg = &master[m0 as usize..m1 as usize];
            if let Some(cw) = correlate(seg, w, (m1 - m0) as usize) {
                let (mean, sd) = cw.stats();
                let (bi, bv) = cw.values.iter().enumerate().fold((0usize, f32::MIN), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
                let z = ((bv as f64 - mean) / sd) as f32;
                let k = cw.lo + bi as i64;
                let pos = m0 as f64 + cw.refine(k);
                if z >= WINDOW_SCORE && (pos - expect).abs() <= search as f64 {
                    points.push((start as f64, pos));
                }
            }
        }
        if end >= take.len() {
            break;
        }
        start += hop;
    }

    // robust line master = a + (1 + d) * take, refit without outliers
    let mut fit = line_fit(&points);
    let mut inliers: Vec<(f64, f64)> = points.clone();
    for _ in 0..3 {
        let Some((a, slope)) = fit else { break };
        let tol = ms_to_samples(1) as f64 * INLIER_MS;
        let kept: Vec<(f64, f64)> = points.iter().copied().filter(|&(x, y)| (y - (a + slope * x)).abs() <= tol).collect();
        if kept.len() == inliers.len() || kept.len() < 2 {
            inliers = if kept.len() >= 2 { kept } else { inliers };
            fit = line_fit(&inliers);
            break;
        }
        inliers = kept;
        fit = line_fit(&inliers);
    }

    let (offset_s, slope) = match fit {
        Some(f) if inliers.len() >= 2 => f,
        // too short for a line: the coarse answer, no drift
        _ => (coarse, 1.0),
    };
    let residual_ms = if inliers.len() >= 2 {
        let ss: f64 = inliers.iter().map(|&(x, y)| (y - (offset_s + slope * x)).powi(2)).sum();
        samples_to_ms((ss / inliers.len() as f64).sqrt())
    } else {
        0.0
    };

    // master ranges covered by agreeing windows (window resolution: a window that disagrees
    // leaves a hole of at least one hop)
    let mut coverage: Vec<(u64, u64)> = Vec::new();
    for &(x, _) in &inliers {
        let a = samples_to_ms(offset_s + slope * x).max(0.0) as u64;
        let b = samples_to_ms(offset_s + slope * (x + win as f64)).max(0.0) as u64;
        match coverage.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => coverage.push((a, b)),
        }
    }
    if coverage.is_empty() {
        // nothing refined (very short take): trust the coarse span
        let a = samples_to_ms(coarse).max(0.0) as u64;
        coverage.push((a, a + samples_to_ms(take.len() as f64) as u64));
    }
    let master_ms = samples_to_ms(master.len() as f64) as u64;
    for r in &mut coverage {
        r.0 = r.0.min(master_ms);
        r.1 = r.1.min(master_ms);
    }
    coverage.retain(|r| r.1 > r.0);

    let used = inliers.len().min(points.len());
    let agree = if total == 0 { 1.0 } else { used as f32 / total as f32 };
    let fit_ok = residual_ms <= MAX_RESIDUAL_MS && (used >= 2 || total <= 1);
    let status = if fit_ok { SyncStatus::Confident } else { SyncStatus::Failed };
    let strength = (score / (2.0 * GOOD_SCORE)).min(1.0);
    let confidence = if fit_ok { (strength * (0.5 + 0.5 * agree)).clamp(0.0, 1.0) } else { 0.0 };
    // the line's offset is where take sample 0 lands; drift is the slope's distance from 1
    MasterMatch {
        status,
        offset_ms: samples_to_ms(offset_s).round() as i64,
        drift_ppm: (slope - 1.0) * 1e6,
        coverage,
        score,
        confidence,
        candidates: Vec::new(),
        residual_ms,
        windows_used: used,
        windows_total: total,
    }
}

/// Least-squares line through points; `None` with fewer than two distinct x.
fn line_fit(p: &[(f64, f64)]) -> Option<(f64, f64)> {
    if p.len() < 2 {
        return None;
    }
    let n = p.len() as f64;
    let mx = p.iter().map(|q| q.0).sum::<f64>() / n;
    let my = p.iter().map(|q| q.1).sum::<f64>() / n;
    let sxx: f64 = p.iter().map(|q| (q.0 - mx).powi(2)).sum();
    if sxx < 1e-9 {
        return None;
    }
    let sxy: f64 = p.iter().map(|q| (q.0 - mx) * (q.1 - my)).sum();
    let slope = sxy / sxx;
    Some((my - slope * mx, slope))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::prepare_secs;

    const SR: usize = 16_000;

    fn rng(seed: u64) -> impl FnMut() -> f32 {
        let mut s = seed;
        move || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        }
    }

    /// Pseudo-music: percussive hits on a 120 bpm grid plus tones, different per seed.
    fn section(seed: u64, secs: usize) -> Vec<f32> {
        let mut r = rng(seed);
        let beat = SR / 2;
        (0..secs * SR)
            .map(|i| {
                let t = i as f32 / SR as f32;
                let env = (-((i % beat) as f32) / 1200.0).exp();
                env * r() * 1.2 + 0.25 * (t * 220.0 * (1.0 + (seed % 5) as f32 * 0.25) * std::f32::consts::TAU).sin() + 0.05 * r()
            })
            .collect()
    }

    /// intro 8 s, verse 16, chorus 16, verse 16, the same chorus again, outro 8 = 80 s.
    fn song() -> Vec<f32> {
        let (i, v1, c, v2, o) = (section(1, 8), section(2, 16), section(3, 16), section(4, 16), section(5, 8));
        [&i, &v1, &c, &v2, &c, &o].iter().flat_map(|s| s.iter().copied()).collect()
    }

    /// What a camera mic hears: low-passed, an echo, room noise, lower level.
    fn room(x: &[f32], seed: u64) -> Vec<f32> {
        let mut r = rng(seed);
        let mut o = x.to_vec();
        let mut p = 0.0;
        for v in o.iter_mut() {
            p = p * 0.7 + *v * 0.3;
            *v = p;
        }
        for i in (1200..o.len()).rev() {
            o[i] += 0.35 * o[i - 1200];
        }
        o.iter().map(|v| v * 0.4 + r() * 0.08).collect()
    }

    fn noise(secs: f64, seed: u64, level: f32) -> Vec<f32> {
        let mut r = rng(seed);
        (0..(secs * SR as f64) as usize).map(|_| r() * level).collect()
    }

    fn sec(s: f64) -> usize {
        (s * SR as f64) as usize
    }

    fn run(master: &[f32], take: &[f32]) -> MasterMatch {
        match_to_master(&prepare_secs(master, MAX_SECS), &prepare_secs(take, MAX_SECS))
    }

    /// A take whose sound is mostly the song but with loud stretches of something else (a player
    /// right by the mic): the whole-take peak drops below the bar, yet most windows still agree.
    fn buried_take(s: &[f32], level: f32) -> Vec<f32> {
        let loud = noise(s.len() as f64 / SR as f64, 78, 1.0);
        room(s, 11).iter().zip(loud.iter()).enumerate().map(|(i, (a, b))| if (i / sec(12.0)) % 3 == 1 { a + b * level * 3.0 } else { a + b * 0.3 }).collect()
    }

    #[test]
    fn a_weak_peak_is_accepted_when_the_windows_agree() {
        let s = song();
        let mut take = noise(2.5, 9, 0.02);
        take.extend(buried_take(&s, 5.0));
        let m = run(&s, &take);
        assert!(m.score < GOOD_SCORE, "the whole-take peak alone is not enough: {m:?}");
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!((m.offset_ms + 2_500).abs() <= 2, "{m:?}");
        assert!(m.windows_used >= WEAK_MIN_WINDOWS && m.confidence <= 0.6, "{m:?}");
    }

    #[test]
    fn the_right_place_wins_even_when_it_is_not_the_tallest_peak() {
        let s = song();
        let m = run(&s, &buried_take(&s, 6.0));
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!(m.offset_ms.abs() <= 2, "{m:?}");
    }

    #[test]
    fn full_take_that_started_early() {
        let s = song();
        let mut take = noise(3.2, 9, 0.02);
        take.extend(room(&s, 11));
        let m = run(&s, &take);
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!((m.offset_ms + 3_200).abs() <= 1, "{m:?}");
        assert!(m.drift_ppm.abs() < 20.0, "{m:?}");
        assert!(m.confidence > 0.8, "{m:?}");
        let (a, b) = (m.coverage[0].0, m.coverage.last().unwrap().1);
        assert!(a <= 1_000 && b >= 76_000, "covers the whole song: {:?}", m.coverage);
    }

    #[test]
    fn partial_take() {
        let s = song();
        let m = run(&s, &room(&s[sec(40.0)..sec(72.0)], 12));
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!((m.offset_ms - 40_000).abs() <= 1, "{m:?}");
        assert!(m.coverage.iter().all(|r| r.0 >= 39_000 && r.1 <= 73_000), "{:?}", m.coverage);
    }

    #[test]
    fn chorus_only_take_is_ambiguous() {
        let s = song();
        let m = run(&s, &room(&s[sec(56.0)..sec(72.0)], 13));
        assert_eq!(m.status, SyncStatus::Ambiguous, "{m:?}");
        let offs: Vec<i64> = m.candidates.iter().map(|c| c.offset_ms).collect();
        assert!(offs.iter().any(|o| (o - 24_000).abs() <= 1) && offs.iter().any(|o| (o - 56_000).abs() <= 1), "both choruses offered: {offs:?}");
        assert!(m.confidence <= 0.2, "{m:?}");
        assert!(!m.status.usable());
    }

    #[test]
    fn a_take_with_a_bit_more_than_the_chorus_is_not_ambiguous() {
        let s = song();
        // second chorus plus 4 s of the outro: unique material decides it
        let m = run(&s, &room(&s[sec(56.0)..sec(76.0)], 14));
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!((m.offset_ms - 56_000).abs() <= 1, "{m:?}");
    }

    #[test]
    fn measures_clock_drift() {
        let s = song();
        // camera clock 100 ppm fast: it records 1.0001 s of song per second of file... i.e. the
        // file is slightly shorter; resample the room sound to simulate it
        let r = room(&s, 15);
        let ratio = 1.0001f64;
        let n = (r.len() as f64 / ratio) as usize;
        let take: Vec<f32> = (0..n)
            .map(|i| {
                let p = i as f64 * ratio;
                let j = p as usize;
                let f = (p - j as f64) as f32;
                r[j] * (1.0 - f) + r.get(j + 1).copied().unwrap_or(0.0) * f
            })
            .collect();
        let m = run(&s, &take);
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!((m.drift_ppm - 100.0).abs() < 15.0, "drift {:.1} ppm", m.drift_ppm);
        assert!(m.offset_ms.abs() <= 1, "{m:?}");
        assert!(m.residual_ms < 2.0, "{m:?}");
    }

    #[test]
    fn talking_over_playback_is_left_out_of_coverage() {
        let s = song();
        // playback from song 0 to 40 s, but someone talks loudly over 16..26 s of it
        let mut take = room(&s[..sec(40.0)], 16);
        // "talking": syllable-like bursts of filtered noise, loud enough to drown the playback
        let mut r = rng(42);
        let mut lp = 0.0f32;
        for i in 0..sec(10.0) {
            let t = i as f32 / SR as f32;
            let gate = if (t * 4.3).sin() + (t * 1.7).cos() * 0.6 > 0.2 { 1.0 } else { 0.05 };
            lp = lp * 0.6 + r() * 0.4;
            take[sec(16.0) + i] = gate * (lp * 2.5 + 0.3 * (t * 180.0 * (1.0 + 0.2 * (t * 3.0).sin()) * std::f32::consts::TAU).sin());
        }
        let m = run(&s, &take);
        assert_eq!(m.status, SyncStatus::Confident, "{m:?}");
        assert!(m.offset_ms.abs() <= 1, "{m:?}");
        assert!(m.windows_used < m.windows_total, "the talking windows do not agree: {m:?}");
        assert!(m.coverage.len() == 2, "a hole where the talking is: {:?}", m.coverage);
        // coverage is only as fine as the 4 s hop
        assert!(m.coverage[0].1 <= 22_000 && m.coverage[1].0 >= 20_000, "{:?}", m.coverage);
    }

    #[test]
    fn unrelated_audio_fails() {
        let s = song();
        let other: Vec<f32> = [section(77, 20), section(78, 20)].concat();
        let m = run(&s, &room(&other, 17));
        assert_eq!(m.status, SyncStatus::Failed, "{m:?}");
        assert!(!m.status.usable());
    }

    #[test]
    fn silence_fails() {
        let s = song();
        let m = run(&s, &noise(30.0, 18, 0.001));
        assert_eq!(m.status, SyncStatus::Failed, "{m:?}");
    }
}

#[cfg(test)]
mod diag {
    use super::*;
    use crate::sync::prepare_secs;

    /// SH_MASTER=song.wav SH_TAKE=take.mov cargo test --release -p stagehand-core diag -- --ignored --nocapture
    #[test]
    #[ignore]
    fn diag_real_files() {
        let (Ok(m), Ok(t)) = (std::env::var("SH_MASTER"), std::env::var("SH_TAKE")) else { return };
        let dec = |p: &str| crate::master_project::decode_portable(std::path::Path::new(p)).unwrap();
        let master = prepare_secs(&dec(&m), MAX_SECS);
        let take = prepare_secs(&dec(&t), MAX_SECS);
        let c = correlate(&master, &take, master.len().max(take.len())).unwrap();
        let found = peaks(&c, 8);
        for &(k, z) in &found {
            let r = refine(&master, &take, c.refine(k), z);
            println!("peak at {:>8.3} s  z {:>5.2}  -> windows {}/{}  resid {:.2} ms  offset {} ms  drift {:.1} ppm", samples_to_ms(c.refine(k)) / 1000.0, z, r.windows_used, r.windows_total, r.residual_ms, r.offset_ms, r.drift_ppm);
        }
        println!("{:?}", match_to_master(&master, &take).status);
    }
}
