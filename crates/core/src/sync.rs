//! Lining cameras up by sound.
//!
//! Every camera hears the same room, so the same claps, words and bumps appear in each file at a
//! slightly different time. The offset between two files is the lag that maximises their
//! cross-correlation. We use the phase transform (GCC-PHAT): every frequency is weighted equally, so
//! a camera with a different microphone, gain or room tone still lines up, and the peak is sharp
//! (a fraction of a millisecond) instead of smeared by reverb.

use rustfft::{num_complex::Complex, FftPlanner};

/// Sample rate the analysis runs at (the app decodes at 16 kHz and we average down by 4).
pub const RATE: u32 = 4000;
/// How much of each file to listen to.
pub const MAX_SECS: usize = 900;
/// Largest offset we search for.
pub const MAX_LAG_SECS: usize = 600;
/// A match at least this clear is trusted without a second look.
pub const GOOD_SCORE: f32 = 9.0;

/// 16 kHz mono -> the 4 kHz signal sync works on: decimated, first [`MAX_SECS`] only, DC and rumble removed.
pub fn prepare(pcm16k: &[f32]) -> Vec<f32> {
    let n = (pcm16k.len() / 4).min(MAX_SECS * RATE as usize);
    let mut v: Vec<f32> = (0..n).map(|i| pcm16k[i * 4..i * 4 + 4].iter().sum::<f32>() / 4.0).collect();
    // high-pass by subtracting a ~16 ms moving average
    let w = 64usize;
    let mut acc = 0.0f32;
    let src = v.clone();
    for i in 0..n {
        acc += src[i];
        if i >= w {
            acc -= src[i - w];
        }
        let mean = acc / w.min(i + 1) as f32;
        v[i] = src[i] - mean;
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    /// `other`'s first sample is this many ms after `reference`'s first sample (negative: before).
    pub offset_ms: i64,
    /// Peak height in standard deviations above the rest of the correlation. Noise alone gives ~5.
    pub score: f32,
}

/// Where `other` sits relative to `reference`. Both must come from [`prepare`].
pub fn estimate(reference: &[f32], other: &[f32]) -> Option<Match> {
    if reference.len() < RATE as usize || other.len() < RATE as usize {
        return None;
    }
    let (na, nb) = (reference.len(), other.len());
    let n = (na + nb).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n);
    let ifft = planner.plan_fft_inverse(n);

    let load = |x: &[f32]| -> Vec<Complex<f32>> {
        let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt().max(1e-9);
        let mut b: Vec<Complex<f32>> = x.iter().map(|&v| Complex::new(v / rms, 0.0)).collect();
        b.resize(n, Complex::new(0.0, 0.0));
        b
    };
    let mut a = load(reference);
    let mut b = load(other);
    fft.process(&mut a);
    fft.process(&mut b);
    for (x, y) in a.iter_mut().zip(b.iter()) {
        let c = *x * y.conj();
        let m = c.norm();
        // PHAT weighting with a floor so empty bins do not turn into noise
        *x = c / (m + 1e-3 * (n as f32).sqrt());
    }
    ifft.process(&mut a);

    // r[k] = sum_n reference[n + k] * other[n]; peak at k >= 0 means `other` starts k samples later.
    let max_lag = (MAX_LAG_SECS * RATE as usize).min(n / 2 - 1);
    let at = |k: i64| -> f32 {
        let idx = if k >= 0 { k as usize } else { n - (-k) as usize };
        a[idx].re
    };
    let lo = -(nb as i64 - 1).min(max_lag as i64);
    let hi = (na as i64 - 1).min(max_lag as i64);
    let (mut best_k, mut best_v) = (0i64, f32::MIN);
    let (mut sum, mut sum2, mut cnt) = (0.0f64, 0.0f64, 0u64);
    for k in lo..=hi {
        let v = at(k);
        sum += v as f64;
        sum2 += (v as f64) * (v as f64);
        cnt += 1;
        if v > best_v {
            best_v = v;
            best_k = k;
        }
    }
    if cnt < 2 {
        return None;
    }
    let mean = sum / cnt as f64;
    let var = (sum2 / cnt as f64 - mean * mean).max(1e-18);
    let score = ((best_v as f64 - mean) / var.sqrt()) as f32;

    // parabolic refinement of the peak
    let (y0, y1, y2) = (at(best_k - 1) as f64, best_v as f64, at(best_k + 1) as f64);
    let denom = y0 - 2.0 * y1 + y2;
    let frac = if denom.abs() > 1e-12 { (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5) } else { 0.0 };
    let samples = best_k as f64 + frac;
    Some(Match { offset_ms: (samples * 1000.0 / RATE as f64).round() as i64, score })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic noise.
    fn noise(n: usize, seed: u64) -> Vec<f32> {
        let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((s >> 33) as f32 / (1u64 << 31) as f32) - 0.5
            })
            .collect()
    }

    /// 16 kHz "speech": bursts of tone + noise.
    fn room(secs: usize) -> Vec<f32> {
        let n = secs * 16000;
        let nz = noise(n, 7);
        (0..n)
            .map(|i| {
                let t = i as f32 / 16000.0;
                let gate = if ((t * 1.7).sin() + (t * 0.43).cos()) > 0.0 { 1.0 } else { 0.1 };
                gate * ((t * 700.0 * (1.0 + 0.3 * (t * 0.9).sin())).sin() * 0.4 + nz[i] * 0.6)
            })
            .collect()
    }

    #[test]
    fn finds_a_camera_that_started_later() {
        let r = room(60);
        // the second camera started 2.5 s after the first, heard the room with its own noise and gain
        let skip = (2.5 * 16000.0) as usize;
        let n2 = noise(r.len(), 99);
        let o: Vec<f32> = r[skip..].iter().zip(n2.iter()).map(|(a, b)| a * 0.35 + b * 0.05).collect();
        let m = estimate(&prepare(&r), &prepare(&o)).unwrap();
        assert!((m.offset_ms - 2500).abs() <= 2, "{m:?}");
        assert!(m.score > GOOD_SCORE, "{m:?}");
    }

    #[test]
    fn finds_a_camera_that_started_earlier() {
        let r = room(60);
        let lead = (4.0 * 16000.0) as usize;
        let mut o = noise(lead, 5).iter().map(|v| v * 0.2).collect::<Vec<_>>();
        o.extend_from_slice(&r);
        let m = estimate(&prepare(&r), &prepare(&o)).unwrap();
        assert!((m.offset_ms + 4000).abs() <= 2, "{m:?}");
    }

    #[test]
    fn unrelated_audio_scores_low() {
        let a = room(40);
        let b = noise(40 * 16000, 1234);
        let m = estimate(&prepare(&a), &prepare(&b)).unwrap();
        assert!(m.score < GOOD_SCORE, "{m:?}");
    }

    #[test]
    fn survives_a_different_microphone() {
        let r = room(60);
        let skip = (1.2 * 16000.0) as usize;
        // low-passed, with a delay-and-add echo
        let mut o: Vec<f32> = r[skip..].to_vec();
        let mut prev = 0.0;
        for v in o.iter_mut() {
            prev = prev * 0.8 + *v * 0.2;
            *v = prev;
        }
        for i in (800..o.len()).rev() {
            o[i] += 0.3 * o[i - 800];
        }
        let m = estimate(&prepare(&r), &prepare(&o)).unwrap();
        assert!((m.offset_ms - 1200).abs() <= 3, "{m:?}");
        assert!(m.score > GOOD_SCORE, "{m:?}");
    }
}
