// Spike: does EditAI's GCC-PHAT sync (editai_core::sync) hold up for music-video takes?
use editai_core::sync::{estimate, prepare, GOOD_SCORE};
const SR: usize = 16000;
fn rng(seed: u64) -> impl FnMut() -> f32 { let mut s = seed; move || { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((s >> 33) as f32 / (1u64 << 31) as f32) - 0.5 } }
// A "section": 8 s of pseudo-music: decaying percussive hits on a 120 bpm grid + tonal content, seeded.
fn section(seed: u64, secs: usize) -> Vec<f32> {
    let mut r = rng(seed); let n = secs * SR; let mut v = vec![0f32; n];
    let beat = SR / 2;
    for i in 0..n { let t = i as f32 / SR as f32; let k = i % beat; let env = (-(k as f32) / 1200.0).exp();
        v[i] = env * r() * 1.2 + 0.25 * (t * 220.0 * (1.0 + (seed % 5) as f32 * 0.25) * 6.283).sin() + 0.15 * (t * 330.0 * 6.283).sin() * ((t*2.0).sin()) + 0.05 * r(); }
    v
}
// "Room" version: what a camera mic hears when the master plays through a speaker: lowpass, echo, noise, gain.
fn room(x: &[f32], seed: u64) -> Vec<f32> {
    let mut r = rng(seed); let mut o = x.to_vec(); let mut p = 0.0;
    for v in o.iter_mut() { p = p * 0.7 + *v * 0.3; *v = p; }
    for i in (1200..o.len()).rev() { o[i] += 0.35 * o[i - 1200]; }
    for v in o.iter_mut() { *v = *v * 0.4 + r() * 0.08; }
    o
}
fn resample(x: &[f32], ratio: f64) -> Vec<f32> { // ratio>1 = camera clock runs fast
    let n = (x.len() as f64 / ratio) as usize; (0..n).map(|i| { let p = i as f64 * ratio; let j = p as usize; let f = (p - j as f64) as f32; if j + 1 < x.len() { x[j] * (1.0 - f) + x[j + 1] * f } else { 0.0 } }).collect()
}
fn report(name: &str, master: &[f32], take: &[f32], truth_ms: f64) {
    let m = estimate(&prepare(master), &prepare(take)).unwrap();
    println!("{name:<55} found {:>7} ms  truth {:>9.1} ms  err {:>8.1} ms  score {:>5.1} {}", m.offset_ms, truth_ms, m.offset_ms as f64 - truth_ms, m.score, if m.score >= GOOD_SCORE {"(trusted)"} else {"(weak)"});
}
fn main() {
    // Song: intro I, verse V1, chorus C, verse V2, chorus C (sample-identical copy, as a DAW copy-paste), outro.
    let (i, v1, c, v2, o) = (section(1, 8), section(2, 16), section(3, 16), section(4, 16), section(5, 8));
    let mut song = Vec::new(); for s in [&i, &v1, &c, &v2, &c, &o] { song.extend_from_slice(s); }
    let sec = |s: f64| (s * SR as f64) as usize;
    println!("song length {:.0}s; chorus at 24s and 56s (identical)", song.len() as f64 / SR as f64);
    // 1. full take, camera started 3.2 s before playback
    let mut t1 = rng(9); let mut take: Vec<f32> = (0..sec(3.2)).map(|_| t1() * 0.02).collect(); take.extend_from_slice(&song);
    report("full take, started 3.2s early", &song, &room(&take, 11), -3200.0);
    // 2. partial take: second verse + second chorus (40s..72s)
    report("partial take V2+C (40-72s)", &song, &room(&song[sec(40.0)..sec(72.0)], 12), 40000.0);
    // 3. partial take: chorus only, the second chorus (56-72s) -> ambiguous with first chorus at 24s
    report("partial take, 2nd chorus ONLY (56-72s): ambiguous", &song, &room(&song[sec(56.0)..sec(72.0)], 13), 56000.0);
    report("partial take, 1st chorus ONLY (24-40s): ambiguous", &song, &room(&song[sec(24.0)..sec(40.0)], 15), 24000.0);
    let mut masked = song.clone(); for v in &mut masked[sec(24.0)..sec(40.0)] { *v = 0.0; }
    report("same take vs master with 24-40s silenced (2nd peak)", &masked, &room(&song[sec(24.0)..sec(40.0)], 15), 56000.0);
    // 4. drift: full take with camera clock 100 ppm fast; check offsets from early and late windows
    let drifted = resample(&room(&song, 14), 1.0001);
    report("100ppm drift, whole take (single offset)", &song, &drifted, 0.0);
    let w0 = &drifted[sec(0.0)..sec(20.0)]; let w1 = &drifted[sec(55.0)..sec(75.0)];
    report("100ppm drift, window at take 0-20s", &song, w0, 0.0);
    report("100ppm drift, window at take 55-75s (truth +~7.5ms)", &song, w1, 55000.0 * 1.0001);
}
