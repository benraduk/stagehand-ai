> Upstream README of EditAI at 73f4b767c5b7, kept for reference. Paths and commands describe EditAI, not Stagehand.

<p align="center">
  <img src="../../app/icons/icon-1024.png" alt="EditAI" width="128">
</p>

<h1 align="center">EditAI</h1>

<p align="center">
  <b>A native multi-camera video editor that Claude can drive: line your camera angles up by sound, let AI cut between them, fix it by hand.</b><br>
  Automatic sync across ISO recordings, a real timeline with one lane per camera, a built-in MCP server so Claude<br>
  can read the show, look at every camera and cut it, and hardware-encoded export, in one native Rust app.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/core-Rust-b7410e?style=flat-square&logo=rust">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-native-f2711c?style=flat-square">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-3a3a3a?style=flat-square">
  <img alt="Version 0.1.0" src="https://img.shields.io/badge/version-0.1.0-5b6ee1?style=flat-square">
  <img alt="Status: early alpha" src="https://img.shields.io/badge/status-early%20alpha-d69e2e?style=flat-square">
  <img alt="On-device" src="https://img.shields.io/badge/processing-on--device-2f9a72?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/MarshallNickolauson/EditAI/raw/main/EditAI_0.1.0.dmg"><b>Download for macOS</b></a> ·
  <a href="https://editai.mdnlabs.dev">Website</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#what-it-does">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="#connect-claude">Connect Claude</a> ·
  <a href="#using-it">Using it</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#how-it-is-built">How it is built</a> ·
  <a href="#development">Development</a> ·
  <a href="#license">License</a>
</p>

<br>

> A sibling of [ScreenCraft](https://github.com/MarshallNickolauson/ScreenCraft) and [OpenClip](https://github.com/MarshallNickolauson/OpenClip):
> the same Rust-first, no-ffmpeg, everything-on-your-Mac approach, aimed at a different job: several cameras
> in, one finished video out.

## Screenshots

The editor with a three-camera project that Claude has already cut: the cameras on the left, the preview in the
middle, and the timeline with an edit lane on top of one lane per camera.

![The editor](screenshots/editor.jpg)

The Sync tab: every camera's offset on the shared timeline and how strong the sound match was, with nudge buttons.

![Sync](screenshots/sync.jpg)

Export, mixed from every camera with the microphone you choose:

![Export](screenshots/export.jpg)

The home screen: drop the camera files, pick a transcription model, reopen a project.

![Home](screenshots/home.jpg)

## What it does

Drop in one video per camera of the same recording: a podcast, an interview, a service. EditAI listens to each
file, lines them all up on one timeline, and lets Claude (or its own auto-cutter) decide which camera is on screen
at every moment. You can step in and change anything, any time.

**Import and sync**
- MP4 / MOV (H.264 or HEVC), as many cameras as you have. Add more to an open project later.
- **Synced by sound.** Each camera is matched to the others with GCC-PHAT cross-correlation, which tolerates
  different microphones, gains and room tone, and finds offsets to a fraction of a millisecond (up to 10 minutes apart).
  Every camera shows its offset and how strong the match was; nudge by a frame or 100 ms, or re-sync.
- A waveform and a filmstrip of stills are built for every camera in the background.
- **Transcript on your Mac** with [whisper.cpp](https://github.com/ggml-org/whisper.cpp) on the GPU (Metal):
  Fast (base.en), Balanced (small.en) or Best (large-v3-turbo). Reuses models downloaded by ScreenCraft or OpenClip.

**Cutting with Claude**
- **A local MCP server.** `get_project`, `get_transcript` (numbered sentences with pause markers), `get_frames`
  (one picture: a row per moment, a column per camera), `set_angle_note`, `get_edit`, `set_edit` (switch points and
  ranges to remove), `auto_cut` and `remove_silences`.
- The result lands in the timeline live, as one undoable step, and you carry on editing by hand.
- **No Claude?** Auto-cut rotates cameras on sentence starts with your shortest and longest shot, and Remove silences
  ripple-deletes pauses while leaving air around speech.

**Editing by hand**
- **Timeline:** an edit lane (one block per shot, hatched where footage was removed) over one lane per camera with
  filmstrip and waveform. Drag across a camera to use it for a stretch, drag a shot's edge to trim (it snaps to
  sentence starts and other cuts), split, ripple delete, zoom, scrub.
- **Cut live:** press 1 to 9 to cut to a camera at the playhead, paused or playing.
- **Sound:** use any camera's microphone for the whole edit.
- Unlimited undo and redo, and the project saves itself after every change.

**Export**
- 4K, 1080p, 720p or the camera's own size; H.264 or HEVC with AAC; at the fastest camera's frame rate.
- The preview and the export are built from the same composition, so what you watch is what you get.
- Encoding goes through AVFoundation / VideoToolbox. No ffmpeg, no openh264.

## Install

Open the disk image, drag **EditAI** to Applications, and on first launch right-click it and choose **Open**
(it is ad-hoc signed, not notarised). Or in one line:

```bash
curl -fsSL https://editai.mdnlabs.dev/install.sh | bash
```

Build it yourself:

```bash
git clone https://github.com/MarshallNickolauson/EditAI && cd EditAI
./scripts/bundle.sh --install     # builds a release app and copies it to ~/Applications
open ~/Applications/EditAI.app
```

Needs [Rust](https://rustup.rs) (stable), CMake (`brew install cmake`, for whisper.cpp) and the Xcode command line
tools. `./scripts/bundle.sh` without `--install` leaves the app at `dist/EditAI.app`; `./scripts/dmg.sh` also builds
`EditAI_<version>.dmg`. The app icon is rendered by `scripts/make-icon.swift`.

## Connect Claude

EditAI ships a local MCP server (`EditAI.app/Contents/MacOS/editai-mcp`). Claude launches it over stdio on your Mac,
so there is nothing to deploy and no account or key.

In the app, click **Connect Claude** in the top bar:

- **Claude Desktop:** *Add to Claude Desktop* merges the server into
  `~/Library/Application Support/Claude/claude_desktop_config.json` (a `.bak` is kept). Restart Claude Desktop.
- **Claude Code:** copy the command shown, which looks like
  `claude mcp add editai -- "/Applications/EditAI.app/Contents/MacOS/editai-mcp"`.

Then ask: *“Edit my open EditAI project: cut to whoever is speaking, use the wide for transitions, and remove dead air.”*
(There is also an `edit_video` prompt.)

| Tool | What it does |
| --- | --- |
| `get_project` | The cameras (A, B, C…), where each starts on the timeline, which carries the sound, the length. |
| `get_transcript` | Compact `id m:ss ⏸pause text` lines for a time or sentence range. |
| `get_frames` | One image: a row per moment, a column per camera, so Claude can see who is on each angle. |
| `set_angle_note` | Remember what a camera shows (“wide”, “host close-up”). |
| `get_edit` | The current shots and removed gaps, to build on what you did by hand. |
| `set_edit` | “From here show camera B” switch points, plus ranges to remove. Saved as one undoable step. |
| `auto_cut` | The offline first pass, saved as an edit. |
| `remove_silences` | Ripple-delete pauses, keeping the camera choices. |
| `list_projects` | Projects on this Mac (rarely needed; the open project is the default). |

## Using it

1. Drop your camera files on the home screen (drop more than once if you like), then **Line up N cameras**.
2. The editor opens as soon as the cameras are synced; previews and the transcript finish in the background.
3. Click **Connect Claude** and ask for an edit, or press **Auto-cut**.
4. Refine: paint a camera across a stretch, drag edges, split (S), delete (⌫), cut live with 1–9.
5. **Export** (⌘E). Files go to `~/Movies/EditAI` by default.

Projects live in `~/EditAI Projects/<name>.editai/` (project, transcript, waveforms, stills). Camera files are
referenced, not copied.

### Shortcuts

`Space` play / pause · `1`–`9` cut to camera at the playhead · `S` split · `⌫` delete shot · `↑` `↓` / `K` `J`
previous / next shot · `←` `→` 1 s (⇧ 5 s, ⌥ one frame) · `Home` `End` · `L` loop · `E` `Y` `X` Edit / Sync / Export tabs ·
`⌘Z` / `⇧⌘Z` undo / redo · `⌘E` export · `⌘`-scroll or `⌘+` `⌘-` zoom · `⌘0` fit

## How it is built

| Piece | Where | What it does |
| --- | --- | --- |
| `editai-core` | `crates/core` | Pure Rust: project model and edit operations, GCC-PHAT camera sync, the auto-cut planner, silence finding, transcript sentences, the MCP server. Unit tested. |
| `editai-mcp` | `crates/core/src/bin` | The stdio MCP binary Claude launches. No GUI, no whisper, starts instantly. |
| App | `app` | A native [egui](https://github.com/emilk/egui) app (eframe + wgpu/Metal), no web view: import pipeline, editor, timeline, export. |
| Native media | `app/native` | Thin Objective-C layer: AVFoundation decode, preview player, stills, composition and export. |

Some details worth knowing:

- **One plan.** `Project::plan` turns the edit into video and audio pieces (which file, from where, to where in the
  output), borrowing another camera where the chosen one has no footage. The preview player and the exporter both
  build an `AVMutableComposition` from that same plan.
- **The app owns `project.json`.** Claude only writes `suggestions.json` (and `notes.json`); the app applies a new
  revision as an undoable edit and never loses your changes.
- **Sound as the clock.** Everything (edit, transcript, waveforms) is in timeline time, the shared clock the cameras
  were lined up on. Shifting a camera moves the timeline, and the transcript with it.
- **OS codecs only.** Decoding and encoding go through AVFoundation / VideoToolbox; nothing like openh264 or ffmpeg is
  linked or bundled.

## Development

```bash
cargo test -p editai-core                 # model, sync, auto-cut and MCP tests
cargo run -p editai                       # run the app (debug)
cargo run -p editai -- import a.mp4 b.mp4 # headless: create + sync a project
cargo run -p editai -- export             # headless: export the latest project
cd website && npm install && npm run dev  # the website
```

The website (`website/`) is static HTML built with Vite and deployed to Cloudflare Pages at
<https://editai.mdnlabs.dev>.

## License

[MIT](../../third_party/EditAI-LICENSE). Third-party components are listed in [THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md).
EditAI is independent and not affiliated with Apple, Anthropic or any other product mentioned.
