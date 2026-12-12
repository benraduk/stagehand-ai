# Stagehand AI

A local, AI-directed multicam editor for music videos: sync every performance take to the
mastered song, let an AI director plan the cut from your brief, fix it by hand, render on your Mac.

Status: Phase 1 (load takes + master track, sync to the master). In the app, drop the mastered song together with the camera files; the Sync tab shows each take against the song. The code starts from
[EditAI](https://github.com/MarshallNickolauson/EditAI) 0.1.0; see
[docs/technical-plan.md](docs/technical-plan.md) for where it is going.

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

## Licence

[Apache-2.0](LICENSE). Includes MIT-licensed code from EditAI; see [NOTICE](NOTICE).
