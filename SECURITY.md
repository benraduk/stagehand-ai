# Security policy

## Reporting a vulnerability

Please **do not** open a public issue for security problems. Report them privately at
<https://github.com/benraduk/stagehand-ai/security/advisories/new>.

Include the version or commit, your OS, and steps to reproduce. Stagehand is an early alpha with a
small team, so fixes are best effort. Only the latest `main` is supported.

## Scope

In scope: the Mac app, `stagehand-cli`, the `stagehand-mcp` server and the build scripts.
Out of scope: third-party components (please report those upstream).

## What Stagehand does on your machine

- It runs locally, with no accounts, telemetry or background network access.
- It makes network requests only when you start one of these: downloading a Whisper model from
  Hugging Face, finding song sections (sends the song's audio to Gemini) or running the AI cut
  (sends text to Gemini). Both Gemini features use your own API key.
- API keys come from the environment, a `.env` file or the macOS Keychain.
- `stagehand-mcp` is started by your MCP client over stdio and opens no network port. What it
  returns (text, and stills when asked for) goes to that client. See [docs/agents.md](docs/agents.md).
- Camera files are referenced and never modified. Projects are not encrypted.
