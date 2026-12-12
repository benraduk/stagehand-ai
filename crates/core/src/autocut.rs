//! The offline baseline for cutting between cameras, and silence finding.
//!
//! Claude does the real directing over MCP; this is what the Auto-cut button runs with no AI at all:
//! rotate through the cameras, cut on sentence starts, keep every shot between a minimum and maximum
//! length, and never show an angle that has no footage at that moment.

use crate::transcript::Sentence;

#[derive(Clone, Debug)]
pub struct Opts {
    pub min_ms: u64,
    pub max_ms: u64,
    /// Angles allowed in the rotation (empty: all of them).
    pub angles: Vec<usize>,
}

impl Default for Opts {
    fn default() -> Self {
        Self { min_ms: 3500, max_ms: 9000, angles: Vec::new() }
    }
}

/// A repeatable pseudo-random length in `[min, max]` for the k-th shot, so the rhythm is not metronomic.
fn target(k: u64, o: &Opts) -> u64 {
    let span = o.max_ms.saturating_sub(o.min_ms).max(1);
    let h = (k.wrapping_add(7)).wrapping_mul(2654435761) % 1000;
    o.min_ms + span * h / 1000 / 2 + span / 4
}

/// Switch points `(time, angle)` for an edit of `total_ms`. `spans[i]` is where angle `i` has footage.
pub fn plan(sents: &[Sentence], total_ms: u64, spans: &[(u64, u64)], o: &Opts) -> Vec<(u64, usize)> {
    let pool: Vec<usize> = if o.angles.is_empty() { (0..spans.len()).collect() } else { o.angles.iter().copied().filter(|&a| a < spans.len()).collect() };
    if pool.is_empty() || total_ms == 0 {
        return Vec::new();
    }
    let covers = |a: usize, t: u64| t >= spans[a].0 && t < spans[a].1;
    let pick = |from: usize, t: u64, cur: Option<usize>| -> Option<usize> {
        // next angle in the pool after `from`, skipping the one on screen and any without footage
        (1..=pool.len()).map(|d| pool[(from + d) % pool.len()]).find(|&a| Some(a) != cur && covers(a, t)).or_else(|| pool.iter().copied().find(|&a| covers(a, t)))
    };
    let mut starts: Vec<u64> = sents.iter().map(|s| s.t0 as u64).filter(|&t| t > 0 && t < total_ms).collect();
    starts.sort_unstable();

    let mut out: Vec<(u64, usize)> = Vec::new();
    let first = pick(pool.len() - 1, 0, None).unwrap_or(pool[0]);
    out.push((0, first));
    let (mut cur, mut last, mut k) = (first, 0u64, 0u64);
    let mut want = target(k, o);
    let mut i = 0;
    while last + o.min_ms < total_ms {
        // first sentence start at or after the target length
        while i < starts.len() && starts[i] < last + want {
            i += 1;
        }
        let forced = last + o.max_ms;
        let at = match starts.get(i) {
            Some(&t) if t <= forced => t,
            _ => forced,
        };
        if at >= total_ms || total_ms - at < o.min_ms / 2 {
            break;
        }
        let from = pool.iter().position(|&a| a == cur).unwrap_or(0);
        let Some(next) = pick(from, at, Some(cur)) else { break };
        if next != cur {
            out.push((at, next));
            cur = next;
        }
        last = at;
        k += 1;
        want = target(k, o);
    }
    out
}

/// Stretches of silence worth cutting: `(start, end)` in ms, with a little air left on each side so
/// word onsets and tails are never clipped. `wave` is 0..255 loudness per `step_ms`.
pub fn silences(wave: &[u8], step_ms: u64, min_ms: u64) -> Vec<(u64, u64)> {
    const LEAD: u64 = 240;
    const TAIL: u64 = 140;
    if wave.is_empty() || step_ms == 0 {
        return Vec::new();
    }
    // 100 ms blocks of the loudest bin in each, which ignores single clicks
    let per = (100 / step_ms).max(1) as usize;
    let blocks: Vec<u8> = wave.chunks(per).map(|c| c.iter().copied().max().unwrap_or(0)).collect();
    let mut sorted = blocks.clone();
    sorted.sort_unstable();
    let floor = sorted[sorted.len() / 10] as f32;
    let speech = sorted[sorted.len() * 9 / 10] as f32;
    if speech - floor < 20.0 {
        return Vec::new(); // no contrast: nothing we can call silence
    }
    let thresh = floor + ((speech - floor) * 0.22).max(14.0);
    let block_ms = per as u64 * step_ms;
    let mut out = Vec::new();
    let mut run: Option<usize> = None;
    for (i, &v) in blocks.iter().enumerate().chain(std::iter::once((blocks.len(), &255u8))) {
        let quiet = (v as f32) < thresh;
        match (quiet, run) {
            (true, None) => run = Some(i),
            (false, Some(s)) => {
                let (a, b) = (s as u64 * block_ms, i as u64 * block_ms);
                if b - a >= min_ms && b - a > LEAD + TAIL + 160 {
                    out.push((a + TAIL, b - LEAD));
                }
                run = None;
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sents(n: usize, every_ms: u32) -> Vec<Sentence> {
        (0..n).map(|i| Sentence { w0: 0, w1: 0, t0: 500 + i as u32 * every_ms, t1: 500 + i as u32 * every_ms + every_ms - 300 }).collect()
    }

    #[test]
    fn rotates_cameras_and_respects_shot_lengths() {
        let s = sents(60, 2500);
        let spans = vec![(0, 150_000); 3];
        let o = Opts::default();
        let sw = plan(&s, 150_000, &spans, &o);
        assert!(sw.len() > 8, "{}", sw.len());
        assert_eq!(sw[0].0, 0);
        for w in sw.windows(2) {
            let d = w[1].0 - w[0].0;
            assert!(d >= o.min_ms && d <= o.max_ms, "shot of {d} ms");
            assert_ne!(w[0].1, w[1].1, "never cuts to the same camera");
        }
        let used: std::collections::BTreeSet<usize> = sw.iter().map(|s| s.1).collect();
        assert_eq!(used.len(), 3);
    }

    #[test]
    fn cuts_land_on_sentence_starts() {
        let s = sents(40, 2500);
        let sw = plan(&s, 100_000, &vec![(0, 100_000); 2], &Opts::default());
        let starts: Vec<u64> = s.iter().map(|x| x.t0 as u64).collect();
        let on = sw.iter().skip(1).filter(|(t, _)| starts.contains(t)).count();
        assert!(on * 10 >= (sw.len() - 1) * 8, "{on} of {}", sw.len() - 1);
    }

    #[test]
    fn skips_cameras_without_footage() {
        let s = sents(60, 2500);
        // camera 2 only has footage from 60 s on
        let spans = vec![(0, 150_000), (0, 150_000), (60_000, 150_000)];
        let sw = plan(&s, 150_000, &spans, &Opts::default());
        assert!(sw.iter().all(|&(t, a)| a != 2 || t >= 60_000));
        assert!(sw.iter().any(|&(_, a)| a == 2));
    }

    #[test]
    fn a_single_camera_stays_put() {
        let sw = plan(&sents(30, 2500), 80_000, &[(0, 80_000)], &Opts::default());
        assert_eq!(sw, vec![(0, 0)]);
    }

    #[test]
    fn finds_pauses_but_keeps_air_around_speech() {
        // 20 ms bins: 4 s of speech, 2 s of quiet, 3 s of speech
        let mut w = vec![200u8; 200];
        w.extend(vec![10u8; 100]);
        w.extend(vec![190u8; 150]);
        let s = silences(&w, 20, 700);
        assert_eq!(s.len(), 1);
        let (a, b) = s[0];
        assert!(a >= 4_000 + 100 && a <= 4_300, "{a}");
        assert!(b >= 5_700 && b <= 6_000, "{b}");
    }

    #[test]
    fn ignores_short_gaps() {
        let mut w = vec![200u8; 100];
        w.extend(vec![10u8; 20]); // 400 ms
        w.extend(vec![200u8; 100]);
        assert!(silences(&w, 20, 700).is_empty());
    }
}
