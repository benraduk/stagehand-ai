# AI cut: audio intelligence

Status: design proposal, 12 Dec 2026. For review by Ben and Vessel. Docs only: nothing here is
built yet. Decisions marked **(decided)** were agreed with Ben on 12 Dec 2026, including his answers
to the former open questions (see [§12](#12-decisions-on-the-open-questions-12-dec-2026));
everything else is a proposal.

**MVP target:** music videos cut to **studio master tracks**, not live recordings. The user
supplies the ground truth up front (BPM, time signature, first downbeat, lyrics) and corrects
anything the analysis gets wrong. Tempo-map / live drift handling and odd-meter work are
post-MVP ([§13](#13-post-mvp)).

**Phase naming.** The build phases in this doc are **ACI.1 to ACI.6** (AI cut audio intelligence),
tracked as the follow-on sprint to the project's existing Phase 4
([technical-plan.md §10](../technical-plan.md#10-roadmap)); see [§10](#10-build-order). They are not the
project's Phase 1 to 7. Where this doc means one of those, it says "project Phase N".

Supersedes parts of [technical-plan.md §5](../technical-plan.md#5-music-analysis-m2): see
[§9](#9-what-this-changes-in-the-technical-plan).

## 1. The problem

In a multi-cam band video the AI has to decide **which camera or group is on screen, and when**,
and every cut must land on a beat or a bar line. Today:

| Piece | Code | What it does | Gap |
| --- | --- | --- | --- |
| Beat grid | `crates/core/src/beats.rs` | Home-grown tracker: spectral flux, one BPM, Ellis DP beats, downbeat = beat phase with most low end | Single tempo, no tempo map, 4/4 assumed, downbeat guessed. Live-played songs drift. |
| Sections | `crates/core/src/sections.rs` + `llm.rs` (project Phase 4 sections pass, PR #19) | Gemini hears a 16 kHz mono WAV of the master with our bar list and returns sections on bar numbers | Sections only; no idea *what* happens inside them (solo, fill, drop, who sings). |
| AI cut | `crates/core/src/aicut.rs` (project Phase 4 AI cut, PR #21) | Gemini plans switches on bar numbers from **text** (bars, sections, coverage, notes, groups, brief); validator repairs coverage | No per-bar musical facts (it only sees section labels), and its rules are prose, not enforced. |
| Baseline cut | `beats::cut_on_bars` | Cut every N bars, paced by section energy | No musical awareness beyond section kind/energy. |
| Speech | `app/src/whisper.rs` | whisper.cpp in process (`whisper-rs`, Metal), word timestamps | Lives in the **app** crate, so `stagehand-mcp`/CLI cannot use it. Tuned for speech, not singing. |

No Python sidecar exists today, although the plan assumed one.

## 2. Design in one picture

```
 user: BPM, time sig, 1st downbeat, lyrics ──┐
                                     ▼
 master ──► local beat tracker ──► BEAT GRID (hard rail: beats.json, bars, bar 0 pickup)
   │                                 │ bar numbers + times
   ├──► Gemini (the ONE audio pass) ─┼──► sections + elements per section, on bar numbers
   ├──► ONNX MDX-Net stems ──────────┼──► per-bar stem energy (confirms / rejects elements)
   ├──► user lyrics + vocal stem ────┼──► words on the grid (whisper.cpp alignment)
   └──► (experiment) diarization ────┘──► who sings, per bar (pyannote, on device)
                                     ▼
                        PER-BAR TIMELINE (timeline.json)
                                     ▼
          LLM director (text only: reads the timeline, no audio): intent per section
                                     ▼
          deterministic bar optimiser: rules, coverage, variety ──► EDL (switches)
```

Rule kept from the plan: **signal processing decides time, AI decides taste.** No model ever
produces a cut time; models produce bar numbers and labels, the grid turns them into times.

**One audio pass, everything else text (decided, revised 12 Dec 2026).** The Gemini sections +
elements pass is the **only** call that sends song audio. Its structured result (sections and
elements on the bar grid) is the baseline for every later cut. The AI cut pass stays text-only:
it works from the per-bar timeline built on that baseline plus local intelligence (user-provided
lyrics aligned to the vocal stem, MDX-Net stem activity, and later local visual signals, §7.4).

## 3. Beat grid: the hard rail (decided)

**Input at project setup.** The user enters BPM, time signature (default 4/4) and the first
downbeat (a time, set by clicking the waveform or tapping along). Most artists know their BPM; a
click track or DAW session makes it exact. For the MVP the song is a studio master, so one
constant BPM is the norm.

**Pickup bar (decided).** A song may start with a pickup (anacrusis): notes before the first full
bar. The user marks the first *full* downbeat as bar 1; anything before it is **bar 0**, a partial
bar counted back from bar 1 by whole beats. Bar 0 is a real bar everywhere downstream (sections,
elements, timeline, optimiser); the first cut after the opening shot can land on bar 1.
`beats_ms` includes the pickup beats; `downbeats_ms[0]` is bar 1, and `pickup_beats` (0 if none)
says how many beats bar 0 holds.

**Verification.** The existing tracker (`beats::analyse`) still runs. Compare its beats with the
user grid in 8-bar windows:

- tempo agreement within 1 % (allowing ×2 and ×½), and
- median beat offset under 30 ms per window.

On disagreement, never silently override. Flag the windows on the ruler ("bars 41–56 drift by up
to 80 ms") and offer a **nudge**: shift the whole grid, or from a bar onward, by ±10 ms steps or by
dragging a bar line, or correct the BPM. For a studio master a disagreement almost always means a
wrong BPM, a wrong first downbeat, or a ×2 / ×½ confusion, which the nudge and the BPM field fix.
Tap-along anchors and a full tempo map for drifting live performances are post-MVP (§13).

**Data.** `Beats` already stores explicit `beats_ms` and `downbeats_ms`, and every user of the grid
(sections, auto-cut, AI cut, MCP `get_song`) already reads the lists, so a later tempo map needs no
new consumer logic. Add, with `serde(default)` for old projects:

```json
{ "bpm": 128.0, "beats_ms": [...], "downbeats_ms": [...], "confidence": 0.91,
  "beats_per_bar": 4, "beat_unit": 4, "pickup_beats": 1,
  "source": "user | tracked",
  "verify": [{ "from_bar": 41, "to_bar": 56, "max_offset_ms": 80 }] }
```

The time signature is stored and passed through, and the literal "4/4" goes from the sections
prompt ("in 4/4") and the AI cut prompt ("bars of 4/4"), which are now given `beats_per_bar` /
`beat_unit` from the grid. Simple meters (4/4, 3/4, 2/4) are the MVP. Making `beats::analyse`
(`step_by(4)`) and the verifier meter-aware for compound and odd meters (6/8, 7/8) is post-MVP
(§13).

**Cut timing.** A cut "on bar 17" is placed one frame **before** the bar line at the project's
rational fps (`timebase::Fps`), per the director skill's 1-frame-early rule, so the new picture is
on screen when the beat hits. This is applied once, in the validator, not by models.

## 4. One Gemini audio pass: sections and elements (decided)

Extend the existing sections pass (`sections.rs`) rather than adding a second call. This is the
only pass that sends audio; its result is cached and is the baseline every later cut (AI cut,
optimiser, no-AI baseline) builds on, so re-cutting never re-sends the song. Gemini gets
the audio plus the grid (BPM, time signature, numbered bars with times, from §3) and answers in
**bar numbers**. Its timing is rough; bar numbers snap it onto our grid, exactly as
`from_answer` does today.

Privacy: only compressed song audio goes to Gemini, with the user's own key. Footage never leaves
the Mac. Lyrics, when the user has entered them, may be included in the prompt as text. (Today we send 16 kHz mono WAV; Gemini downsamples audio to 16 kHz
mono anyway, so sending 16 kHz FLAC or Opus cuts upload size 2–5× with no loss to the model.)

**Proposed response schema** (Gemini `responseSchema`, simplified):

```json
{
  "genre": "pop rock",
  "sections": [
    {
      "label": "Chorus 1", "kind": "chorus",
      "start_bar": 25, "end_bar": 40,
      "energy": "high",
      "lead": "lead vocal",
      "notes": "full band, big drums",
      "elements": [
        { "kind": "vocal_lead",     "start_bar": 25, "end_bar": 40, "who": "lead singer" },
        { "kind": "vocal_harmony",  "start_bar": 33, "end_bar": 40, "who": "backing vocals" },
        { "kind": "drum_fill",      "start_bar": 40, "end_bar": 40, "beat": 3 },
        { "kind": "guitar_riff",    "start_bar": 25, "end_bar": 32 },
        { "kind": "synth_lead",     "start_bar": 33, "end_bar": 40 }
      ]
    }
  ]
}
```

- `kind` for elements is an **open string (decided)**: no fixed list, Gemini names what it hears.
  The prompt gives examples to steer the style (snake_case, short): `vocal_lead`,
  `vocal_harmony`, `vocal_backing`, `call_response`, `rap`, `guitar_solo`, `guitar_riff`,
  `bass_feature`, `keys_solo`, `synth_lead`, `drum_fill`, `drum_break`, `build`, `drop`,
  `riser`, `stop` (band hits silence), `a_cappella`, `tempo_change`.
- `lead` names what carries the section (what the eye should follow).
- `beat` (optional, 1-based) lets a fill or stop sit inside a bar.
- `who` is a free-text guess; it is mapped to camera groups later (§7), never trusted directly.
- The optimiser recognises a few kinds by name or prefix where it has a rule (`drum_fill`, `stop`,
  `*_solo`, `vocal_*`, `drop`); every other kind is still shown, stored, given to the LLM director,
  and checked against stems by its likely stem (vocals / drums / bass / other), but carries no
  dedicated optimiser rule.

**Validation** in Rust: clamp bars to the grid, drop elements outside their section, sections
tile the song as today. Elements are stored in `sections.json` beside each section
(`serde(default)`, so existing files load). The ruler band gains a thin element lane;
right-click to delete or relabel, as sections already allow.

## 5. Stems on device: MDX-Net in ONNX (decided: ONNX MDX-Net, not Python Demucs)

**Purpose.** Not audio quality: a per-bar **activity map** (RMS energy per stem per beat/bar)
that confirms or rejects Gemini's element labels. A "guitar solo" in bars 49–56 with no rise in
the "other" stem, or a "drum fill" with no drum onsets, is a hallucination and is dropped or
marked low confidence. The map also feeds the optimiser directly (who is playing).

**Runtime.** [`ort`](https://github.com/pykeio/ort) (ONNX Runtime bindings, MIT/Apache-2.0) with
the Core ML execution provider, CPU fallback. MDX-Net models take a spectrogram, not raw audio,
so STFT and inverse STFT run in Rust (`rustfft` is already a dependency); the model is just the
mask network. That keeps the ONNX graph simple and Core ML friendly. Run on the master at 44.1 kHz
once per song, cached by file hash + model id, in a background job with progress like the whisper
download. For the activity map, inverse STFT is optional: energy can be read from the masked
spectrogram directly. We only need audio stems for lyrics alignment (vocals).

**Candidate models** (to verify, licences first):

| Model | Stems | Source | Licence status |
| --- | --- | --- | --- |
| UVR-MDX-NET Voc_FT / Kim_Vocal_2 | vocals / rest | UVR model repo (ONNX files) | Code MIT (UVR). **Weight licence not stated**; ask authors. |
| UVR-MDX-NET Inst_HQ_3 | instrumental / vocals | UVR model repo | As above. |
| kuielab MDX-Net (MDX 2021 submission) | vocals, drums, bass, other (one model per stem) | `kuielab/mdx-net` | Code MIT; weights trained on MUSDB18-HQ: check whether the dataset's research-only terms carry to weights. |
| htdemucs exported to ONNX (fallback) | 4 stems | community exports of `adefossez/demucs` | Demucs MIT; export quality and Core ML op coverage unverified. |

**Weight licences (decided).** MUSDB18 is licensed for research use; several community MDX weights
state no licence at all. Weights are therefore **not bundled**: they are **downloaded on first use
with a clear notice** (model name, source, stated licence or "no licence stated", size), pinned by
URL + SHA-256, into the models folder, like the whisper models today. The app's own code stays
Apache-2.0; THIRD-PARTY-NOTICES records each model and its terms. User-supplied stems (already
allowed by the plan) remain an alternative, and Demucs weights (MIT) a fallback if a source
disappears.

**Feasibility spike (½–1 day):** run Kim_Vocal_2 and the kuielab drums model via `ort` + Core ML
on a 4-minute song on an M-series Mac. Pass: under 60 s per stem, Core ML EP actually used (not
silently CPU), vocal stem good enough for whisper alignment.

## 6. Vocals and lyrics (decided)

- **Lyrics are provided by the user up front** (pasted at project setup, editable later). They are
  aligned to the vocal stem on device; there is no transcription-only path and **no cloud
  transcription** (no ElevenLabs or other speech service).
- **No lyrics entered** (instrumental, or the user skipped it): no word timing; vocal elements
  still come from Gemini and the vocal stem's activity.
- **Low confidence** (held notes, melisma, screams, stacked harmonies): those words fall back to
  bar-level timing (word belongs to bar N, no sub-bar time). The optimiser only needs bars.

**Can whisper.cpp align them, avoiding Python?** Probably well enough, via a two-step method:

1. Transcribe the vocal stem with whisper.cpp, `token_timestamps` (and DTW timestamps where the
   model has alignment heads), lyrics passed as the initial prompt to bias vocabulary.
2. Align the recognised words to the user's lyrics with a sequence alignment (Needleman–Wunsch on
   normalised words). Matched words take whisper's times; unmatched runs are interpolated between
   matched neighbours if short, else fall back to bar timing.

This is not true forced decoding (stable-ts forces the known tokens through the decoder and reads
cross-attention), so it is weaker on sparse or mumbled vocals. **Spike:** compare it with stable-ts
on two songs; accept the whisper.cpp path if ≥ 85 % of words land within one beat of stable-ts.
Otherwise stable-ts runs in the sidecar (§8).

Prerequisite: move `whisper.rs` from `app/` into a shared crate (or behind a `whisper` feature in
`stagehand-core`) so the CLI and `stagehand-mcp` can use it too. Its current initial prompt and
`♪` filtering are speech-tuned and need a singing profile.

## 7. Combining the signals

### 7.1 Per-bar timeline

One derived file, `timeline.json`, rebuilt whenever an input changes. One row per bar:

```json
{ "bar": 33, "start_ms": 64120, "end_ms": 65995, "beats": 4,
  "section": "Chorus 1", "section_kind": "chorus", "energy": "high",
  "elements": [{ "kind": "vocal_harmony", "conf": 0.8, "source": "gemini+stems" },
               { "kind": "synth_lead", "conf": 0.4, "source": "gemini" }],
  "stems": { "vocals": 0.82, "drums": 0.91, "bass": 0.77, "other": 0.65 },
  "singers": ["S1", "S2"],
  "words": "and the monsters come out",
  "fill_on_beat": null }
```

Every value carries its source; confidence is reduced where Gemini and stems disagree.

### 7.2 LLM as director

The AI cut pass (`aicut.rs`) **stays text-only (decided)**: no audio is sent. Instead of today's
bars and section labels it gets the compact timeline as text (one line per bar, §7.1), built on
the sections + elements baseline from the single audio pass (§4) plus local intelligence: lyrics
aligned to the vocal stem, MDX-Net stem activity, and later local visual signals (§7.4). It also
gets takes/groups with coverage and notes, and the brief. It returns **intent per section**, not a
finished cut:

```json
{ "sections": [{ "section": "Guitar solo", "feature": "group:Guitarist",
                 "pace": "fast", "shot_mix": "close", "notes": "stay on hands" }],
  "moments": [{ "bar": 56, "beat": 3, "what": "drum fill into chorus", "show": "group:Drummer" }],
  "summary": "..." }
```

The current `cuts` output stays supported (Claude over MCP and the existing behaviour). Explicit
cuts are fixed points for the optimiser, which fills the rest (§7.3).

**Privacy (decided):** the AI cut pass sends **no audio**, as today (project Phase 4, PR #21);
only the sections pass sends song audio, never footage, with the user's own Gemini key. The AI cut
row and Privacy list in [`docs/agents.md`](../agents.md) therefore stay true and need no change.

### 7.3 Deterministic bar optimiser

A dynamic program (Viterbi) over bars × choices (takes at a group level, groups/loose takes at
the top level, run per level as `cut_on_bars` already is). Hard constraints:

- footage covers the whole shot (existing validator);
- cuts on bar lines; beat-level cuts inside a bar only for marked `drum_fill` / `stop` moments
  **in high-energy sections** (chorus, solo, drop, or any section with `energy: high`); in every
  other section a fill or stop is handled at bar level (cut on the downbeat after it) **(decided)**;
- every cut 1 frame early (§3);
- minimum shot length: 1 bar, or 2 beats in fast sections; maximum from section pace.

Soft costs (weights tunable, defaults from the director skill's pacing table):

- soloist on screen during a solo; active singer's group on sung lines; harmony entry → wide or
  the harmony singer;
- cut on the downbeat after a drum fill, optionally to the drummer during it;
- section start = cut; pace per section energy;
- variety: penalise repeating a choice or returning within N bars, reward using every group;
- LLM intents as bonuses.

**Explicit cuts from the LLM or Claude (decided).** An explicit cut stands as given unless it
breaks a hard rule above (off the grid, i.e. not on a bar line or an allowed beat; or a shot below
the minimum length; or footage that does not cover it). A cut that breaks a hard rule is snapped to
the nearest legal line if that fixes it, otherwise dropped, and the change is reported in the
suggestion's notes. The optimiser does not move or remove legal explicit cuts for soft reasons; it
fills the stretches between them.

The output is an ordinary EDL revision through `suggestions.json`, undoable as today. The same
optimiser can replace `beats::cut_on_bars` as the no-AI baseline (timeline without the director).

**Mapping musical roles to cameras.** Groups already exist per band member. Add an optional role
per group (`vocals`, `guitar`, `drums`, `bass`, `keys`...), suggested from group names and angle
notes, confirmed with one click. Stems and elements then map to groups by role.

### 7.4 Later: local visual signals

On proxies, on device (Apple Vision): shot type (wide/medium/close), faces and mouth movement,
focus/sharpness, motion. They join the per-bar timeline the text-only AI cut reads (§7.2) and
feed the optimiser's costs (avoid soft-focus shots, prefer close-ups
on vocal lines). Out of scope for this sprint.

## 8. Python sidecar boundary (decided: likely needed for some pieces)

Needed only for pieces without a good native path: stable-ts (if the whisper.cpp spike fails) and
pyannote (if not via ONNX). Everything else in this doc is Rust + ONNX. Like everything else here,
the sidecar runs on device only; no cloud speech service is used.

- **Process model:** one CLI, `stagehand-analysis <task> --in request.json --out result.json`,
  spawned per job by core. Stateless; no server, no ports. Progress as JSON lines on stderr;
  exit code + `{ "error": ... }` on failure. Cancel = kill the process.
- **IPC:** JSON files in the project folder (`analysis/<task>-<hash>.json`), all times in ms on the
  master clock, every result with `model`, `model_version`, `confidence`. Inputs are WAV paths
  written by core (vocal stem, master), so the sidecar never decodes video.
- **Packaging:** ship only the signed `uv` binary in the app bundle. On first use of a sidecar
  feature, `uv` installs a pinned Python and a locked environment (`uv.lock`, `--frozen`) into
  `~/Library/Application Support/app.stagehand.mac/analysis/`, outside the signed bundle, like
  whisper models today. Opt-in with size shown (PyTorch ≈ 1–2 GB). Notarisation covers our
  binaries; the environment is downloaded data run by a child process.
- **Models:** downloaded on demand into the same models folder, pinned by URL + SHA-256; gated
  Hugging Face models (pyannote) need the user to accept terms, so prefer ungated mirrors or ONNX
  exports where the licence allows.
- **Apple Silicon:** PyTorch MPS for stable-ts and pyannote; CPU fallback. Measure, because MPS op
  coverage for these models is partial.

## 9. What this changes in the technical plan

| Plan §5 said | Now |
| --- | --- |
| Beats/downbeats from `beat_this` in the sidecar | User-supplied BPM/time sig/downbeat is the grid; the existing Rust tracker verifies it. `beat_this` (via ONNX) only if verification proves too weak. |
| Sections from `all-in-one` or a novelty detector | Gemini sections + elements on our bar numbers (already partly built). User edits win. |
| Demucs stems in Python | MDX-Net in ONNX via `ort` + Core ML, in process. |
| Lyrics via stable-ts or whisper.cpp | User-provided lyrics aligned on device: whisper.cpp first (in process), stable-ts in the sidecar only if the spike says so. No cloud transcription. |
| Sidecar for all analysis | Minimal sidecar for stable-ts / pyannote only, possibly none. |

## 10. Build order

Adjusted from the agreed draft: the optimiser moves ahead of lyrics, because it already pays off
with grid + elements + stems, and it fixes the timeline format before lyrics and singers add
columns to it.

Phases are labelled **ACI.1 to ACI.6**, matching the Unisoul sprint "Phase 4 follow-on: AI cut
audio intelligence". They follow the project's existing Phase 4 (sections pass, PR #19; AI cut,
PR #21) and are separate from the project's Phase 1 to 7 in
[technical-plan.md §10](../technical-plan.md#10-roadmap).

| ID | Phase | Scope | Acceptance |
| --- | --- | --- | --- |
| ACI.1 | Beat grid | User BPM, time sig, first downbeat at setup; bar 0 pickup; tracker verification of the user BPM per 8 bars; flag and nudge; time signature passed to prompts instead of literal 4/4; 1-frame-early cut placement in the validator | On 3 of Ben's studio-master songs every bar line is within 20 ms of a hand-checked grid after at most one nudge; a song with a pickup gets a correct bar 0 and bar 1; a wrong user BPM is flagged, never silently overridden. |
| ACI.2 | Gemini sections + elements | Extend the sections pass schema (§4), grid in the prompt, compressed audio, element lane on the ruler, MCP `get_song` shows elements | Sections start on the right bar for Ben's songs (as today's exit criterion); ≥ 80 % of hand-marked solos, fills, drops and harmony entries are found within ±1 bar; elements editable. |
| ACI.3 | ONNX stems + activity map | `ort` + Core ML MDX-Net, weights downloaded on first use with a notice, Rust STFT, cached per-beat/per-bar stem energy, element confirm/reject | Each model's source and terms recorded in THIRD-PARTY-NOTICES and shown in the first-use notice; ≤ 60 s per stem for a 4-minute song on an M-series Mac; ≥ 1 seeded fake "solo" is rejected; activity map visible on the ruler. |
| ACI.4 | Timeline + optimiser + AI cut on the timeline | `timeline.json`, group roles, Viterbi optimiser with the rules in §7.3 (explicit LLM cuts stand unless they break a hard rule; beat-level fill cuts only in high-energy sections), AI cut stays text-only and reads the per-bar timeline (no audio sent) and returns intents, optimiser as the new baseline | Every cut is 1 frame before a bar/beat line; no shot under the minimum; no beat-level cut outside a high-energy section; legal explicit cuts kept unchanged; soloist on screen in ≥ 90 % of solo bars where covered; Ben rates the cut better than today's AI cut on 2 songs. |
| ACI.5 | Lyrics | Move whisper into a shared crate; user lyrics entered at setup; whisper.cpp alignment spike vs stable-ts; low-confidence bar fallback; words in the timeline; sidecar only if the spike fails; no cloud transcription | ≥ 85 % of the user's lyric words within one beat of a hand-checked reference; no lyrics means no word timing, nothing breaks; vocal lines drive the singer's group in the cut. |
| ACI.6 | Diarization experiment (lower priority) | On-device pyannote only, see §11 | Report with a go / no-go against §11's criteria. |

## 11. Experiment: who is singing (lower priority)

**Goal:** find when different singers come in, so the cut can follow the active singer.

**Options (decided: on device only):** pyannote. ONNX availability: pyannote's segmentation model
has community ONNX exports (for example in sherpa-onnx, Apache-2.0), which would run in process via
`ort` with a speaker-embedding model and clustering in Rust; unverified for singing. Otherwise
pyannote 3.x in the sidecar on MPS. No cloud diarization: ElevenLabs and similar services are not
used.

**Risks:** overlapping harmonies and backing vocals (diarizers assume one speaker at a time and are
trained on speech, not singing); vibrato and pitch range shifting embeddings; speakers are
anonymous (S1, S2). Mapping S1 → a camera group needs either local lip-sync matching on proxies
(mouth movement vs vocal-stem envelope per singer's angles) or a one-click "this is Anna" label per
singer in the UI.

**Test plan on Ben's "Monsters" project:**

1. The user (Ben) provides ground truth: for each bar, which singer(s) sing (spreadsheet or ruler
   labels).
2. Run on the vocal stem: (a) pyannote ONNX via `ort`, (b) pyannote in the sidecar.
3. Score per bar, after the best S→singer mapping.

**Success criteria:** ≥ 85 % of solo-sung bars get the right singer; singer changes found within
±1 bar; overlapping bars marked "several" rather than a wrong single name in ≥ 70 % of cases;
runs on device in under 2 minutes for a 4-minute song. Below that, ship the manual alternative:
a per-bar singer lane the user paints, which the optimiser uses the same way.

## 12. Decisions on the open questions (12 Dec 2026)

Ben's answers, folded into the sections named.

1. **MDX weight licences:** download on first use with a clear notice is acceptable; weights are
   not bundled (§5).
2. **Audio on the AI cut pass:** no (revised 12 Dec 2026). The AI cut is text-only. Only the
   sections + elements pass sends song audio (never footage) to Gemini, with the user's own key;
   its structured result is the baseline for all later cuts. The AI cut works from the per-bar
   timeline built on that baseline plus local intelligence (aligned lyrics, stem activity, later
   local visual signals) (§2, §4, §7.2). `docs/agents.md` stays as it is.
3. **ElevenLabs:** not used at all. Lyrics are provided by the user up front; no cloud
   transcription (§6). The diarization experiment stays on device only (pyannote) and is lower
   priority (§11).
4. **Element vocabulary:** no fixed list; open strings from Gemini (§4).
5. **Pickup bar:** supported as bar 0 (anacrusis) (§3).
6. **Optimiser vs LLM:** the LLM's explicit cuts stand unless they break a hard rule (off the grid,
   below the minimum shot length); the optimiser fills the rest (§7.3).
7. **Drum fills:** beat-level cuts allowed on fills in high-energy sections (chorus, solo, drop);
   bar level elsewhere (§7.3).
8. **Ground truth / labels:** the user provides them: BPM, time signature, first downbeat, lyrics,
   and corrections. The MVP targets music videos cut to studio master tracks, not live recordings,
   so ACI.1 keeps verification of the user's BPM and moves live drift and odd meters to §13.

## 13. Post-MVP

Kept for later, once the studio-master MVP works:

- **Tempo map for live recordings:** tap-along over a stretch, taps become anchors (bar → time)
  with linear interpolation between them; one anchor = a constant grid, many = a drifting live
  performance. Data: `"anchors": [{ "bar": 1, "ms": 412 }, ...]` and `"source": "user+anchors"`
  in `beats.json`. Acceptance then: a live-played song's bar lines within 20 ms of a hand-checked
  grid after at most 2 anchors.
- **Odd and compound meters (6/8, 7/8...):** make `beats::analyse` (`step_by(4)`) and the verifier
  meter-aware, and test on an odd-meter song. Everything downstream already speaks bar numbers.
