# Stagehand AI

A local, AI-directed multicam editor for music videos: sync every performance take to the
mastered song, let an AI director plan the cut from your brief, fix it by hand, render on your Mac.

Status: Phase 1 (load takes + master track, sync to the master). The code starts from
[EditAI](https://github.com/MarshallNickolauson/EditAI) 0.1.0; see
[docs/technical-plan.md](docs/technical-plan.md) for where it is going.

## Build (macOS 13+)

Needs [Rust](https://rustup.rs) (stable), CMake (`brew install cmake`) and the Xcode command line tools.

```bash
cargo test -p stagehand-core          # core model and sync tests (also run on Linux)
cargo run -p stagehand                # the app (debug)
cargo run -p stagehand -- --help      # headless commands
./scripts/bundle.sh --install         # release app in ~/Applications/Stagehand.app
```

- [Technical plan](docs/technical-plan.md): architecture, sync, music analysis, EDL schema, MCP operations, milestones
- [EditAI audit](docs/research/editai-audit.md): what the editor base really does, at a pinned commit
- [Reuse map](docs/research/reuse-map.md): licences and what we take from each donor repository
- [EditAI upstream README](docs/editai/README.md): what the base app does today
- [Sync spike](spikes/editai-sync/RESULTS.md): EditAI's sync on music takes

## Licence

[Apache-2.0](LICENSE). Includes MIT-licensed code from EditAI; see [NOTICE](NOTICE).
