# EditAI audit

Audited 11 Dec 2026 against **MarshallNickolauson/EditAI @ `73f4b767c5b7d00fb8f86f74af256916837737af`**
(18 Oct 2026). Every claim below cites a file at that commit. "Verified" means read in source or
exercised by a test; "claimed" means README only.

## Summary

EditAI is a good base for the multicam editor, but it is a **podcast/interview editor**. It does
not support a separate mastered audio track today, and its edit model assumes speech editing
(ripple deletes, transcript-driven cuts). Those gaps are fixable in the pure-Rust core without
touching the native media layer much. Nothing found blocks the plan; three things contradict
the assumptions in the discovery note and are flagged below.

| Question | Answer | Evidence |
| --- | --- | --- |
| Licence | MIT, single author. Dependencies MIT/Apache/BSD/ISC/Zlib, a few MPL-2.0 crates. Uses OS codecs only (no ffmpeg/openh264 shipped). | `LICENSE`, `THIRD-PARTY-NOTICES.md` |
| Maturity | **One commit**, v0.1.0 "early alpha", ~6,900 lines of Rust/ObjC. Repo includes a 0.1.0 `.dmg` binary. No upstream community to depend on: we own what we take. | `git log`, `README.md` |
| Stack | Rust workspace: `crates/core` (pure Rust, no platform code) + `app` (egui/eframe on wgpu) + `app/native/editainative.m` (349 lines Objective-C: AVFoundation decode, stills, composition, player, export). | `Cargo.toml`, `app/build.rs` |
| Multicam model | Verified. `Project { angles: Vec<Angle>, segs: Vec<Seg>, audio: usize }`. Each `Angle` has `offset_ms` on a shared timeline; the edit is a list of `Seg { start_ms, end_ms, angle }`. All angles are kept; switching is relabelling segments. Where the chosen angle has no footage, `plan()` borrows another angle. | `crates/core/src/project.rs` |
| Separate master audio | **Not supported.** `ea_probe` rejects any file without a video track (`"no video track in this file"`), so a WAV cannot be imported. The edit's sound is one camera's mic (`Project.audio: usize`). | `app/native/editainative.m:62-73`, `project.rs` |
| Sync approach | Verified. GCC-PHAT cross-correlation on 4 kHz mono, first 900 s of each file, lags up to ±600 s, parabolic peak refinement. Reference = first camera with audio; others matched to it (or to any already-placed camera if the match is weak). One offset per camera, no drift model. Confidence = peak z-score (`GOOD_SCORE = 9`). Manual nudge and lock (`sync_manual`). | `crates/core/src/sync.rs`, `app/src/engine.rs:151-240` |
| Sync on music | Spike run (see `spikes/editai-sync/RESULTS.md`): exact on full and partial takes; **cannot flag repeated-chorus ambiguity**; single offset leaves drift error (8 ms per 80 s at 100 ppm). | spike |
| Time base | Integer **milliseconds** everywhere in the core; native layer converts with `CMTimeMake(ms, 1000)`. Cuts are not snapped to frames. | `project.rs`, `editainative.m:162` |
| Frame rate | Output fps snapped to an **integer** standard (24/25/30/50/60) of the fastest camera. 23.976 and 29.97 footage exports at 24/30. | `app/src/engine.rs` `out_fps` |
| Edit operations | split, assign (paint angle over range), ripple delete, move edges, from_switches, remove angle, undo/redo in the app. Minimum shot 120 ms. | `project.rs`, `app/src/state.rs` |
| MCP server | Verified. Hand-rolled JSON-RPC over stdio, separate `editai-mcp` binary, protocol `2024-11-05`. Tools: `list_projects`, `get_project`, `get_transcript`, `get_frames` (one JPEG grid: rows = moments, columns = cameras, from cached 5 s stills), `set_angle_note`, `get_edit`, `set_edit` (switch points + removes), `auto_cut`, `remove_silences`; prompt `edit_video`. The MCP server never writes `project.json`; it writes `suggestions.json` with a revision number and the app applies it as one undoable step. | `crates/core/src/mcp.rs`, `store.rs` |
| Headless CLI | Verified in source: `EditAI import a.mp4 b.mp4 [--no-transcribe]`, `info`, `export`. Lives in the app binary, so it needs the Mac build. | `app/src/cli.rs` |
| Export | AVAssetExportSession, presets `HighestQuality` / `HEVCHighestQuality`, MP4, sizes source/2160/1080/720. Preview and export share one `AVMutableComposition` built from `Project::plan`. No bitrate control, audio re-encoded to AAC by the preset. | `editainative.m:167-260`, `engine.rs` |
| Proxies | None. Preview plays original files through AVPlayer; stills every 5 s and 20 ms waveform bins are cached per angle. | `store.rs`, `engine.rs` |
| Transcription | whisper.cpp via `whisper-rs` with Metal; used for speech cut points. Optional (`--no-transcribe`). | `app/src/whisper.rs` |
| Mac build | **Not verified here** (Linux cloud container). `cargo test -p editai-core` passes 21/21 on Linux, which also proves the core is portable. Build steps for a Mac are below. | test run |
| Portability | The core and the egui UI are cross-platform Rust. Everything platform-specific is the 13 C functions in `editainative.h`. A Windows/Linux port means reimplementing those (decode audio, stills, composition player, export), the player being the hard part. | `app/native/editainative.h` |

## Contradictions with the discovery note

1. **"EditAI does multicam with a master track" is false today.** It has no audio-only asset, and
   the sync reference is a camera. Adding a master track is a core change of moderate size
   (estimate 2 to 4 days, see the plan), not a configuration.
2. **The edit model is speech-shaped.** Ripple deletes leave gaps that make everything after play
   earlier; in a music video that would knock the picture out of sync with the song. In music mode
   deletes must be disabled and the timeline must equal the master's length.
3. **The sync confidence score is not safe for music.** It reports high confidence on a
   repeated-chorus-only take that has two equally good answers.

## Smaller issues to fix when we take the code

- Millisecond time with no frame snapping; integer output fps (23.976 to 24).
- `sync::MAX_SECS = 900` caps analysis at 15 minutes per file; fine for songs, but long continuous
  takes of several song passes need windowed search.
- Export via presets gives no control of bitrate or audio codec; a mastered track should be able to
  go out as PCM/ALAC in a MOV, not only AAC.
- `ea_probe` uses `nominalFrameRate` and the first video track only; VFR phone footage needs testing.
- The `.dmg` in the repository should not be carried into our tree.

## How to build and smoke-test on Ben's Mac

```bash
xcode-select --install; brew install cmake            # Rust via https://rustup.rs
git clone https://github.com/MarshallNickolauson/EditAI && cd EditAI
git checkout 73f4b767c5b7d00fb8f86f74af256916837737af
cargo test -p editai-core                             # expect 21 passed
cargo run -p editai -- import --no-transcribe take1.mov take2.mov take3.mov
cargo run -p editai -- info                           # offsets + scores per camera
cargo run -p editai -- export                         # MP4 into ~/Movies/EditAI
./scripts/bundle.sh --install && open ~/Applications/EditAI.app
```

For the master-track question on real footage today: import the takes only (EditAI cannot take
the WAV), then compare the camera-to-camera offsets EditAI reports with the angle offsets in the old
Final Cut multicam clip.
