# Spike: EditAI's sync on music-video takes

**Question.** EditAI lines cameras up with GCC-PHAT (`crates/core/src/sync.rs` at
`73f4b767c5b7`). Does that hold up when the reference is a mastered song and the takes are
camera-mic recordings of that song played back in a room, including partial takes and
repeated choruses?

**Method.** `src/main.rs` builds an 80 s synthetic "song" (intro, verse, chorus, verse,
the *same* chorus sample-for-sample, outro) and "room" versions of it (low-pass, echo,
noise, gain change), then calls EditAI's unmodified `sync::prepare` + `sync::estimate`.

```
cargo run --release      # from this folder; pulls editai-core at the pinned commit
```

**Output (11 Dec 2026, Linux, rustc stable).**

```
full take, started 3.2s early                           found   -3200 ms  truth   -3200.0 ms  err  0.0 ms  score 401.1 (trusted)
partial take V2+C (40-72s)                              found   40000 ms  truth   40000.0 ms  err  0.0 ms  score 187.1 (trusted)
partial take, 2nd chorus ONLY (56-72s): ambiguous       found   56000 ms  truth   56000.0 ms  err  0.0 ms  score 115.0 (trusted)
partial take, 1st chorus ONLY (24-40s): ambiguous       found   24000 ms  truth   24000.0 ms  err  0.0 ms  score 114.4 (trusted)
same take vs master with 24-40s silenced (2nd peak)     found   56000 ms  truth   56000.0 ms  err  0.0 ms  score 136.3 (trusted)
100ppm drift, whole take (single offset)                found       8 ms  truth       0.0 ms  err  8.0 ms  score  26.0 (trusted)
100ppm drift, window at take 0-20s                      found       0 ms  truth       0.0 ms  err  0.0 ms  score  31.8 (trusted)
100ppm drift, window at take 55-75s (truth +~7.5ms)     found   55007 ms  truth   55005.5 ms  err  1.5 ms  score  24.0 (trusted)
```

**What it shows.**

1. Full and partial takes that include any non-repeated material sync exactly. GCC-PHAT is a
   good core for master-track sync; we keep it.
2. A take that contains *only* a repeated chorus has two equally valid answers. EditAI picked
   the right one here only through tie-breaking on tiny edge effects, and its `score` still
   reports a confident match (the second candidate alone scores 136, "trusted"). **The score
   cannot detect this ambiguity.** We need a peak-ratio test (best vs. best peak outside
   ±50 ms) and, when ambiguous, manual choice or a hint ("this was the second chorus").
3. EditAI stores one offset per camera. A 100 ppm clock error over 80 s leaves 8 ms of error;
   over a 4-minute song it is ~24 ms (over half a frame at 24 fps). Windowed estimates track
   drift to ~1.5 ms, so a windowed fit (offset + drift) is cheap to add on top of the same code.

**Limits.** Synthetic audio, not real camera recordings. The real acceptance test is Ben's
previous Final Cut multicam project as ground truth (see `docs/technical-plan.md`, M1).
