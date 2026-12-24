# Stagehand AI

A local, AI-directed multicam editor for music videos: sync every performance take to the
mastered song, let an AI director plan the cut from your brief, fix it by hand, render on your Mac.

Status: early alpha, macOS only. Phases 1 to 5 of the [roadmap](#roadmap) are built (sync, cutting,
camera groups, AI cut decisions, transitions). There is no packaged download yet, so you build it
from source. See
[docs/technical-plan.md](docs/technical-plan.md) for the full plan.

## Built on EditAI, with thanks

Stagehand started as a fork of [**EditAI**](https://github.com/MarshallNickolauson/EditAI) by
[Marshall Nickolauson](https://github.com/MarshallNickolauson), a native Rust multi-camera editor
that Claude can drive. We imported EditAI 0.1.0 with its full git history (PR #3), so Marshall's
commits are still in this repository's log.

EditAI gave us the hard parts that make an editor feel real: the native macOS app and timeline with
one lane per camera, GCC-PHAT sync by sound, waveforms and filmstrips, live 1 to 9 camera cutting,
undo and redo, autosave, on-device transcripts with whisper.cpp, AVFoundation preview and export
from one shared composition, and the local MCP server that lets Claude read a project and cut it.
Stagehand would have taken months longer without it. Thank you, Marshall.

EditAI is MIT-licensed. Its copyright and licence notice are kept in
[third_party/EditAI-LICENSE](third_party/EditAI-LICENSE) and credited in [NOTICE](NOTICE). The
upstream README is preserved at [docs/editai/README.md](docs/editai/README.md). If you like what
you see here, go and star [EditAI](https://github.com/MarshallNickolauson/EditAI) too.

## What Stagehand adds

EditAI is built for podcasts and interviews: cameras synced to each other, cuts on sentences, pauses
removed. Stagehand turns it into an editor for music videos, where the mastered song is the clock
and the picture must never drift from it.

| Feature | What it does | PR |
| --- | --- | --- |
| Master-track sync | Every take syncs to the mastered song, not to the other cameras. Reports confidence, clock drift and which stretches of the song each take covers. | #5, #6 |
| Ambiguity handling | A take that matches more than one place (a repeated chorus) is flagged and hidden until you pick its place; never silently placed. Weak but clear matches get a second, windowed check. | #5, #13 |
| Headless CLI | `stagehand-cli` imports, syncs and reports on any OS, so an agent can drive it without the app. | #5 |
| Music-mode editing | No ripple deletes, cuts snap to frames, exact (rational) frame rates, the edit always spans the whole song, and the song is the only sound. | #7, #11 |
| Angle viewer | A live grid of every take playing against the song; click or press 1 to 9 to cut. | #8 |
| Bar-based auto-cut | Beats and bars from the song (`beats.json`), bar lines on the ruler, and a first cut that switches on bar lines. | #9 |
| MCP music editing | Claude reads the song and sets the edit by bar (`get_song`, `set_edit`, `auto_cut`), with no removals allowed. | #10 |
| 720p editing proxies | Picture-only H.264 proxies with a bitrate that follows the picture size, for smooth editing of many 4K takes. Export always uses the originals. | #12 |
| Braiv-palette UI | The app restyled in Braiv colours. | #14 |
| Project save locations | Choose where each project lives, open existing ones, and keep projects on external drives that can go offline. | #15 |
| Camera groups | Nested multicam: group cameras (say, one per band member), cut inside each group and between groups. Inner cuts keep running off screen. Claude tools included (`set_groups`). | #16, #17 |
| Song sections with Gemini | Gemini hears the song (audio only, with your own key) and names its sections in the genre's own words (verse, drop, breakdown...), snapped to bars. CLI `sections` and MCP `find_sections`. | #18 |
| Sections in the editor | Sections shown as a band on the ruler, a key settings screen, and auto-cut that changes pace by section. | #19 |
| Keys in `.env` or Keychain | API keys come from the environment, a git-ignored `.env`, or the macOS Keychain. [What leaves your Mac](docs/agents.md#privacy). | #18, #19 |
| AI cut | Gemini plans a full cut from the song's bars, sections, camera groups and your notes. Text only: no audio, no footage. | #21 |
| Transitions | Dissolve, dip to black or white, and wipes, per cut or as the project default, the same in preview and export. | #24, #25, #26, #29 |
| Tempo and bars | Editable BPM, time signature and bar 1, with a bars and beats view. | #27 |
| Song waveform and trims | The song's waveform in the sections row, and start and end trims that set the export range. | #28 |

## Roadmap

| Phase | Feature | Status |
| --- | --- | --- |
| 1 | Load the takes and the master song, sync to the master | Done |
| 2 | Basic cuts between angles, exported to one video | Done |
| 3 | Camera groups (nested multicam) | Done |
| 4 | Song sections and section-aware auto-cut | Done |
| 4 | **AI cut pass**: an LLM proposes a full cut from the song's sections, camera groups and angle notes; agent docs for Claude and ChatGPT | Done |
| 5 | **Transitions** between cuts: fades, dips and wipes modelled on ffmpeg `xfade`, the same in preview and export | Done |
| 6 | **Text and animated overlays** in the style of [HyperFrames](https://github.com/heygen-com/hyperframes) | Planned |
| 7 | **B-roll** cut-ins above the multicam clip that never move the cameras or break sync with the song | Planned |
| Later | In-app AI chat with your own API keys (bring your own key) | Planned |
| Later | FCPXML export to Final Cut Pro, and other formats | Planned |
| Later | Signed and notarised Mac app | Planned |
| Later | Windows and Linux (cross-platform media layer) | Planned |

## Build (macOS 13+)

Needs [Rust](https://rustup.rs) (stable), CMake (`brew install cmake`) and the Xcode command line tools.

```bash
cargo test -p stagehand-core -p stagehand-cli   # core, sync and CLI tests (also run on Linux)
cargo run -p stagehand                # the app (debug)
cargo run -p stagehand -- --help      # headless commands
./scripts/bundle.sh --install         # release app in ~/Applications/Stagehand.app
```

## Sync a shoot from the command line (any OS)

`stagehand-cli` loads the mastered song and the camera takes, syncs every take to the song and
reports where each one sits. It needs no app and no macOS, so an AI agent can drive it.

```bash
cargo install --path crates/cli
stagehand-cli import --master song.wav cam1/*.MOV cam2/*.MP4   # make a project and sync it
stagehand-cli info                                             # the latest project's sync (add --json)
stagehand-cli set-sync --take C --candidate 2                  # a chorus-only take: pick its place
stagehand-cli set-sync --take D --offset 61250                 # or place a take by hand (ms)
stagehand-cli sync                                             # re-sync; hand-set takes are kept
```

Each take is `synced`, `ambiguous` (it matches more than one place, such as a repeated chorus,
and is hidden until you pick), `failed`, or `manual`. The report also gives clock drift and the
stretches of the song the take really covers. Full numbers go to `sync.json` in the project folder.

- [Agents and AI](docs/agents.md): Claude over MCP, Gemini song sections and the AI cut, keys and privacy
- [Technical plan](docs/technical-plan.md): architecture, sync, music analysis, EDL schema, MCP operations, milestones
- [EditAI audit](docs/research/editai-audit.md): what the editor base really does, at a pinned commit
- [Reuse map](docs/research/reuse-map.md): licences and what we take from each donor repository
- [EditAI upstream README](docs/editai/README.md): what the base app does today
- [Sync spike](spikes/editai-sync/RESULTS.md): EditAI's sync on music takes

## Contributing

Bug reports, ideas and pull requests are welcome: start with [CONTRIBUTING.md](CONTRIBUTING.md) and the
[code of conduct](CODE_OF_CONDUCT.md). Please report security problems [privately](SECURITY.md).
Changes are listed in the [changelog](CHANGELOG.md).

## Licence

[Apache-2.0](LICENSE). Includes MIT-licensed code from [EditAI](https://github.com/MarshallNickolauson/EditAI),
Copyright (c) 2026 Marshall Nickolauson; see [NOTICE](NOTICE) and
[third_party/EditAI-LICENSE](third_party/EditAI-LICENSE). Other bundled components are listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
