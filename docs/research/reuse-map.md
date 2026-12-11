# Reuse map: what comes from where

Checked 11 Dec 2026 by cloning each repository and reading its `LICENSE` file and source. A
README badge was never taken as evidence. "Take" means copy code into Stagehand with attribution;
"Port" means reimplement the idea in our stack, citing the source; "Reference" means read only.

## Repositories

| Repo @ commit (date, commits) | Licence (file) | What it really is | Verdict |
| --- | --- | --- | --- |
| [MarshallNickolauson/EditAI](https://github.com/MarshallNickolauson/EditAI) @ `73f4b767c5b7` (2026-10-18, 1) | MIT (`LICENSE`) | Native Mac multicam editor, Rust core + egui + AVFoundation, GCC-PHAT sync, stdio MCP. See [editai-audit.md](editai-audit.md). | **Take: the base.** Whole workspace, minus the website and `.dmg`. |
| [vrgamegirl19/StemSyncVideoEditor](https://github.com/vrgamegirl19/StemSyncVideoEditor) @ `8d8d314f5ec5` (2026-01-15, 9) | MIT (`LICENSE`) | One 670-line Gradio `app.py` (librosa, moviepy 1.0.3). **No sync at all:** expects each stem paired with an already-aligned full-length video by file name (`vocals.wav` ↔ `vocals.mp4`). Stems are user-supplied; no separation. | **Port** its cut policy as our deterministic baseline: beats snapped to nearby onsets (`detect_snapped_beats`), cut only on beats with a phrase length and per-angle cooldown, switch to the angle whose mapped stem is most active (`generate_timeline`). Its section detector (RMS above 70th percentile = "chorus") is too crude to keep. |
| [guigulaoshi/music-video-director-skill](https://github.com/guigulaoshi/music-video-director-skill) @ `66de7f0dcc8d` (2026-09-25, 5) | MIT (`LICENSE`) | A Claude skill (`skill.md`, 1,421 lines) plus `mvd` Python CLI for **montages from downloaded footage** (yt-dlp, Bilibili search, scene detection). No multicam, no performance sync. | **Port** the director knowledge: section pacing table and 1-frame-early beat-cut rule (`skill.md` §6b, §6c), cut-selection rules (§6d), lyric force-alignment recipe (Demucs vocals + stable-ts, §3c), emotion timeline (§3d). **Take** with attribution `mvd/audio.py` novelty-based section detection (`_detect_sections_novelty`) and `mvd/validate.py` EDL checks as starting points. Drop everything about downloading. |
| [metiutek/editorvideo-ai](https://github.com/metiutek/editorvideo-ai) ("vedit") @ `26c4843038fe` (2026-11-27, 107) | MIT (`LICENSE`) | Python/FastAPI + browser UI over ffmpeg, ~30k lines, ~130 MCP tools, cross-platform. **No multicam and no waveform sync** (no correlation code; `allinea.py` aligns voice-over text). Identifiers and comments are mostly Italian. | **Reference**, maybe port later: `music_beats`/`check_cuts` ideas, effects and camera-move recipes (`effects.py`, `moves.py`) for phase 2 effects. Not a foundation. Its optional `ultralytics` (YOLO) extra is AGPL-3.0: do not adopt. |
| [agamm/video-agent](https://github.com/agamm/video-agent) @ `cc00d2815869` (2026-07-28, 11) | MIT (`LICENSE`) | One-file (`video_agent.py`, 2,100 lines) ffmpeg toolkit for Claude Code: watch, transcribe, cut list with reasons, render, re-watch. | **Reference** for the agent loop "write the reason for every cut, render, re-watch your output". |
| [abhibhx/OpenCut-AI](https://github.com/abhibhx/OpenCut-AI) @ `cf6da741d624` (2026-08-14, 1,413) | MIT (`LICENSE`, "Copyright 2025 OpenCut-AI") | Browser editor (fork of OpenCut) with a dozen Python AI services. Has a small JS multicam sync (`apps/web/src/lib/multicam/multicam-sync.ts`, plain cross-correlation at 8 kHz in a window). | **Reference** only. EditAI's GCC-PHAT is stronger. |
| [OrellBuehler/kerf](https://github.com/OrellBuehler/kerf) @ `db5f53e6e6c5` (2026-12-08, 2,690) | **PolyForm Noncommercial 1.0.0** (`LICENSE.md`) | Cross-platform Rust editor with embedded MCP; very active. | **Do not copy code.** Read its architecture docs only. Worth watching as the cross-platform reference when we get to M6. |

## Libraries and models we expect to use

| Component | Licence (checked) | Use | Note |
| --- | --- | --- | --- |
| [librosa](https://github.com/librosa/librosa) | ISC | onsets, beats (baseline), chroma/MFCC for sections, RMS energy | Python sidecar. |
| [beat_this](https://github.com/CPJKU/beat_this) | MIT (code, `LICENSE`) | beat + downbeat tracking, much better than librosa on real songs | Weights are downloaded from JKU's cloud: confirm the weights' licence before bundling. |
| [all-in-one](https://github.com/mir-aidj/all-in-one) | MIT (code) | beats, downbeats, section labels (intro/verse/chorus/bridge) in one model | Heavier (PyTorch, NATTEN). Pulls in madmom; check that no madmom **model files** are used. |
| [Demucs](https://github.com/adefossez/demucs) | MIT | optional stems from the master (vocals, drums, bass, other) | `facebookresearch/demucs` is no longer the maintained home; use the `adefossez` fork. Large download, optional. |
| madmom | code BSD-2; **models CC BY-NC-SA 4.0** | avoid | Noncommercial models; the music-video-director skill uses `RNNBeatProcessor` (a model) optionally. Do not inherit that. |
| whisper.cpp / stable-ts | MIT / MIT | optional lyric alignment on the vocal stem | EditAI already ships whisper.cpp. |
| egui, wgpu, rustfft, serde | MIT/Apache-2.0 | already in EditAI | |
| AVFoundation / VideoToolbox | OS | Mac media layer | Not redistributed. |
| FFmpeg | LGPL or GPL by build | only for the M6 cross-platform media layer, and optional proxy tooling | Ship an LGPL build or none; decide with the licence decision below. |

## Licence of Stagehand itself (decision for Ben)

The `stagehand-ai` repository was created with **GPL-3.0** (`LICENSE`). Everything we plan to
take is MIT, which can be included in a GPL project, so nothing is blocked. But GPL-3.0 means any
distributed fork, including a future paid or closed edition, must publish its source. If open
source is mainly a marketing angle and a commercial edition is possible later, **MIT or
Apache-2.0** keeps that option open and matches EditAI. Ben owns all the code so far, so changing it
now costs nothing; after outside contributions it gets hard. Recommendation: switch to Apache-2.0
(patent grant) or MIT before the first code lands.

## Attribution rules for the codebase

- Keep EditAI's `LICENSE` as `third_party/EditAI-LICENSE` and its copyright line in `NOTICE`.
- Every ported file starts with a header naming the source repo, path and commit.
- Maintain `THIRD-PARTY-NOTICES.md` (EditAI's is a good template) and regenerate the Rust part with
  `cargo about` or `cargo deny` in CI; the Python sidecar with `pip-licenses`.
