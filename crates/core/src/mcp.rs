//! A tiny MCP server over stdio.
//!
//! Claude launches `stagehand-mcp` itself (Claude Desktop / Claude Code), so there is nothing to host
//! or deploy. The tools are shaped so a whole episode costs few tokens: the transcript is sentences
//! with ids, cameras are letters, an edit is a short list of "switch to camera X here" points, and
//! stills of every camera come back as one picture.

use crate::autocut;
use crate::master_project;
use crate::probe;
use crate::project::{letter, new_id, Pick, Project};
use crate::store;
use crate::transcript::{fmt_ts, join, sentences, Sentence, Word};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// JSON schema of a transition in `set_edit` (used for a switch's and the default).
fn transition_schema() -> Value {
    serde_json::json!({"type":"object","description":"Music projects: a transition centred on the cut (the song and the cut time never move). Short handles shrink it; with no footage either side it stays a hard cut.","properties":{
            "kind":{"type":"string","enum":["cut","fade","fadeblack","fadewhite","wipeleft","wiperight"],"description":"fade = cross dissolve, fadeblack/fadewhite = dip to black/white, wipes; cut = hard cut."},
            "frames":{"type":"integer","description":"Length in output frames (default 8; 4, 8, 12 or 24 are typical)."},
            "ms":{"type":"number","description":"Length in ms (alternative to frames)."}
        }})
}

const INSTRUCTIONS: &str = "Stagehand is a multi-camera video editor. The user has dropped several camera angles of the same \
recording into the app; they are already lined up by audio, so every angle shares one timeline (seconds). You are the director: \
decide which camera is on screen at each moment. Workflow: (1) get_project for the angles (letters A, B, C...) and length; \
(2) get_transcript to read what is said, in sentence ids; (3) get_frames at a few moments to see what each camera shows, and \
set_angle_note to remember it (e.g. \"wide\", \"host close-up\"); (4) set_edit with switch points: cut to whoever is speaking when they start, \
use the wide for openings, transitions and reactions, keep shots at least ~2 seconds and cut on sentence starts so it feels natural; \
use `remove` for dead air, false starts and retakes. For a fast first pass call auto_cut, and remove_silences to tighten pauses. \
The edit appears live in the app and the user can undo it and keep editing by hand. Do not paste transcript text back; confirm briefly. \
Music videos: a project can have a master track (the mastered song). Then the song is the clock and the only sound, and every \
camera take is synced to it. Use create_music_project with the song and the camera files, then get_sync_report. A take marked \
ambiguous matches more than one place in the song (usually a repeated chorus) and is hidden until someone picks: ask the user, or \
pick with set_sync if the take's file name or notes make it clear. A failed take has no usable match; set_sync with offset_s \
places it by hand. Re-run sync_to_master after adding files; takes set by hand are kept. Cutting a music video: the edit always \
runs the whole song and nothing is ever removed (no `remove`, no remove_silences); you only choose which take is on screen. Call \
get_song for the tempo and the numbered bars, and which bars each take covers. Cut on bar lines (switch with `bar`), usually every \
1-4 bars, faster in choruses and slower in verses; get_frames shows what each take looks like. auto_cut gives a first pass on the \
bar lines (`bars` per shot) to refine with set_edit. Cuts land on frame boundaries of the output. \
Transitions (music projects): most cuts should stay hard cuts; give a switch a `transition` (fade, fadeblack, fadewhite, wipeleft, \
wiperight; `frames`, default 8) only where it helps, such as a section change, and get_edit shows what will be drawn. \
Camera groups (nested multicam): set_groups bundles takes, usually one group per band member (suggest: true guesses them from \
file names). Each group has its own cut over the whole song that keeps running while the group is off screen; the main cut \
switches between groups and loose takes. set_edit and auto_cut with `group` cut inside one group; without it they cut the main \
edit, where `angle` may name a group. get_edit shows both levels. \
Song sections: find_sections has Gemini listen to the song (with the user's own key) and name its sections the way the song's \
genre does (verse, chorus, build, drop, breakdown...), snapped to bars. get_song lists stored sections; use them to plan the cut, \
e.g. hold shots longer in verses and cut faster in choruses and drops. Only call find_sections when get_song shows none or the \
user asks, since it costs the user an API call.";

fn tools() -> Value {
    json!([
      {
        "name": "list_projects",
        "description": "List Stagehand projects (id, title, cameras, length). Usually unnecessary: tools default to the project open in the app.",
        "inputSchema": {"type":"object","properties":{}}
      },
      {
        "name": "get_project",
        "description": "Start here. The cameras (letter, name, resolution, where each starts on the shared timeline, what it shows), which one carries the sound, the length, how many shots the current edit has, and whether the transcript is ready.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string","description":"Project id or title fragment. Default: the project open in the app."}}}
      },
      {
        "name": "create_music_project",
        "description": "Make a music-video project from the mastered song and the camera takes (file paths on this computer), then sync every take to the song unless sync is false. Returns the sync report.",
        "inputSchema": {"type":"object","required":["master","takes"],"properties":{
          "master":{"type":"string","description":"Path to the mastered song (wav, aiff, flac, mp3, m4a)."},
          "takes":{"type":"array","items":{"type":"string"},"description":"Paths to the camera files (mov, mp4)."},
          "sync":{"type":"boolean","description":"Sync now (default true)."}
        }}
      },
      {
        "name": "sync_to_master",
        "description": "Sync every take of a music project to its master track again (takes set by hand are kept). Returns the sync report.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string","description":"Project id, folder or title fragment. Default: the project open in the app."}}}
      },
      {
        "name": "get_sync_report",
        "description": "Where each take sits on the song: status (synced, ambiguous, failed, manual, unsynced), start time, clock drift, how much of the song it really covers, and the candidate places for ambiguous takes.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string","description":"Project id, folder or title fragment. Default: the project open in the app."}}}
      },
      {
        "name": "set_sync",
        "description": "Place one take on the song by hand: pick one of its candidates (1 = best, as get_sync_report lists them) or give where its first frame sits on the song in seconds (negative if it started before the song).",
        "inputSchema": {"type":"object","required":["angle"],"properties":{
          "project":{"type":"string"},
          "angle":{"type":"string","description":"Take letter (A, B...), name, or number."},
          "candidate":{"type":"integer","minimum":1},
          "offset_s":{"type":"number"}
        }}
      },
      {
        "name": "get_song",
        "description": "Music projects: the song's tempo (BPM), its bars numbered from 1 with the time each starts, and which bars each take covers. Use bar numbers in set_edit.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string"}}}
      },
      {
        "name": "get_transcript",
        "description": "The transcript, one line per sentence: `id m:ss text`. A `⏸1.2s` marks a pause before the sentence (often a change of speaker). Ask for a time range; a whole episode is long.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "from_s":{"type":"number","description":"Start, seconds on the timeline."},
          "to_s":{"type":"number","description":"End, seconds on the timeline."},
          "from":{"type":"integer","description":"First sentence id (alternative to from_s)."},
          "to":{"type":"integer","description":"Last sentence id (alternative to to_s)."}
        }}
      },
      {
        "name": "get_frames",
        "description": "One picture: a row per moment, a column per camera (left to right = A, B, C...), so you can see who and what each camera shows. Stills are sampled every 5 seconds, so each is the nearest one. Give `times_s`, or `from_s`+`to_s` for evenly spaced moments. At most 8 rows.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "times_s":{"type":"array","items":{"type":"number"},"description":"Moments to look at, seconds on the timeline."},
          "from_s":{"type":"number"},"to_s":{"type":"number"},
          "count":{"type":"integer","description":"Rows when using from_s/to_s (default 4, max 8)."}
        }}
      },
      {
        "name": "set_angle_note",
        "description": "Remember what a camera shows (\"wide shot of both hosts\", \"close-up of Sam\"). The note is shown in get_project and in the app.",
        "inputSchema": {"type":"object","required":["angle","note"],"properties":{"project":{"type":"string"},"angle":{"type":"string","description":"Letter (A, B...) or name."},"note":{"type":"string"}}}
      },
      {
        "name": "get_edit",
        "description": "The current edit as shots: `n  start-end  camera`, plus removed gaps. With camera groups, also the main cut and each group's own cut. Use before revising so you build on what the user did by hand.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string"}}}
      },
      {
        "name": "set_edit",
        "description": "Replace the camera choices for the whole timeline. `switches` are points where the picture changes to a camera and stays until the next point (the first should be at 0). `remove` ripple-deletes ranges (dead air, retakes; not allowed in music projects, where the edit is always the whole song). Gaps the user already cut stay cut unless `reset` is true. Music projects: a switch's `transition` is the transition into it (centred on the cut; the song and the cut time never move), and `default_transition` applies to every cut without one; a transition already on a cut that survives at the same time is kept. The result appears live in the app as one undoable step.",
        "inputSchema": {"type":"object","required":["switches"],"properties":{
          "project":{"type":"string"},
          "switches":{"type":"array","items":{"type":"object","required":["angle"],"properties":{
            "at_s":{"type":"number","description":"Seconds on the timeline."},
            "sentence":{"type":"integer","description":"Sentence id to cut at its start (alternative to at_s)."},
            "bar":{"type":"integer","description":"Music projects: bar number (from get_song) to cut at its first beat (alternative to at_s)."},
            "angle":{"type":"string","description":"Letter (A, B...) or name. With camera groups: also a group name on the main cut."},
            "transition":transition_schema()
          }}},
          "default_transition":transition_schema(),
          "group":{"type":"string","description":"Camera groups: cut inside this group (its own cut over the whole song) instead of the main cut."},
          "remove":{"type":"array","items":{"type":"object","properties":{
            "from_s":{"type":"number"},"to_s":{"type":"number"},
            "from_sentence":{"type":"integer"},"to_sentence":{"type":"integer"}
          }}},
          "reset":{"type":"boolean","description":"Forget gaps the user already cut (default false)."},
          "note":{"type":"string","description":"One line on what you did, shown in the app."}
        }}
      },
      {
        "name": "auto_cut",
        "description": "Offline first pass: rotate through the cameras, cutting on sentence starts with shots between min_s and max_s. In music projects it cuts on bar lines instead, every `bars` bars, picking the take that covers each stretch best; when the song has sections (get_song), every section starts on a cut and the pace follows it (half `bars` in high-energy sections such as choruses and drops, double in quiet ones such as intros and verses). Good as a base to refine with set_edit.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "bars":{"type":"integer","description":"Music projects: bars per shot (default 2)."},
          "group":{"type":"string","description":"Camera groups: cut inside this group instead of the main cut."},
          "min_s":{"type":"number","description":"Shortest shot (default 3.5)."},
          "max_s":{"type":"number","description":"Longest shot (default 9)."},
          "angles":{"type":"array","items":{"type":"string"},"description":"Cameras to use (default all)."}
        }}
      },
      {
        "name": "find_sections",
        "description": "Music projects: send the song's audio (only the song, with the user's own Gemini key) to Gemini, which names its sections the way the genre does (intro, verse, chorus, drop, breakdown...), snapped to bars. Stored in the project; get_song lists them afterwards. Takes up to a minute. `again: true` replaces stored sections.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "again":{"type":"boolean","description":"Ask again even if sections are stored."}
        }}
      },
      {
        "name": "set_groups",
        "description": "Music projects: group takes, e.g. one group per band member. A take is in one group at most. The picture does not change; afterwards the main cut switches between groups and loose takes, and each group has its own cut. `suggest: true` groups takes by the person named in their file names. An empty `groups` list removes all groups.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "groups":{"type":"array","items":{"type":"object","required":["name","takes"],"properties":{
            "name":{"type":"string"},
            "takes":{"type":"array","items":{"type":"string"},"description":"Take letters or names."}
          }}},
          "suggest":{"type":"boolean","description":"Group by the names in the file names instead of `groups`."}
        }}
      },
      {
        "name": "remove_silences",
        "description": "Ripple-delete pauses longer than min_ms from the current edit, keeping a little air around speech. Keeps your camera choices. Not for music projects.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string"},"min_ms":{"type":"integer","description":"Shortest pause to remove (default 700)."}}}
      }
    ])
}

fn prompts() -> Value {
    json!([{
      "name": "edit_video",
      "description": "Cut the open Stagehand project between its cameras (or a music video between its takes, on the beat).",
      "arguments": [
        {"name":"style","description":"e.g. fast and punchy, calm interview, podcast, slow and moody","required":false}
      ]
    }])
}

fn text_result(t: impl Into<String>) -> Value {
    json!({"content":[{"type":"text","text": t.into()}]})
}
fn error_result(t: impl Into<String>) -> Value {
    json!({"content":[{"type":"text","text": t.into()}], "isError": true})
}

struct Loaded {
    dir: PathBuf,
    p: Project,
}

fn load(args: &Value) -> Result<Loaded, String> {
    let dir = store::resolve(args.get("project").and_then(Value::as_str))?;
    let p = store::load_project(&dir)?;
    if p.angles.is_empty() {
        return Err("This project has no cameras yet.".into());
    }
    Ok(Loaded { dir, p })
}

struct Talk {
    words: Vec<Word>,
    sents: Vec<Sentence>,
}

fn talk(l: &Loaded) -> Result<Talk, String> {
    if !l.p.transcribed {
        return Err(format!("\"{}\" is still being transcribed in Stagehand. Try again in a minute, or use auto_cut / times without the transcript.", l.p.title));
    }
    let t = store::load_transcript(&l.dir)?;
    let sents = sentences(&t.words);
    if sents.is_empty() {
        return Err("The transcript is empty (no speech found).".into());
    }
    Ok(Talk { words: t.words, sents })
}

/// `m:ss.d`
fn ts(ms: u64) -> String {
    format!("{}.{}", fmt_ts(ms), (ms % 1000) / 100)
}

/// Letter, name, or 1-based number to an angle index.
/// A camera group by name or number (1-based).
fn group_ref(p: &Project, v: &str) -> Result<usize, String> {
    let q = v.trim().to_lowercase();
    if let Some(g) = p.groups.iter().position(|g| g.name.to_lowercase() == q) {
        return Ok(g);
    }
    if let Ok(n) = q.parse::<usize>() {
        if n >= 1 && n <= p.groups.len() {
            return Ok(n - 1);
        }
    }
    let list: Vec<&str> = p.groups.iter().map(|g| g.name.as_str()).collect();
    Err(if list.is_empty() { "This project has no camera groups (set_groups makes them).".to_string() } else { format!("Unknown group \"{v}\". Groups: {}", list.join(", ")) })
}

/// A main-cut choice: a group name, or a take (which stands for its group when it is in one).
fn pick_ref(p: &Project, v: &str) -> Result<(Pick, Option<usize>), String> {
    if let Some(g) = p.groups.iter().position(|g| g.name.eq_ignore_ascii_case(v.trim())) {
        return Ok((Pick::Group(g), None));
    }
    let a = angle_ref(p, v)?;
    Ok((p.pick_of(a), Some(a)))
}

fn pick_name(p: &Project, k: Pick) -> String {
    match k {
        Pick::Angle(a) => letter(a),
        Pick::Group(g) => p.groups.get(g).map_or("?".into(), |g| format!("[{}]", g.name)),
    }
}

fn takes_text(_p: &Project, m: &[usize]) -> String {
    m.iter().map(|&a| letter(a)).collect::<Vec<_>>().join(" ")
}

fn angle_ref(p: &Project, v: &str) -> Result<usize, String> {
    let q = v.trim();
    let ql = q.to_lowercase();
    if let Some(i) = (0..p.angles.len()).find(|&i| letter(i).eq_ignore_ascii_case(q)) {
        return Ok(i);
    }
    if let Some(i) = p.angles.iter().position(|a| a.name.to_lowercase() == ql) {
        return Ok(i);
    }
    if let Ok(n) = q.parse::<usize>() {
        if n >= 1 && n <= p.angles.len() {
            return Ok(n - 1);
        }
    }
    let list: Vec<String> = (0..p.angles.len()).map(|i| format!("{} ({})", letter(i), p.angles[i].name)).collect();
    Err(format!("Unknown camera \"{v}\". Cameras: {}", list.join(", ")))
}

fn song_beats(l: &Loaded) -> Result<crate::beats::Beats, String> {
    if !l.p.has_master() {
        return Err("This is not a music project (no master track).".into());
    }
    master_project::load_beats(&l.dir).filter(|b| !b.downbeats_ms.is_empty()).ok_or_else(|| "The song's beats are not analysed yet: call sync_to_master first.".into())
}

/// Bar number (from 1) to the time its first beat starts.
fn bar_ms(b: &crate::beats::Beats, n: u64) -> Result<u64, String> {
    if n == 0 {
        return Err("Bars are numbered from 1.".into());
    }
    b.downbeats_ms.get(n as usize - 1).copied().ok_or_else(|| format!("The song has {} bars; there is no bar {n}.", b.downbeats_ms.len()))
}

/// Where `t` sits in the song: "bar 5" on a bar line, "bar 5 beat 3" on a beat, else "in bar 5".
fn bar_pos(b: &crate::beats::Beats, t: u64) -> String {
    const NEAR: u64 = 45;
    let k = b.downbeats_ms.partition_point(|&d| d <= t + NEAR);
    if k == 0 {
        return "before bar 1".into();
    }
    let d = b.downbeats_ms[k - 1];
    if t.abs_diff(d) <= NEAR {
        return format!("bar {k}");
    }
    let next = b.downbeats_ms.get(k).copied().unwrap_or(u64::MAX);
    let beats: Vec<u64> = b.beats_ms.iter().copied().filter(|&x| x >= d.saturating_sub(NEAR) && x < next.saturating_sub(NEAR)).collect();
    match beats.iter().position(|&x| t.abs_diff(x) <= NEAR) {
        Some(i) => format!("bar {k} beat {}", i + 1),
        None => format!("in bar {k}"),
    }
}

fn secs(v: &Value, k: &str) -> Option<u64> {
    v.get(k).and_then(Value::as_f64).map(|s| (s.max(0.0) * 1000.0).round() as u64)
}

fn tool_list_projects() -> Result<Value, String> {
    let all = store::list();
    if all.is_empty() {
        return Ok(text_result("No projects. Open Stagehand and drop your camera files in."));
    }
    let mut s = String::new();
    for p in all {
        if let Some(vol) = &p.offline {
            s.push_str(&format!("{} · \"{}\" · offline: on the drive \"{vol}\", which is not connected\n", p.id, p.title));
            continue;
        }
        s.push_str(&format!("{} · \"{}\" · {} cameras · {} · {} shots{}\n", p.id, p.title, p.angles, fmt_ts(p.duration_ms), p.shots, if p.transcribed { "" } else { " · transcribing" }));
    }
    Ok(text_result(s))
}

fn gaps(p: &Project) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for (cs, ce) in p.union_coverage() {
        let mut at = cs;
        for s in p.segs.iter().filter(|s| s.end_ms > cs && s.start_ms < ce) {
            if s.start_ms > at {
                out.push((at, s.start_ms));
            }
            at = at.max(s.end_ms);
        }
        if at < ce {
            out.push((at, ce));
        }
    }
    out
}

fn tool_project(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let p = &l.p;
    let mut s = format!(
        "\"{}\" · {} cameras · timeline {} · edit {} in {} shots{}\n",
        p.title,
        p.angles.len(),
        fmt_ts(p.timeline_len()),
        fmt_ts(p.out_len()),
        p.segs.len(),
        if p.has_master() {
            ""
        } else if p.transcribed {
            " · transcript ready"
        } else {
            " · transcript still being made"
        }
    );
    if let Some(m) = &p.master {
        let tempo = master_project::load_beats(&l.dir).map(|b| format!(" · {:.0} BPM, {} bars (get_song)", b.bpm, b.downbeats_ms.len())).unwrap_or_default();
        s.push_str(&format!("Master track (the song, the only sound): {} · {}{tempo}\n", m.path, ts(m.duration_ms)));
    }
    for (i, a) in p.angles.iter().enumerate() {
        s.push_str(&format!(
            "{}  {}  {}x{} {:.0}fps  on timeline {}–{}{}{}{}\n",
            letter(i),
            a.name,
            a.width,
            a.height,
            a.fps,
            ts(a.span().0),
            ts(a.span().1),
            if p.has_master() {
                match a.sync_status {
                    crate::project::SyncStatus::Ambiguous => "  · ambiguous: hidden until placed (get_sync_report)",
                    crate::project::SyncStatus::Failed => "  · not synced: hidden",
                    crate::project::SyncStatus::Manual => "  · placed by hand",
                    crate::project::SyncStatus::Unsynced => "  · not synced yet",
                    crate::project::SyncStatus::Confident => "",
                }
            } else if i == p.audio {
                "  · carries the sound"
            } else {
                ""
            },
            if !p.has_master() && a.sync_score > 0.0 && a.sync_score < crate::sync::GOOD_SCORE && !a.sync_manual { "  · sync is uncertain" } else { "" },
            if a.note.is_empty() { String::new() } else { format!("  · {}", a.note) }
        ));
    }
    if p.grouped() {
        let g: Vec<String> = p.groups.iter().map(|g| format!("{} ({})", g.name, takes_text(p, &g.members))).collect();
        s.push_str(&format!("Camera groups: {} (get_edit shows each group's cut)\n", g.join(", ")));
    }
    Ok(text_result(s))
}

fn report_text(dir: &Path, r: &master_project::SyncReport) -> String {
    let hidden = r.takes.iter().filter(|t| !t.status.usable()).count();
    let mut s = format!("Project: {}\n{}", dir.display(), master_project::report_table(r));
    if hidden > 0 {
        s.push_str(&format!("{hidden} take(s) are hidden until placed (ambiguous or failed).\n"));
    }
    s
}

fn tool_create_music(args: &Value) -> Result<Value, String> {
    let master = args.get("master").and_then(Value::as_str).ok_or("give the song's path as master")?;
    let takes: Vec<PathBuf> = args.get("takes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect()).unwrap_or_default();
    let (dir, mut p) = master_project::create(Path::new(master), &takes, &probe::probe_video)?;
    if args.get("sync").and_then(Value::as_bool) == Some(false) {
        return Ok(text_result(format!("Made \"{}\" with {} takes at {}. Not synced yet: call sync_to_master.", p.title, p.angles.len(), dir.display())));
    }
    let r = master_project::sync(&dir, &mut p, &master_project::decode_portable)?;
    Ok(text_result(report_text(&dir, &r)))
}

fn tool_sync_master(args: &Value) -> Result<Value, String> {
    let mut l = load(args)?;
    let r = master_project::sync(&l.dir, &mut l.p, &master_project::decode_portable)?;
    Ok(text_result(report_text(&l.dir, &r)))
}

fn tool_sync_report(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let r = master_project::current_report(&l.dir, &l.p)?;
    Ok(text_result(report_text(&l.dir, &r)))
}

fn tool_set_sync(args: &Value) -> Result<Value, String> {
    let mut l = load(args)?;
    let i = angle_ref(&l.p, args.get("angle").and_then(Value::as_str).unwrap_or(""))?;
    let candidate = match args.get("candidate").and_then(Value::as_u64) {
        Some(0) => return Err("candidates are numbered from 1".into()),
        c => c.map(|c| c as usize - 1),
    };
    let offset = args.get("offset_s").and_then(Value::as_f64).map(|s| (s * 1000.0).round() as i64);
    if offset.is_some() == candidate.is_some() {
        return Err("give either candidate or offset_s".into());
    }
    let off = master_project::set_sync(&l.dir, &mut l.p, i, offset, candidate)?;
    let r = master_project::current_report(&l.dir, &l.p)?;
    store::write_json(&master_project::report_file(&l.dir), &r)?;
    Ok(text_result(format!("{} now starts at {} on the song (set by hand).", letter(i), master_project::clock(off))))
}

fn tool_song(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let b = song_beats(&l)?;
    let p = &l.p;
    let len = p.timeline_len();
    let n = b.downbeats_ms.len();
    let meter = match p.tempo {
        Some(t) => format!("{}/4, set by the user", t.clamped().beats_per_bar),
        None => "4/4 assumed".to_string(),
    };
    let mut s = format!("{:.1} BPM, {} bars ({meter}), song {}", b.bpm, n, ts(len));
    if b.confidence < 0.3 {
        s.push_str(" · the pulse is weak, so bar lines may be off: check with the user before cutting tightly on them");
    }
    s.push_str("\nBars (number start):\n");
    for (i, d) in b.downbeats_ms.iter().enumerate() {
        s.push_str(&format!("{} {}", i + 1, ts(*d)));
        s.push_str(if (i + 1) % 8 == 0 || i + 1 == n { "\n" } else { "  " });
    }
    match crate::sections::load(&l.dir) {
        Some(x) if !x.sections.is_empty() => {
            let g = if x.genre.is_empty() { String::new() } else { format!(" ({})", x.genre) };
            s.push_str(&format!("Sections{g}:\n{}", crate::sections::table(&x)));
        }
        _ => s.push_str("Sections: none yet (find_sections can name them)\n"),
    }
    s.push_str("Takes:\n");
    for (i, a) in p.angles.iter().enumerate() {
        if !p.usable(i) {
            s.push_str(&format!("{}  {}  not placed on the song (hidden)\n", letter(i), a.name));
            continue;
        }
        let (a0, a1) = a.span();
        let first = b.downbeats_ms.partition_point(|&d| d < a0) + 1;
        let last = b.downbeats_ms.partition_point(|&d| d < a1);
        let bars = if first <= last { format!("bars {first}–{last}") } else { "less than a bar".into() };
        s.push_str(&format!("{}  {}  {}–{}  {bars}{}\n", letter(i), a.name, ts(a0), ts(a1.min(len)), if a.note.is_empty() { String::new() } else { format!("  · {}", a.note) }));
    }
    Ok(text_result(s))
}

fn tool_find_sections(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    if l.p.master.is_none() {
        return Err("Song sections need a music project (a song plus takes).".into());
    }
    let again = args.get("again").and_then(Value::as_bool).unwrap_or(false);
    let (x, fresh) = match crate::sections::load(&l.dir) {
        Some(x) if !again && !x.sections.is_empty() => (x, false),
        _ => (crate::sections::find(&l.dir, &l.p)?, true),
    };
    let g = if x.genre.is_empty() { String::new() } else { format!("{} · ", x.genre) };
    let how = if fresh { "found" } else { "already stored (again: true to ask again)" };
    Ok(text_result(format!("{g}{} sections {how}:\n{}", x.sections.len(), crate::sections::table(&x))))
}

fn tool_transcript(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let t = talk(&l)?;
    let n = t.sents.len();
    let (mut i0, mut i1) = (0usize, n - 1);
    if let Some(a) = secs(args, "from_s") {
        i0 = t.sents.iter().position(|s| s.t1 as u64 >= a).unwrap_or(n - 1);
    }
    if let Some(b) = secs(args, "to_s") {
        i1 = t.sents.iter().rposition(|s| s.t0 as u64 <= b).unwrap_or(0);
    }
    if let Some(a) = args.get("from").and_then(Value::as_u64) {
        i0 = (a as usize).min(n - 1);
    }
    if let Some(b) = args.get("to").and_then(Value::as_u64) {
        i1 = (b as usize).min(n - 1);
    }
    if i1 < i0 {
        i1 = i0;
    }
    let cap = 400;
    let mut out = String::new();
    for (k, id) in (i0..=i1).enumerate() {
        if k >= cap {
            out.push_str(&format!("… {} more sentences; call again from {}\n", i1 - id + 1, id));
            break;
        }
        let s = &t.sents[id];
        let gap = if id > 0 { s.t0.saturating_sub(t.sents[id - 1].t1) } else { 0 };
        let pause = if gap >= 600 { format!(" ⏸{:.1}s", gap as f32 / 1000.0) } else { String::new() };
        out.push_str(&format!("{id} {}{pause} {}\n", fmt_ts(s.t0 as u64), join(&t.words[s.w0 as usize..=s.w1 as usize])));
    }
    Ok(text_result(out))
}

fn tool_frames(args: &Value) -> Result<Value, String> {
    use image::{imageops, DynamicImage, Rgb, RgbImage};
    let l = load(args)?;
    let p = &l.p;
    let mut times: Vec<u64> = args.get("times_s").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).map(|s| (s.max(0.0) * 1000.0) as u64).collect()).unwrap_or_default();
    if times.is_empty() {
        let a = secs(args, "from_s").unwrap_or(0);
        let b = secs(args, "to_s").unwrap_or(p.timeline_len());
        let n = args.get("count").and_then(Value::as_u64).unwrap_or(4).clamp(1, 8) as u64;
        times = (0..n).map(|i| if n == 1 { a } else { a + (b.saturating_sub(a)) * i / (n - 1) }).collect();
    }
    times.truncate(8);
    let (cw, ch) = (256u32, 144u32);
    let cols = p.angles.len() as u32;
    let mut img = RgbImage::from_pixel(cw * cols + 2 * (cols - 1), (ch + 2) * times.len() as u32, Rgb([20, 20, 20]));
    let mut missing = 0;
    for (r, &t) in times.iter().enumerate() {
        for (c, a) in p.angles.iter().enumerate() {
            let src = a.src_ms(t).min(a.duration_ms);
            let idx = (src + store::THUMB_STEP_MS / 2) / store::THUMB_STEP_MS;
            let covered = a.covers(t);
            let path = store::thumb_path(&l.dir, &a.id, idx);
            let still = std::fs::read(&path).ok().and_then(|b| image::load_from_memory(&b).ok());
            let Some(still) = still.filter(|_| covered) else {
                missing += covered as u32;
                continue;
            };
            let fit = still.resize(cw, ch, imageops::FilterType::Triangle).to_rgb8();
            let x = c as u32 * (cw + 2) + (cw - fit.width()) / 2;
            let y = r as u32 * (ch + 2) + (ch - fit.height()) / 2;
            imageops::replace(&mut img, &fit, x as i64, y as i64);
        }
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 78).encode_image(&DynamicImage::ImageRgb8(img)).map_err(|e| e.to_string())?;
    let cams: Vec<String> = p.angles.iter().enumerate().map(|(i, a)| format!("{}={}", letter(i), a.name)).collect();
    let rows: Vec<String> = times.iter().map(|&t| ts(t)).collect();
    let mut note = format!("Columns left to right: {}. Rows top to bottom: {}. A black cell means that camera has no footage then.", cams.join(", "), rows.join(", "));
    if missing > 0 {
        note.push_str(" Some stills are not ready yet (the app is still building previews).");
    }
    use base64::Engine;
    Ok(json!({"content":[
        {"type":"text","text": note},
        {"type":"image","data": base64::engine::general_purpose::STANDARD.encode(jpg),"mimeType":"image/jpeg"}
    ]}))
}

fn tool_note(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let i = angle_ref(&l.p, args.get("angle").and_then(Value::as_str).unwrap_or(""))?;
    let note = args.get("note").and_then(Value::as_str).unwrap_or("").trim().to_string();
    // The app owns project.json; notes travel in a side file it merges.
    let mut notes: serde_json::Map<String, Value> = std::fs::read(l.dir.join("notes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    notes.insert(l.p.angles[i].id.clone(), Value::String(note.clone()));
    store::write_json(&l.dir.join("notes.json"), &notes)?;
    Ok(text_result(format!("Noted: {} = {}", letter(i), note)))
}

fn tool_get_edit(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let p = &l.p;
    let beats = if p.has_master() { master_project::load_beats(&l.dir) } else { None };
    let mut s = format!("{} shots, {} long\n", p.segs.len(), fmt_ts(p.out_len()));
    for (n, g) in p.segs.iter().enumerate() {
        if n >= 300 {
            s.push_str(&format!("… {} more shots\n", p.segs.len() - n));
            break;
        }
        let at = beats.as_ref().map(|b| format!("  ({})", bar_pos(b, g.start_ms))).unwrap_or_default();
        s.push_str(&format!("{n}  {}–{}  {}{at}\n", ts(g.start_ms), ts(g.end_ms), letter(g.angle)));
    }
    if p.grouped() {
        s.push_str("\nCamera groups:\n");
        for (g, gr) in p.groups.iter().enumerate() {
            s.push_str(&format!("{}. {}: takes {}\n", g + 1, gr.name, takes_text(p, &gr.members)));
        }
        s.push_str("Main cut:\n");
        for t in &p.top {
            let at = beats.as_ref().map(|b| format!("  ({})", bar_pos(b, t.start_ms))).unwrap_or_default();
            s.push_str(&format!("  {}–{}  {}{at}\n", ts(t.start_ms), ts(t.end_ms), pick_name(p, t.pick)));
        }
        for gr in &p.groups {
            s.push_str(&format!("{}'s own cut (keeps running off screen):\n", gr.name));
            for x in &gr.segs {
                s.push_str(&format!("  {}–{}  {}\n", ts(x.start_ms), ts(x.end_ms), letter(x.angle)));
            }
        }
    }
    if let Some(t) = p.export_trim() {
        s.push_str(&format!("\nExport trim: {}–{} (the user's start and end; the edit and the song do not move)\n", ts(t.in_ms), ts(t.out_ms)));
    }
    let tr = crate::transitions::summary(p);
    if !tr.is_empty() {
        s.push_str("\nTransitions (into the shot starting then; (own) is set on that cut, the rest follow the default; other cuts are hard cuts):\n");
        for l in tr {
            s.push_str(&format!("  {l}\n"));
        }
    }
    let gp = gaps(p);
    if !gp.is_empty() {
        s.push_str("removed: ");
        s.push_str(&gp.iter().take(60).map(|(a, b)| format!("{}–{}", ts(*a), ts(*b))).collect::<Vec<_>>().join(", "));
        s.push('\n');
    }
    Ok(text_result(s))
}

/// `{"kind": "fade", "frames": 8}` or `{"kind": "fade", "ms": 320}`: a kind (default fade) and a
/// length (default 8 frames). `"kind": "cut"` means a hard cut.
fn transition_style(v: &Value, fps: crate::timebase::Fps) -> Result<crate::transitions::TransitionStyle, String> {
    use crate::transitions::{frames_to_ms, TransitionKind, TransitionStyle, DEFAULT_FRAMES};
    let names = || TransitionKind::ALL.iter().map(|k| k.name()).collect::<Vec<_>>().join(", ");
    let kind = match v.get("kind").and_then(Value::as_str) {
        Some(k) => TransitionKind::parse(k).ok_or_else(|| format!("Unknown transition \"{k}\" (use {}).", names()))?,
        None if v.is_string() => TransitionKind::parse(v.as_str().unwrap_or("")).ok_or_else(|| format!("Unknown transition (use {}).", names()))?,
        None => TransitionKind::Fade,
    };
    let dur_ms = match (v.get("frames").and_then(Value::as_f64), v.get("ms").and_then(Value::as_f64)) {
        (Some(f), _) => frames_to_ms(fps, f.round().clamp(0.0, 120.0) as u64),
        (None, Some(ms)) => ms.round().clamp(0.0, 5_000.0) as u64,
        _ => frames_to_ms(fps, DEFAULT_FRAMES),
    };
    Ok(TransitionStyle { kind, dur_ms: if kind == TransitionKind::Cut { 0 } else { dur_ms } })
}

/// Write `p.segs` as the next suggestion for the app to apply.
fn publish(l: &Loaded, p: &Project, note: &str) -> Result<String, String> {
    let prev = store::load_suggestion(&l.dir);
    let rev = prev.rev.max(l.p.applied_rev) + 1;
    let (groups, top, transitions) = if p.has_master() { (Some(p.groups.clone()), p.top.clone(), Some(p.transitions.clone())) } else { (None, Vec::new(), None) };
    let default_transition = p.default_transition;
    store::save_suggestion(&l.dir, &store::Suggestion { rev, segs: p.segs.clone(), note: note.to_string(), groups, top, transitions, default_transition })?;
    Ok(format!("Saved: {} shots, {} long (was {}). It appears in Stagehand now; the user can undo with ⌘Z.", p.segs.len(), fmt_ts(p.out_len()), fmt_ts(l.p.out_len())))
}

fn tool_set_edit(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let need_talk = |v: &Value| v.get("sentence").is_some() || v.get("from_sentence").is_some() || v.get("to_sentence").is_some();
    let sw_in = args.get("switches").and_then(Value::as_array).ok_or("switches is required")?;
    let rm_in: Vec<Value> = args.get("remove").and_then(Value::as_array).cloned().unwrap_or_default();
    let music = l.p.has_master();
    if music && !rm_in.is_empty() {
        return Err("Music projects never remove time: the edit always runs the whole song. Only choose which take is on screen.".into());
    }
    let tk = if sw_in.iter().chain(rm_in.iter()).any(need_talk) { Some(talk(&l)?) } else { None };
    let bt = if sw_in.iter().any(|v| v.get("bar").is_some()) { Some(song_beats(&l)?) } else { None };
    let sent_t0 = |id: u64| -> Result<u64, String> {
        tk.as_ref().and_then(|t| t.sents.get(id as usize)).map(|s| s.t0 as u64).ok_or_else(|| format!("No sentence {id}."))
    };
    let sent_t1 = |id: u64| -> Result<u64, String> {
        tk.as_ref().and_then(|t| t.sents.get(id as usize)).map(|s| s.t1 as u64).ok_or_else(|| format!("No sentence {id}."))
    };
    let in_group = match args.get("group").and_then(Value::as_str) {
        Some(g) if music => Some(group_ref(&l.p, g)?),
        Some(_) => return Err("Camera groups are for music projects.".into()),
        None => None,
    };
    let mut switches = Vec::new();
    let mut wanted: Vec<(u64, crate::transitions::TransitionStyle)> = Vec::new();
    let default_tr = match args.get("default_transition") {
        Some(_) if !music => return Err("Transitions are for music projects.".into()),
        Some(v) => Some(transition_style(v, crate::timebase::project_fps(&l.p))?),
        None => None,
    };
    let mut picks: Vec<(u64, Pick, Option<usize>)> = Vec::new();
    let grouped = l.p.grouped() && in_group.is_none();
    for s in sw_in {
        let name = s.get("angle").and_then(Value::as_str).unwrap_or("");
        let (pk, a) = if grouped { pick_ref(&l.p, name)? } else { (Pick::Angle(0), Some(angle_ref(&l.p, name)?)) };
        let a_or_group = a;
        let a = a.unwrap_or(usize::MAX);
        if let Some(g) = in_group {
            if !l.p.groups[g].members.contains(&a) {
                return Err(format!("Take {} is not in {} (its takes: {}).", letter(a), l.p.groups[g].name, takes_text(&l.p, &l.p.groups[g].members)));
            }
        }
        if music && a_or_group.is_some() && !l.p.usable(a) {
            return Err(format!("Take {} is not placed on the song yet (ambiguous or failed sync): place it with set_sync first.", letter(a)));
        }
        let t = match (secs(s, "at_s"), s.get("sentence").and_then(Value::as_u64), s.get("bar").and_then(Value::as_u64)) {
            (Some(t), _, _) => t,
            (None, Some(id), _) => sent_t0(id)?,
            (None, None, Some(n)) => bar_ms(bt.as_ref().ok_or("no beats")?, n)?,
            _ => return Err(if music { "Each switch needs at_s or bar." } else { "Each switch needs at_s or sentence." }.into()),
        };
        if let Some(v) = s.get("transition") {
            if !music {
                return Err("Transitions are for music projects.".into());
            }
            wanted.push((t, transition_style(v, crate::timebase::project_fps(&l.p))?));
        }
        switches.push((t, a));
        picks.push((t, pk, a_or_group));
    }
    if switches.is_empty() {
        return Err("Give at least one switch.".into());
    }
    let mut removes = Vec::new();
    for r in &rm_in {
        let a = match (secs(r, "from_s"), r.get("from_sentence").and_then(Value::as_u64)) {
            (Some(t), _) => t,
            (None, Some(id)) => sent_t0(id)?,
            _ => return Err("Each removal needs from_s or from_sentence.".into()),
        };
        let b = match (secs(r, "to_s"), r.get("to_sentence").and_then(Value::as_u64)) {
            (Some(t), _) => t,
            (None, Some(id)) => sent_t1(id)?,
            _ => return Err("Each removal needs to_s or to_sentence.".into()),
        };
        removes.push((a, b));
    }
    if !music && !args.get("reset").and_then(Value::as_bool).unwrap_or(false) {
        removes.extend(gaps(&l.p));
    }
    let mut p = l.p.clone();
    if let Some(g) = in_group {
        p.inner_switches(g, &switches);
    } else if grouped {
        // the main cut; a take named here also becomes its group's own pick for that stretch
        let sw: Vec<(u64, Pick)> = picks.iter().map(|x| (x.0, x.1)).collect();
        p.top_switches(&sw);
        let mut sorted = picks.clone();
        sorted.sort_by_key(|x| x.0);
        let len = p.timeline_len();
        for (i, &(t, pk, a)) in sorted.iter().enumerate() {
            if let (Pick::Group(g), Some(a)) = (pk, a) {
                let e = sorted.get(i + 1).map_or(len, |n| n.0);
                p.assign_inner(g, if i == 0 { 0 } else { t }, e, a);
            }
        }
    } else {
        p.from_switches(&switches, &removes);
    }
    let mut skipped = Vec::new();
    if music {
        let fps = crate::timebase::project_fps(&p);
        p.snap_to_frames(fps);
        // transitions already on cuts that survive at the same (snapped) time are kept
        p.keep_transitions_from(&l.p.transitions);
        if let Some(d) = default_tr {
            p.set_default_transition(Some(d));
        }
        for (t, style) in wanted {
            // the cut sits where snapping put the switch
            if !p.set_transition(fps.snap(t), Some(style)) {
                skipped.push(ts(t));
            }
        }
    }
    if p.segs.is_empty() {
        return Err("That would leave nothing in the edit.".into());
    }
    let note = args.get("note").and_then(Value::as_str).unwrap_or("Claude cut the video");
    let mut msg = publish(&l, &p, note)?;
    if !skipped.is_empty() {
        msg.push_str(&format!(" No cut at {} (same take either side, or the start), so no transition there.", skipped.join(", ")));
    }
    Ok(text_result(msg))
}

fn tool_auto_cut(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    if l.p.has_master() {
        let b = song_beats(&l)?;
        let bars = args.get("bars").and_then(Value::as_u64).unwrap_or(2).clamp(1, 16) as usize;
        let mut p = l.p.clone();
        let (level, what) = match args.get("group").and_then(Value::as_str) {
            Some(g) => {
                let g = group_ref(&p, g)?;
                (crate::project::Level::Group(g), format!("Cut inside {} on the bar lines, every {bars} bars", p.groups[g].name))
            }
            None if p.grouped() => (crate::project::Level::Song, format!("Cut between the groups on the bar lines, every {bars} bars")),
            None => (crate::project::Level::Song, format!("Cut on the bar lines, every {bars} bars")),
        };
        let secs = crate::sections::load(&l.dir).map(|x| x.sections).unwrap_or_default();
        let what = if secs.is_empty() { what } else { format!("{what} as a base: a cut at each song section, faster in high-energy sections and slower in quiet ones") };
        if !p.bar_cut(level, &b, bars, &secs) {
            return Err("No takes are placed on the song yet.".into());
        }
        return Ok(text_result(publish(&l, &p, &what)?));
    }
    let mut o = autocut::Opts::default();
    if let Some(v) = secs(args, "min_s") {
        o.min_ms = v.max(1000);
    }
    if let Some(v) = secs(args, "max_s") {
        o.max_ms = v.max(o.min_ms + 500);
    }
    if let Some(a) = args.get("angles").and_then(Value::as_array) {
        for v in a.iter().filter_map(Value::as_str) {
            o.angles.push(angle_ref(&l.p, v)?);
        }
    }
    let total = l.p.timeline_len();
    let sents = match talk(&l) {
        Ok(t) => t.sents,
        // no transcript yet: pretend there is a sentence every 2.5 s
        Err(_) => (1..total / 2500).map(|i| Sentence { w0: 0, w1: 0, t0: (i * 2500) as u32, t1: (i * 2500 + 2000) as u32 }).collect(),
    };
    let spans: Vec<(u64, u64)> = l.p.angles.iter().map(|a| a.span()).collect();
    let sw = autocut::plan(&sents, total, &spans, &o);
    let mut p = l.p.clone();
    p.from_switches(&sw, &gaps(&l.p));
    Ok(text_result(publish(&l, &p, "Auto-cut")?))
}

fn tool_set_groups(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    if !l.p.has_master() {
        return Err("Camera groups are for music projects.".into());
    }
    let groups: Vec<(String, Vec<usize>)> = if args.get("suggest").and_then(Value::as_bool).unwrap_or(false) {
        let names: Vec<String> = l.p.angles.iter().map(|a| file_name(&a.path, &a.name)).collect();
        let g = crate::groups::suggest_groups(&names);
        if g.is_empty() {
            return Err("No two takes share a person's name in their file names. Pass `groups` instead.".into());
        }
        g
    } else {
        let arr = args.get("groups").and_then(Value::as_array).ok_or("Give `groups` (an empty list removes them) or suggest: true.")?;
        let mut out = Vec::new();
        for g in arr {
            let name = g.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if name.is_empty() {
                return Err("Every group needs a name.".into());
            }
            let mut m = Vec::new();
            for t in g.get("takes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                m.push(angle_ref(&l.p, t)?);
            }
            out.push((name, m));
        }
        out
    };
    let mut p = l.p.clone();
    p.set_groups(groups);
    let summary = if p.groups.is_empty() {
        "No camera groups.".to_string()
    } else {
        p.groups.iter().map(|g| format!("{}: {}", g.name, takes_text(&p, &g.members))).collect::<Vec<_>>().join("; ")
    };
    let note = if p.groups.is_empty() { "Camera groups removed" } else { "Cameras grouped" };
    Ok(text_result(format!("{summary}. {}", publish(&l, &p, note)?)))
}

/// The file name a take came from (what people name their cameras by), else its display name.
fn file_name(path: &str, name: &str) -> String {
    Path::new(path).file_name().and_then(|f| f.to_str()).filter(|f| !f.is_empty()).map_or_else(|| name.to_string(), str::to_string)
}

fn tool_silences(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    if l.p.has_master() {
        return Err("Music projects never remove time: the edit always runs the whole song.".into());
    }
    let min_ms = args.get("min_ms").and_then(Value::as_u64).unwrap_or(700).max(300);
    let a = &l.p.angles[l.p.audio.min(l.p.angles.len() - 1)];
    let wave = store::load_wave(&l.dir, &a.id).ok_or("The audio has not been analysed yet.")?;
    let found = autocut::silences(&wave, store::WAVE_STEP_MS, min_ms);
    let mut p = l.p.clone();
    // latest first so earlier ranges stay valid
    let mut cut = 0u64;
    for &(s, e) in found.iter().rev() {
        let (s, e) = (a.offset_ms.max(0) as u64 + s, a.offset_ms.max(0) as u64 + e);
        p.delete_range(s, e);
        cut += e - s;
    }
    if found.is_empty() {
        return Ok(text_result("No pauses that long."));
    }
    let r = publish(&l, &p, "Removed silences")?;
    Ok(text_result(format!("Removed {} pauses ({} in total). {r}", found.len(), fmt_ts(cut))))
}

fn call_tool(name: &str, args: &Value) -> Value {
    store::mark_mcp_seen(name);
    let r = match name {
        "list_projects" => tool_list_projects(),
        "get_project" => tool_project(args),
        "create_music_project" => tool_create_music(args),
        "sync_to_master" => tool_sync_master(args),
        "get_sync_report" => tool_sync_report(args),
        "set_sync" => tool_set_sync(args),
        "get_song" => tool_song(args),
        "get_transcript" => tool_transcript(args),
        "get_frames" => tool_frames(args),
        "set_angle_note" => tool_note(args),
        "get_edit" => tool_get_edit(args),
        "set_edit" => tool_set_edit(args),
        "auto_cut" => tool_auto_cut(args),
        "remove_silences" => tool_silences(args),
        "set_groups" => tool_set_groups(args),
        "find_sections" => tool_find_sections(args),
        _ => Err(format!("unknown tool {name}")),
    };
    r.unwrap_or_else(error_result)
}

/// One JSON-RPC message in, zero or one out.
pub fn handle(msg: &Value) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str)?;
    // notifications carry no id and get no reply
    let id = msg.get("id").cloned()?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let ok = |result: Value| Some(json!({"jsonrpc":"2.0","id":id,"result":result}));
    match method {
        "initialize" => {
            let want = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let ver = ["2025-06-18", "2025-03-26", "2024-11-05"].iter().find(|v| **v == want).copied().unwrap_or("2025-06-18");
            ok(json!({
                "protocolVersion": ver,
                "capabilities": {"tools": {}, "prompts": {}},
                "serverInfo": {"name": "stagehand", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS
            }))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            ok(call_tool(name, &args))
        }
        "prompts/list" => ok(json!({"prompts": prompts()})),
        "prompts/get" => {
            let a = params.get("arguments").cloned().unwrap_or(json!({}));
            let music = store::resolve(None).ok().and_then(|d| store::load_project(&d).ok()).is_some_and(|p| p.has_master());
            let mut t = String::from(if music {
                "Cut my open Stagehand music video between its takes: get_project, get_song for the bars, look at a few frames of each take, then set_edit with switches on bar lines. Change shot every 1-4 bars, faster in the choruses, and never leave a take on screen where it has no footage. Keep your reply brief."
            } else {
                "Edit my open Stagehand project between its cameras: get_project, read the transcript, look at a few frames, then set_edit. Cut to the speaker, use the wide for transitions, keep shots over two seconds, and remove dead air. Keep your reply brief."
            });
            if let Some(s) = a.get("style").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                t.push_str(&format!(" Style: {s}."));
            }
            ok(json!({"description":"Edit the video","messages":[{"role":"user","content":{"type":"text","text":t}}]}))
        }
        "resources/list" => ok(json!({"resources": []})),
        "resources/templates/list" => ok(json!({"resourceTemplates": []})),
        _ => Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})),
    }
}

/// Run until stdin closes.
pub fn serve() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(v) => handle(&v),
            Err(e) => Some(json!({"jsonrpc":"2.0","id":Value::Null,"error":{"code":-32700,"message":format!("parse error: {e}")}})),
        };
        if let Some(r) = reply {
            let _ = writeln!(out, "{}", r);
            let _ = out.flush();
        }
    }
}

#[allow(dead_code)]
fn _unused(_: &Path) -> String {
    new_id("x")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Angle, Seg};
    use crate::transcript::Transcript;

    fn words(n: usize) -> Vec<Word> {
        // a sentence every 3 s, four words each
        let mut w = Vec::new();
        for s in 0..n {
            for k in 0..4 {
                let t = (s * 3000 + k * 500) as u32;
                let text = if k == 3 { "end." } else { "word" };
                w.push(Word(text.to_string(), t, t + 400));
            }
        }
        w
    }

    #[test]
    fn handshake_and_listing() {
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let r = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 16);
    }

    /// Tests that point STAGEHAND_HOME somewhere run one at a time.
    use crate::store::TEST_HOME as HOME;

    #[test]
    fn music_project_sync_tools() {
        let _g = HOME.lock().unwrap_or_else(|e| e.into_inner());
        use crate::audio::tests::write_wav;
        let tmp = std::env::temp_dir().join(format!("sh-mcp-music-{}", new_id("")));
        std::fs::create_dir_all(&tmp).unwrap();
        // the song: shaped noise; the camera take is the committed MOV, which does not match it
        let mut seed = 7u64;
        let song: Vec<f32> = (0..16_000 * 20)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((seed >> 33) as f32 / (1u64 << 31) as f32 - 0.5) * (0.6 + 0.4 * ((i as f32) / 7000.0).sin())
            })
            .collect();
        let master = tmp.join("song.wav");
        write_wav(&master, 16_000, 1, &song.iter().map(|&x| vec![x]).collect::<Vec<_>>());
        let take = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/take-aac.mov");
        let home = tmp.join("home");
        std::env::set_var("STAGEHAND_HOME", &home);

        let r = call_tool("create_music_project", &json!({"master": master, "takes": [take]}));
        assert!(r.get("isError").is_none(), "{r}");
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("failed") && t.contains("hidden until placed"), "{t}");
        let dir = PathBuf::from(t.lines().next().unwrap().trim_start_matches("Project: "));

        let q = json!({"project": dir});
        let t = call_tool("get_project", &q)["content"][0]["text"].as_str().unwrap().to_string();
        assert!(t.contains("Master track") && t.contains("not synced: hidden"), "{t}");

        let r = call_tool("set_sync", &json!({"project": dir, "angle": "A", "offset_s": 4.25}));
        assert!(r["content"][0]["text"].as_str().unwrap().contains("0:04.250"), "{r}");
        let t = call_tool("get_sync_report", &q)["content"][0]["text"].as_str().unwrap().to_string();
        assert!(t.contains("manual") && !t.contains("hidden until placed"), "{t}");
        assert_eq!(master_project::load_report(&dir).unwrap().takes[0].offset_ms, 4250);

        assert_eq!(call_tool("set_sync", &json!({"project": dir, "angle": "A"}))["isError"], true);
        assert_eq!(call_tool("set_sync", &json!({"project": dir, "angle": "A", "candidate": 1}))["isError"], true); // no candidates

        let t = call_tool("sync_to_master", &q)["content"][0]["text"].as_str().unwrap().to_string();
        assert!(t.contains("manual"), "hand placement survives a re-sync: {t}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn projects_can_live_anywhere() {
        let _g = HOME.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("sh-lib-{}", new_id("")));
        std::env::set_var("STAGEHAND_HOME", tmp.join("home"));
        let mk = |dir: &Path, title: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let p = Project { id: new_id("p"), title: title.into(), ..Default::default() };
            store::save_project(dir, &p).unwrap();
            p
        };
        // new projects go to the chosen folder (e.g. a Thunderbolt drive)
        let drive = tmp.join("drive/Projects");
        std::fs::create_dir_all(&drive).unwrap();
        store::set_save_dir(Some(&drive));
        let d1 = store::unique_dir("Monsters MIXED");
        assert!(d1.starts_with(&drive), "{d1:?}");
        mk(&d1, "Monsters MIXED");
        // a project opened from anywhere is remembered
        let d2 = tmp.join("elsewhere/Gig.stagehand");
        let p2 = mk(&d2, "Gig");
        store::mark_current(&d2);
        let titles: Vec<String> = store::list().into_iter().map(|s| s.title).collect();
        assert!(titles.contains(&"Monsters MIXED".to_string()) && titles.contains(&"Gig".to_string()), "{titles:?}");
        assert_eq!(store::resolve(Some("gig")).unwrap(), d2);
        // a folder that was deleted drops out; one on an unplugged drive is listed as offline
        std::fs::remove_dir_all(&d2).unwrap();
        assert!(!store::list().iter().any(|s| s.title == "Gig"));
        store::remember(Path::new("/Volumes/No Such Drive 12345/Old.stagehand"), &Project { id: "pold".into(), title: "Old".into(), ..Default::default() });
        let l = store::list();
        let old = l.iter().find(|s| s.title == "Old").expect("offline project listed");
        assert_eq!(old.offline.as_deref(), Some("No Such Drive 12345"));
        assert!(store::resolve(Some("Old")).is_err(), "an offline project cannot be opened");
        let t = call_tool("list_projects", &json!({}))["content"][0]["text"].as_str().unwrap().to_string();
        assert!(t.contains("offline"), "{t}");
        // the chosen folder vanishing (drive unplugged) falls back to the default
        store::set_save_dir(Some(Path::new("/Volumes/No Such Drive 12345/Projects")));
        assert_eq!(store::save_dir(), store::home());
        let _ = p2;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cutting_a_music_video_on_bars() {
        let _g = HOME.lock().unwrap_or_else(|e| e.into_inner());
        use crate::project::{Master, SyncStatus};
        let tmp = std::env::temp_dir().join(format!("sh-mcp-bars-{}", new_id("")));
        std::env::set_var("STAGEHAND_HOME", &tmp);
        let dir = tmp.join("song.stagehand");
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str, off: i64, st: SyncStatus| Angle { id: new_id("a"), name: n.into(), path: "/x.mov".into(), duration_ms: 20_000, width: 1920, height: 1080, fps: 25.0, has_audio: true, offset_ms: off, sync_status: st, ..Default::default() };
        let mut p = Project {
            id: "m1".into(),
            title: "Song".into(),
            master: Some(Master { path: "/song.wav".into(), duration_ms: 20_000, ..Default::default() }),
            angles: vec![mk("Wide", 0, SyncStatus::Confident), mk("Close", 4_000, SyncStatus::Confident), mk("Chorus", 0, SyncStatus::Ambiguous)],
            ..Default::default()
        };
        p.reset_edit(0);
        store::save_project(&dir, &p).unwrap();
        // 120 BPM from 0.5 s: a beat every 500 ms, a bar every 2 s
        let beats: Vec<u64> = (0..39).map(|i| 500 + i * 500).collect();
        let b = crate::beats::Beats { bpm: 120.0, downbeats_ms: beats.iter().copied().step_by(4).collect(), beats_ms: beats, confidence: 0.9 };
        store::write_json(&master_project::beats_file(&dir), &b).unwrap();
        let q = json!({"project": dir});
        let text = |r: Value| r["content"][0]["text"].as_str().unwrap_or_default().to_string();

        let t = text(call_tool("get_project", &q));
        assert!(t.contains("120 BPM, 10 bars") && !t.contains("transcript"), "{t}");
        let t = text(call_tool("get_song", &q));
        assert!(t.starts_with("120.0 BPM, 10 bars"), "{t}");
        assert!(t.contains("1 0:00.5") && t.contains("10 0:18.5"), "{t}");
        assert!(t.contains("B  Close  0:04.0–0:20.0  bars 3–10"), "{t}");
        assert!(t.contains("C  Chorus  not placed"), "{t}");
        assert!(t.contains("Sections: none yet"), "{t}");
        let secs = crate::sections::Sections {
            sections: vec![crate::sections::Section { label: "Drop 1".into(), kind: "drop".into(), start_ms: 0, end_ms: 20_000, start_bar: 1, energy: "high".into(), notes: "four on the floor".into() }],
            source: "test".into(),
            genre: "EDM".into(),
        };
        crate::sections::save(&dir, &secs).unwrap();
        let t = text(call_tool("get_song", &q));
        assert!(t.contains("Sections (EDM):") && t.contains("Drop 1  bar 1") && t.contains("four on the floor"), "{t}");
        let t = text(call_tool("find_sections", &q));
        assert!(t.contains("already stored"), "stored sections are not asked for again: {t}");

        // switches on bars; time is never removed
        let r = call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A"},{"bar":3,"angle":"B"},{"bar":5,"angle":"A"}]}));
        assert!(r.get("isError").is_none(), "{r}");
        let s = store::load_suggestion(&dir).segs;
        let cuts: Vec<(u64, u64, usize)> = s.iter().map(|g| (g.start_ms, g.end_ms, g.angle)).collect();
        assert_eq!(cuts, vec![(0, 4_520, 0), (4_520, 8_520, 1), (8_520, 20_000, 0)], "bar 3 = 4.5 s, on the nearest 25 fps frame");
        assert_eq!(store::load_suggestion(&dir).transitions, Some(vec![]), "no transitions asked for");

        // transitions ride on switches; the app applies the suggestion as one step
        let r = call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A"},{"bar":3,"angle":"B","transition":{"kind":"fade","frames":8}},{"bar":5,"angle":"A","transition":{"kind":"wipeleft","ms":480}}], "default_transition":{"kind":"fadeblack","frames":4}}));
        assert!(r.get("isError").is_none(), "{r}");
        let sug = store::load_suggestion(&dir);
        let tr: Vec<(u64, &str, u64)> = sug.transitions.as_ref().unwrap().iter().map(|x| (x.at_ms, x.kind.name(), x.dur_ms)).collect();
        assert_eq!(tr, vec![(4_520, "fade", 320), (8_520, "wipeleft", 480)]);
        let mut applied = store::load_project(&dir).unwrap();
        store::apply_suggestion(&mut applied, sug);
        assert_eq!(applied.default_transition.map(|d| (d.kind.name(), d.dur_ms)), Some(("fadeblack", 160)), "the default travels too");
        store::save_project(&dir, &applied).unwrap();
        let t = text(call_tool("get_edit", &q));
        assert!(t.contains("default  fadeblack  4 frames") && t.contains("0:04.5  fade  8 frames  (own)") && t.contains("0:08.5  wipeleft  12 frames  (own)"), "{t}");
        // a transition on a switch that is not a cut is reported, and bad kinds are refused
        let r = call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A","transition":{"kind":"fade"}},{"bar":3,"angle":"B"},{"bar":5,"angle":"A"}]}));
        assert!(text(r).contains("no transition there"));
        assert_eq!(call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A"},{"bar":3,"angle":"B","transition":{"kind":"whip"}}]}))["isError"], true);
        // a plain call keeps the transitions whose cut survives
        let r = call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A"},{"bar":3,"angle":"B"},{"bar":7,"angle":"A"}]}));
        assert!(r.get("isError").is_none(), "{r}");
        let kept: Vec<u64> = store::load_suggestion(&dir).transitions.unwrap().iter().map(|x| x.at_ms).collect();
        assert_eq!(kept, vec![4_520], "bar 5's cut is gone, so is its wipe");
        assert_eq!(call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"A"}], "remove":[{"from_s":1,"to_s":2}]}))["isError"], true);
        assert_eq!(call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"C"}]}))["isError"], true, "unplaced take");
        assert_eq!(call_tool("set_edit", &json!({"project": dir, "switches":[{"bar":11,"angle":"A"}]}))["isError"], true);
        assert_eq!(call_tool("remove_silences", &q)["isError"], true);

        let r = call_tool("auto_cut", &json!({"project": dir, "bars": 1}));
        assert!(r.get("isError").is_none(), "{r}");
        let s = store::load_suggestion(&dir).segs;
        assert_eq!((s.first().unwrap().start_ms, s.last().unwrap().end_ms), (0, 20_000), "whole song");
        assert!(s.iter().all(|g| g.angle != 2), "the ambiguous take stays off screen");

        // the app picks the suggestion up; get_edit reads the project, so apply it the way the app does
        let mut p = store::load_project(&dir).unwrap();
        p.segs = s;
        store::save_project(&dir, &p).unwrap();
        let t = text(call_tool("get_edit", &q));
        assert!(t.contains("(bar 2)") || t.contains("(bar 3)"), "{t}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cutting_inside_and_between_camera_groups() {
        let _g = HOME.lock().unwrap_or_else(|e| e.into_inner());
        use crate::project::{Master, SyncStatus};
        let tmp = std::env::temp_dir().join(format!("sh-mcp-groups-{}", new_id("")));
        std::env::set_var("STAGEHAND_HOME", &tmp);
        let dir = tmp.join("band.stagehand");
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str| Angle { id: new_id("a"), name: n.into(), path: format!("/f/{n}.mov"), duration_ms: 20_000, width: 1920, height: 1080, fps: 25.0, has_audio: true, sync_status: SyncStatus::Confident, ..Default::default() };
        let mut p = Project {
            id: "b1".into(),
            title: "Band".into(),
            master: Some(Master { path: "/song.wav".into(), duration_ms: 20_000, ..Default::default() }),
            angles: vec![mk("Closeup - Jezza Direct"), mk("Wide - Jezza"), mk("Closeup - Ben Bass"), mk("Side - Ben"), mk("Stage wide")],
            ..Default::default()
        };
        p.reset_edit(4);
        store::save_project(&dir, &p).unwrap();
        let beats: Vec<u64> = (0..39).map(|i| 500 + i * 500).collect();
        let b = crate::beats::Beats { bpm: 120.0, downbeats_ms: beats.iter().copied().step_by(4).collect(), beats_ms: beats, confidence: 0.9 };
        store::write_json(&master_project::beats_file(&dir), &b).unwrap();
        let text = |r: Value| r["content"][0]["text"].as_str().unwrap_or_default().to_string();
        // the app applies each suggestion; do the same here so the next tool sees it
        let apply = || {
            let s = store::load_suggestion(&dir);
            let mut p = store::load_project(&dir).unwrap();
            if let Some(g) = s.groups {
                p.groups = g;
                p.top = s.top;
            }
            p.segs = s.segs;
            p.normalize();
            store::save_project(&dir, &p).unwrap();
            p
        };

        let t = text(call_tool("set_groups", &json!({"project": dir, "suggest": true})));
        assert!(t.starts_with("Jezza: A B; Ben: C D."), "{t}");
        let p = apply();
        assert_eq!(p.groups.len(), 2);
        assert!(p.segs.iter().all(|s| s.angle == 4), "grouping keeps the picture");

        // inside Ben's group: C, then D from bar 3; Ben is off screen so the picture is unchanged
        let r = call_tool("set_edit", &json!({"project": dir, "group": "Ben", "switches":[{"at_s":0,"angle":"C"},{"bar":3,"angle":"D"}]}));
        assert!(r.get("isError").is_none(), "{r}");
        let p = apply();
        assert_eq!(p.inner_at(1, 6_000), Some(3));
        assert!(p.segs.iter().all(|s| s.angle == 4));
        assert_eq!(call_tool("set_edit", &json!({"project": dir, "group": "Ben", "switches":[{"at_s":0,"angle":"A"}]}))["isError"], true, "A is Jezza's");

        // main cut: the wide, then Ben's group from bar 2, then Jezza's close-up from bar 5
        let r = call_tool("set_edit", &json!({"project": dir, "switches":[{"at_s":0,"angle":"E"},{"bar":2,"angle":"Ben"},{"bar":5,"angle":"A"}]}));
        assert!(r.get("isError").is_none(), "{r}");
        let p = apply();
        let cuts: Vec<(u64, usize)> = p.segs.iter().map(|s| (s.start_ms, s.angle)).collect();
        assert_eq!(cuts, vec![(0, 4), (2_520, 2), (4_520, 3), (8_520, 0)], "Ben's own cut to D at bar 3 shows through");
        let t = text(call_tool("get_edit", &json!({"project": dir})));
        assert!(t.contains("Main cut:") && t.contains("[Ben]") && t.contains("Ben's own cut"), "{t}");

        // auto-cut between the groups, then inside one
        let r = call_tool("auto_cut", &json!({"project": dir, "bars": 1}));
        assert!(r.get("isError").is_none(), "{r}");
        let p = apply();
        assert!(p.top.len() > 3 && p.top.iter().all(|t| t.pick != crate::project::Pick::Angle(0)), "{:?}", p.top);
        let r = call_tool("auto_cut", &json!({"project": dir, "bars": 1, "group": "Jezza"}));
        assert!(r.get("isError").is_none(), "{r}");
        let p = apply();
        assert!(p.groups[0].segs.len() > 3);
        assert_eq!(p.segs, p.flatten());

        // ungroup
        call_tool("set_groups", &json!({"project": dir, "groups": []}));
        let p = apply();
        assert!(p.groups.is_empty() && p.top.is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn end_to_end_with_a_project() {
        let _g = HOME.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("ea-test-{}", new_id("")));
        std::env::set_var("STAGEHAND_HOME", &tmp);
        let dir = tmp.join("t.stagehand");
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str, off: i64| Angle { id: new_id("a"), name: n.into(), path: "/x.mp4".into(), duration_ms: 60_000, width: 1920, height: 1080, fps: 30.0, has_audio: true, offset_ms: off, sync_score: 20.0, ..Default::default() };
        let mut p = Project { id: "p1".into(), title: "Test show".into(), transcribed: true, angles: vec![mk("Wide", 0), mk("Host", 1000)], ..Default::default() };
        p.reset_edit(0);
        store::save_project(&dir, &p).unwrap();
        store::save_transcript(&dir, &Transcript { model: "x".into(), words: words(18) }).unwrap();

        let r = call_tool("get_project", &json!({}));
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("2 cameras") && t.contains("Host"), "{t}");

        let r = call_tool("get_transcript", &json!({"from_s": 6, "to_s": 12}));
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.starts_with("2 "), "{t}");

        let r = call_tool("set_edit", &json!({"switches":[{"at_s":0,"angle":"A"},{"sentence":3,"angle":"B"},{"at_s":20,"angle":"Wide"}], "remove":[{"from_s":40,"to_s":45}]}));
        assert!(r.get("isError").is_none(), "{r}");
        let sug = store::load_suggestion(&dir);
        assert_eq!(sug.rev, 1);
        assert_eq!(sug.segs[1], Seg { start_ms: 9000, end_ms: 20_000, angle: 1 });
        assert_eq!(sug.segs.last().unwrap().end_ms, 61_000);
        assert!(sug.segs.iter().all(|s| s.end_ms <= 40_000 || s.start_ms >= 45_000));

        let r = call_tool("set_edit", &json!({"switches":[{"at_s":0,"angle":"Z"}]}));
        assert_eq!(r["isError"], true);

        let r = call_tool("auto_cut", &json!({}));
        assert!(r.get("isError").is_none(), "{r}");
        assert_eq!(store::load_suggestion(&dir).rev, 2);

        let r = call_tool("get_frames", &json!({"times_s":[5, 30]}));
        assert_eq!(r["content"][1]["type"], "image");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
