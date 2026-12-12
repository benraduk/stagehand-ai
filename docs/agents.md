# Agents and AI in Stagehand

Stagehand can be driven by an AI in three ways. All of them leave the final say with you: every
AI edit arrives as an ordinary edit in the open project, which you can undo (⌘Z) and keep
changing by hand.

| Way | Who decides the cut | What leaves your Mac |
|---|---|---|
| **Claude over MCP** | Claude, using the tools below | Whatever your Claude client sends to Claude (tool results are text, plus stills if Claude asks for frames) |
| **Song sections** (Find sections) | Gemini names the song's parts | The song's audio only, with your own key |
| **AI cut** | Gemini plans the whole cut | The song's audio, with your own key, plus text: bars, sections, take names, coverage and your notes. Never footage |

## 1. Claude over MCP

The app bundle ships `stagehand-mcp`, a local MCP server (stdio). Claude starts it on your Mac when
it needs it; there is nothing to deploy or sign in to.

- **Claude Desktop:** in the app, choose *Connect Claude* and then *Add to Claude Desktop*.
- **Claude Code:** `claude mcp add stagehand -- "/Applications/Stagehand.app/Contents/MacOS/stagehand-mcp"`

Keep the project open in Stagehand. Claude's edits are saved as a suggestion that the app picks
up live.

### Tools (16)

| Tool | What it does |
|---|---|
| `list_projects`, `get_project` | Find projects; cameras, length, tempo |
| `create_music_project`, `sync_to_master`, `get_sync_report`, `set_sync` | Song + takes, sync to the song, check it, place a take by hand |
| `get_song` | Tempo, numbered bars, the song's sections, and which bars each take covers |
| `find_sections` | Gemini listens to the song and names its sections (asks only when none are stored) |
| `get_frames` | A grid of stills, one column per camera, to see what each one shows |
| `set_angle_note` | Remember what a camera shows ("wide", "drummer close-up") |
| `set_groups` | Camera groups, usually one per band member |
| `get_edit`, `set_edit` | Read the cut; write it as switches (on `bar` numbers in music projects) |
| `auto_cut` | A first pass on the bar lines, paced by song section |
| `get_transcript`, `remove_silences` | Talk projects only: what is said, and tightening pauses |

### A good music-video session

1. `get_project`, then `get_song` for the bars, sections and coverage.
2. If there are no sections, `find_sections`.
3. `get_frames` at a few moments, then `set_angle_note` for each take.
4. `set_groups` (try `suggest: true`) when there are several takes per player.
5. `auto_cut` for a base, then refine with `set_edit`. In a grouped project, `group` cuts inside
   one group; without it you cut between groups.

Try asking: *"Cut my open Stagehand music video: wide shots for the intro, follow the singer in
the verses, fast cuts between the band in the choruses."*

## 2. Gemini: song sections and the AI cut

Both use **your own Gemini API key** ([get one](https://aistudio.google.com/apikey)). Stagehand
looks for it in this order:

1. `GEMINI_API_KEY` in the environment
2. a `.env` file: the folder you run from, then `~/Stagehand Projects/.env` (see `.env.example`)
3. the key saved in the app's *AI settings* (kept in the macOS Keychain)

`GEMINI_MODEL` picks the model (default `gemini-4-hydrogen`).

- **Song sections:** Gemini hears the song, names its genre, and names the sections the way that
  genre does (verse and chorus, build and drop, breakdown...). The sections are snapped to
  Stagehand's bar lines and stored in `sections.json`. In the app they appear as a band under the
  ruler: drag an edge, or right-click to rename, split or merge. Auto-cut then cuts at every
  section start, faster in high-energy sections and slower in quiet ones.
- **AI cut:** Gemini gets the bars, sections, takes (with coverage and your notes) and camera
  groups as text, plus your optional brief, and returns switches on bar numbers for the main cut
  and each group's own cut. Stagehand checks every switch: a take with no footage at that bar is
  replaced and an unknown name is dropped, so the edit always runs the whole song.

### From the command line

```
stagehand-cli sections [PROJECT] [--again] [--json]   # find or show the song's sections
stagehand-cli ai-cut   [PROJECT] [--brief TEXT]       # plan a cut; it appears in the open app
```

## Privacy

- Footage never leaves your Mac for any of the Gemini features.
- Song audio (never footage) goes to Gemini, with your own key, on both the song sections pass and
  the AI cut pass. The AI cut sends audio by default, together with the text it needs (bars,
  sections, take names, coverage and your notes). See
  [AI cut: audio intelligence](design/ai-cut-audio-intelligence.md).
- No other outside service receives your song or footage. Lyrics are entered by you; there is no
  cloud transcription.
- Keys are never written to the project or to logs. `.env` is git-ignored.
