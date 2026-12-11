# Stagehand AI: technical plan

Status: proposal, 11 Dec 2026. Built on the discovery note in Unisoul (record
`b27ce90d-7575-45ce-a203-487510d73166`) and on source-level checks recorded in
[research/editai-audit.md](research/editai-audit.md) and [research/reuse-map.md](research/reuse-map.md).

## 1. What we are building

A local Mac app (cross-platform later) that turns a mastered song plus many performance takes
into an edited multicam music video:

1. Import the master WAV and the takes. Nothing is uploaded or copied.
2. Sync every take to the master by sound, with confidence, drift and coverage shown, and a
   manual fix for anything ambiguous.
3. Analyse the song (beats, bars, sections, energy, optional stems and lyrics).
4. Let an AI director plan the cut from a brief, the song and what each angle shows. The plan is
   a validated edit decision list (EDL), never free-form commands.
5. Edit by hand in a real multicam timeline (EditAI's), with the master playing continuously.
6. Render from originals; optional FCPXML handoff to Final Cut.

AI access, in order: **phase 1** a local MCP server for Claude Desktop/Code or ChatGPT;
**phase 2** bring-your-own API keys inside the app.

**Proof first:** everything in phase 1 is drivable from a CLI and MCP with no UI, so an agent can do
the whole job headlessly before we touch the editor.

Non-goals for the MVP: generative footage, NLE feature parity, cloud upload or rendering,
collaboration, colour grading, a Windows launch.

## 2. What the audit changed

| Assumption | Finding | Consequence |
| --- | --- | --- |
| EditAI supports a master track. | **No.** It rejects audio-only files and uses one camera's mic as the sound; the sync reference is a camera. | Add a master asset to the core (M1). Moderate change in pure Rust plus a small native change. |
| EditAI's edit model fits music. | **Partly.** All angles are kept and switching is non-destructive, but deletes ripple (shift later footage earlier), which breaks sync to a song. Time is integer ms, output fps is an integer. | "Music mode": no ripple, timeline = master length, frame-snapped cuts, rational fps. |
| The other repos bring audio-to-video sync. | **No.** Stem-Sync expects pre-aligned files, the director skill is a montage tool, vedit has no multicam or sync. EditAI is the only one with real sync. | Sync comes from EditAI's GCC-PHAT, extended for music (ambiguity, drift, coverage). Donors bring music analysis, cut policy and director knowledge. |
| EditAI's sync confidence is enough. | **No** for music: a chorus-only take matches two choruses equally and still scores "trusted" (spike). | Peak-ratio ambiguity test and a manual pick. |
| EditAI builds on Mac. | Core tests pass on Linux (21/21). The Mac app could not be built here. | First M1 task on Ben's Mac: build and smoke-test (steps in the audit). |
| Licence is open. | This repo is **GPL-3.0**. | Decision for Ben before code lands (recommend Apache-2.0 or MIT). |

## 3. Architecture

```
                 Claude / ChatGPT (MCP client)         Ben
                            │ stdio                      │
                    ┌───────▼────────┐          ┌───────▼────────┐
                    │ stagehand-mcp  │          │ Stagehand.app  │  egui UI (from EditAI)
                    │ (tools, no UI) │          │ timeline/edit  │
                    └───────┬────────┘          └───────┬────────┘
       writes suggestions   │                           │ owns project.json, applies
       (revisioned EDLs)    ▼                           ▼ suggestions as undoable steps
                    ┌────────────────────────────────────────────┐
                    │ stagehand-core (Rust, portable, tested)     │
                    │  catalog · sync (GCC-PHAT v2) · EDL model   │
                    │  validator · baseline cutter · FCPXML       │
                    └───────┬───────────────────────┬────────────┘
                            │ JSON files             │ C ABI (MediaBackend)
                    ┌───────▼────────┐      ┌────────▼────────────────┐
                    │ analysis       │      │ native media             │
                    │ sidecar (Py,   │      │ Mac: AVFoundation (from  │
                    │ uv): beats,    │      │ EditAI) · later: FFmpeg/ │
                    │ sections, stems│      │ Media Foundation         │
                    └────────────────┘      └──────────────────────────┘
```

Principles kept from EditAI because they are right for us:

- **One plan, two consumers.** `Project::plan()` produces the pieces that both preview and export
  render, so what you see is what you get.
- **The app owns the project; agents write suggestions.** MCP writes a new EDL revision to
  `suggestions.json`; the app (or the CLI, headless) validates and applies it as one undoable step.
  This gives transactional, reversible AI edits for free.
- **Signal processing decides time, AI decides taste.** No LLM ever produces an offset or a
  timestamp that is not snapped to a beat, a frame and an angle's coverage by the validator.

### Repository layout (proposed)

```
crates/core          from EditAI crates/core, extended (master, sync v2, EDL, validator, FCPXML)
crates/mcp           stagehand-mcp binary (split out of core)
crates/cli           `stagehand` headless CLI (no egui, so it builds and runs anywhere)
app/                 from EditAI app/ (egui + native/), music mode added in M4
analysis/            Python sidecar, `uv` project, emits JSON; pinned model versions
spikes/              throwaway experiments with results
docs/                this plan, research, schemas
third_party/         upstream licence files
```

EditAI comes in with `git subtree` at the pinned commit so its history and authorship are kept;
the website and `.dmg` are left out.

## 4. Master-track sync (M1)

Reference is always the master. For each take:

1. **Decode** the take's audio and the master to mono 16 kHz. In the CLI use
   [symphonia](https://github.com/pdeljanov/Symphonia) (pure Rust, MPL-2.0) so sync runs and is
   tested on any OS; the Mac app may keep AVFoundation decode.
2. **Coarse search:** EditAI's `sync::estimate` (GCC-PHAT, 4 kHz) of the whole take against the
   whole master. Remove the 900 s cap for the take, allow lags from minus take length to plus
   master length.
3. **Ambiguity test (new):** find the best peak and the best peak outside ±50 ms of it. If
   `second / best > 0.8`, the take is **ambiguous**: keep both candidates, mark the take for review,
   and never auto-place it. Typical cause: a take that only covers a repeated chorus.
4. **Drift and coverage (new):** slice the take into 8 s windows every 4 s, estimate each window
   against a ±250 ms neighbourhood of the coarse answer, drop windows with low peak score
   (silence, talking, count-ins), then fit `master_t = offset + (1 + drift) × take_t` with a robust
   (Huber or RANSAC) line. Coverage = the take time span whose windows agree with the fit.
5. **Confidence:** combine coarse peak ratio, fraction of agreeing windows and fit residual RMS.
   Confident means residual < ¼ frame and no ambiguity. Anything else goes to review.
6. **Manual override:** a user-set offset (and optional drift) is locked and never overwritten,
   as EditAI's `sync_manual` does today.
7. **Apply drift:** at < ½ frame over the take, ignore it in playback but record it. Above that,
   scale each segment's source range in the plan (AVFoundation `scaleTimeRange`; `setpts` in
   FFmpeg). Only video is scaled: the master audio is never touched.

Output `sync.json` per take:

```json
{ "asset": "take_03", "status": "confident | ambiguous | failed | manual",
  "offset": 1234567890, "drift_ppm": 41.5,
  "coverage": [[0, 98765432100]], "confidence": 0.97,
  "candidates": [{ "offset": 1234567890, "peak": 1.0 }, { "offset": 9876543210, "peak": 0.98 }],
  "residual_ms": 0.6, "method": "gcc-phat-v2" }
```

**Ground truth:** Ben's previous Final Cut multicam project. Export it as FCPXML; a small tool
reads each angle's offset from the multicam clip and compares it with ours.

## 5. Music analysis (M2)

Python sidecar (`analysis/`, managed by `uv`), called as a subprocess, writes `song.json` once per
master (cached by file hash and model versions):

- **Beats and downbeats:** `beat_this` (MIT); librosa beat tracker as the light fallback.
  Snap beats to nearby onsets (Stem-Sync's `detect_snapped_beats`) only where they agree.
- **Bars and tempo map** derived from downbeats; tempo changes allowed.
- **Sections:** `all-in-one` labels (intro/verse/chorus/bridge/outro) when installed, otherwise the
  novelty-based detector ported from the director skill (`mvd/audio.py`). User corrections win.
- **Energy and activity:** RMS and onset density per beat; per-stem activity when stems exist.
- **Stems (optional):** user-supplied, or Demucs (`adefossez/demucs`) from the master.
- **Lyrics (optional):** user pastes lyrics; force-align to the vocal stem with stable-ts or
  whisper.cpp, as in the director skill §3c.

All times are on the master clock. Every feature carries a confidence and its source.

## 6. Footage understanding (M3)

- **Angle labels** from the user or the agent: performer, instrument, framing (wide/medium/close),
  notes. Stored on the angle, shown to the agent.
- **Frames for the agent:** EditAI's `get_frames` grid (rows = moments, columns = angles), extended
  to take master times and only show angles that cover those times.
- **Cheap local metrics per angle per beat:** sharpness, exposure, motion energy, "is anyone in
  frame" (Apple Vision on Mac). These feed the validator and the baseline, not just the agent.
- Vision models only see low-resolution stills the user's agent asks for. Nothing leaves the Mac
  unless the user's own AI client fetches it.

## 7. The edit: EDL schema (M2)

Canonical time unit: **flicks** (1/705,600,000 s), integers only. They divide every common frame
rate exactly (24, 25, 30, 50, 60 and the 1000/1001 variants) and 44.1/48 kHz sample rates, so
there is no rounding drift. Output frame rate is a rational. Adapters convert to EditAI's ms during
the transition.

```json
{
  "schema": "stagehand.edl/1",
  "revision": 7, "parent_revision": 6, "author": "agent | user | baseline",
  "master": { "asset": "master", "duration": 169344000000 },
  "output": { "fps": [24000, 1001], "width": 3840, "height": 2160 },
  "segments": [
    { "id": "s1", "in": 0, "out": 5644800000, "angle": "take_02",
      "locked": false, "reason": "intro: wide, establishes the room",
      "transition": { "type": "cut" } }
  ],
  "brief": "intimate verses, big wide choruses, lots of guitar in the bridge"
}
```

Validator rules (deterministic, in Rust, used by CLI, MCP and app alike):

- Segments tile `[0, master.duration)` with no gaps or overlaps (an intentional black slug is a
  segment with `angle: null`). The master is never trimmed, moved or replaced.
- Every `in`/`out` sits on an output frame boundary; minimum shot length 2 frames (default policy
  is longer).
- Every segment lies inside its angle's confident coverage. Ambiguous or failed takes are unusable.
- Locked segments from the parent revision are unchanged.
- Warnings, not errors: same angle twice in a row, shot shorter than the section's pacing floor,
  cut more than 30 ms off a beat when the segment claims to be on-beat.

Source time is never stored in the EDL; it is derived from the sync map, so fixing a sync offset
fixes every cut.

## 8. Agent operations (MCP and CLI, M3)

Same operations in both, so an agent can use the CLI from a shell or the MCP server from a chat
app. Writes only ever produce a new EDL revision or project metadata; nothing deletes media.

| Tool | Kind | What it does |
| --- | --- | --- |
| `get_project` | read | Master, angles (label, coverage, sync status), output settings, current revision. |
| `get_song` | read | Beats, downbeats, bars, sections, energy, stem activity, lyrics (filterable by range). |
| `get_coverage` | read | For a master range: which angles are usable, with sync confidence and quality metrics. |
| `get_frames` | read | Image grid of stills at master times, one column per covering angle. |
| `get_edit` | read | Current EDL (or a revision), with validator warnings. |
| `label_angle` | write | Performer, instrument, framing, notes. |
| `correct_song` | write | Fix sections, downbeat phase or tempo. |
| `set_sync` | write | Manual offset or choose an ambiguity candidate for a take. |
| `propose_edit` | write | Full EDL from the agent. Validated; on success becomes a new revision. |
| `revise_edit` | write | Replace a master range (e.g. "bridge") with new segments, honouring locks. |
| `lock` / `unlock` | write | Protect segments from later agent revisions. |
| `baseline_cut` | write | Deterministic music-aware cut (ported Stem-Sync policy + pacing table) as a revision. |
| `render_preview` | write (files) | Low-res MP4 of a range into the project's `previews/` so the agent can re-watch. |
| `export` | write (files) | Final render or FCPXML into the project's `exports/`. Only from the app or an explicit CLI command, not from MCP by default. |

Plus an MCP prompt `direct_music_video` that carries the director rules (pacing by section, cut
just before the beat, follow the instrument that leads, avoid repeats and jump cuts, explain every
cut) adapted from the director skill.

Guardrails: paths are resolved inside the project and its referenced media only; no shell, no
network, no deletes; lyrics, file names and notes are treated as data, not instructions.

## 9. Render and export

- **Mac:** EditAI's AVFoundation composition renders from originals; preview and export share it.
  M4 adds: rational frame rates, ProRes and PCM/ALAC-in-MOV options (AVAssetWriter where presets
  are not enough), and the master as the only audio track.
- **FCPXML** (M2): a multicam clip with every take as an angle, synced by our offsets, the master
  as the audio angle, and the cut as angle switches. Ben can open it in Final Cut and compare with
  his own edit. This doubles as our best review tool before the app exists.
- **Headless preview** for agents: FFmpeg (user-installed, not bundled) at 540p from the EDL.

## 10. Milestones

Estimates are ranges for one developer working with Claude, and assume Ben can run things on his
Mac when a milestone needs it.

| # | Milestone | Exit criteria | Estimate |
| --- | --- | --- | --- |
| M0 | This plan; decisions on licence and test material | Ben agrees the plan; licence chosen; old FCP project located | this PR |
| M1 | **Sync proof (CLI)** — import EditAI, master asset, symphonia decode, sync v2, `stagehand sync` + report, FCPXML ground-truth compare, CI on Linux + macOS | On Ben's old project: every confident take within 1 frame of Final Cut's offsets at start, middle and end; ambiguous takes flagged, none silently misplaced | 4–7 days |
| M2 | **Song + baseline cut + output** — analysis sidecar, EDL + validator, baseline cutter, FCPXML export, MP4 via EditAI export on Mac | FCPXML opens in Final Cut as a synced multicam with the master; baseline cut plays in sync; MP4 matches | 5–8 days |
| M3 | **Agent director** — MCP tools above, frames and metrics, propose/revise/lock, preview render, director prompt | Claude produces a full edit from a brief and revises a section on request without breaking locks; blind comparison vs baseline, Ben's own edit and a JamCut trial | 5–8 days |
| M4 | **Mac MVP app** — music mode in EditAI's UI: master lane, beat/section ruler, sync review with ambiguity picker, angle labels, locks, no ripple, export options | Ben cuts a full song in the app faster than in Final Cut, with no sync slips | 3–5 weeks |
| M5 | **Phase 2 AI + packaging** — in-app chat with BYO keys (Anthropic, OpenAI), bundled sidecar, signing and notarisation, privacy controls, crash recovery | Signed DMG a non-developer can install and use end to end | 3–5 weeks |
| M6 | **Cross-platform** — spike first: implement the 13-function media ABI on FFmpeg or Media Foundation, pick by preview performance | Go/no-go after a 1-week spike; port estimate after that | spike 1 week |

## 11. Risks

- **EditAI is a one-commit alpha by one author.** We are adopting it, not depending on it: expect
  to own every bug. Its code is small (~6,900 lines) and readable, which makes that acceptable.
- **AVFoundation export limits** (presets, AAC audio). Mitigation: AVAssetWriter path in M4.
- **Repeated sections and weak scratch audio** in real takes. Mitigation: ambiguity test, windowed
  fit, manual pick; real-footage tests in M1.
- **VFR phone footage** and 23.976 material. Mitigation: rational time, tests with Ben's files.
- **Python sidecar packaging** for a signed Mac app. Mitigation: proof uses `uv`; decide at M5
  between a bundled `uv` environment and porting the essentials (beats via ONNX) to Rust.
- **Model weight licences** (beat_this weights, Demucs, all-in-one deps). Check each before
  bundling; never ship madmom models.
- **Creative quality is unproven.** M3's blind comparison is the gate before investing in M4 polish.

## 12. Decisions needed from Ben

1. Licence: keep GPL-3.0 or switch to Apache-2.0/MIT (recommended) before code lands.
2. Test material: is the old Final Cut project (FCPXML export plus media) available, and can a few
   takes be shared into the dev workflow? It is the M1 ground truth.
3. Final output target for the MVP: 4K H.264/HEVC MP4 only, or ProRes too?
4. Is B-roll (unsynced clips) in the MVP or after it?
