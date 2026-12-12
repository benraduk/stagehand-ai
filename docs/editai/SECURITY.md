# Security policy

## Reporting a vulnerability

Please **do not** open a public issue for security problems. Use GitHub's private reporting:
<https://github.com/MarshallNickolauson/EditAI/security/advisories/new>

Include the version, your OS, and steps to reproduce. You can expect an acknowledgement within a few
days. EditAI is maintained by one person, so fixes are best-effort.

## Scope

In scope: the desktop app, the MCP server, the installers, and the website source in this repository.
Out of scope: third-party components (report those upstream), and social-engineering or physical attacks.

## What the app does and does not do

- Runs locally; no accounts, telemetry or background network access.
- The only network request is the optional download of a Whisper model from Hugging Face, started by you.
- `editai-mcp` is started by Claude on your Mac over stdio. It reads project folders in `~/EditAI Projects`
  and writes only `suggestions.json` and `notes.json` into them; the app applies those as undoable edits.
- Camera files are referenced, never copied or modified. Projects are not encrypted.
