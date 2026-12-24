# Contributing to Stagehand AI

Thanks for helping. Stagehand is an early alpha, so for anything larger than a small fix please open
an issue first and check it against the [roadmap](README.md#roadmap).

## Set up

You need [Rust](https://rustup.rs) (stable). The Mac app also needs macOS 13 or later, CMake
(`brew install cmake`) and the Xcode command line tools.

| Part | Where | Builds on |
| --- | --- | --- |
| Project model, sync, auto-cut, MCP server | `crates/core` | any OS |
| Headless command line | `crates/cli` | any OS |
| The app, preview and export | `app` | macOS only |

```bash
cargo test -p stagehand-core -p stagehand-cli --locked   # any OS
cargo run -p stagehand                                   # the app, on a Mac
scripts/ci/export-smoke.sh                               # export check, on a Mac
```

## Rules the code keeps

- The song is the clock. In music projects the edit always spans the whole song, the song is the only
  sound, and nothing may move a take out of sync.
- A take that could sit in more than one place is flagged, never silently placed.
- Footage never leaves the computer through Stagehand's own features. Anything that sends data must be
  started by the user and documented in [docs/agents.md](docs/agents.md).
- Old project files keep loading.

## Pull requests

1. Fork the repository and branch from `main`. Nobody pushes to `main` directly.
2. Keep each pull request to one change, and add tests for core and CLI behaviour.
3. Don't run `cargo fmt` over the whole repository: the code inherited from EditAI isn't
   rustfmt-formatted, and the noise hides your change. Match the code around you.
4. Both CI checks (Linux and macOS) must pass, and review conversations must be resolved.

AI-assisted contributions are welcome. You are responsible for understanding and testing what you submit.

Don't commit footage, music or API keys. If you add a dependency, model or asset, add it to
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

## Licence

Contributions are licensed under [Apache-2.0](LICENSE), as its section 5 describes. There is no CLA.

Please also follow the [code of conduct](CODE_OF_CONDUCT.md), and report security problems
[privately](SECURITY.md).
