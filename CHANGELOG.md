# Changelog

Notable changes to Stagehand AI. Changes made before the fork are in the
[EditAI changelog](docs/editai/CHANGELOG.md).

## Unreleased

The first Stagehand release, built on EditAI 0.1.0.

- Sync every take to the mastered song, with confidence, drift and coverage; ambiguous takes are flagged.
- Music-mode editing: cuts on frames, no ripple deletes, and the song as the only sound.
- Live angle viewer, and an auto-cut on bar lines that follows the song's sections.
- Camera groups: cut inside each group and between groups.
- Editable tempo and time signature, and a bars and beats view.
- Song sections and an AI cut with Gemini, using your own API key.
- Transitions per cut or for the whole project, in preview and export.
- Song waveform, and start and end trims that set the export range.
- 720p editing proxies; exports always use the original files.
- Projects can live on any drive, including external ones.
- `stagehand-cli` for any OS, and the `stagehand-mcp` server for Claude.
