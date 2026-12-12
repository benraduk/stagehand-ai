//! A tiny MCP server over stdio.
//!
//! Claude launches `stagehand-mcp` itself (Claude Desktop / Claude Code), so there is nothing to host
//! or deploy. The tools are shaped so a whole episode costs few tokens: the transcript is sentences
//! with ids, cameras are letters, an edit is a short list of "switch to camera X here" points, and
//! stills of every camera come back as one picture.

use crate::autocut;
use crate::master_project;
use crate::probe;
use crate::project::{letter, new_id, Project};
use crate::store;
use crate::transcript::{fmt_ts, join, sentences, Sentence, Word};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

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
places it by hand. Re-run sync_to_master after adding files; takes set by hand are kept.";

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
        "description": "The current edit as shots: `n  start-end  camera`, plus removed gaps. Use before revising so you build on what the user did by hand.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string"}}}
      },
      {
        "name": "set_edit",
        "description": "Replace the camera choices for the whole timeline. `switches` are points where the picture changes to a camera and stays until the next point (the first should be at 0). `remove` ripple-deletes ranges (dead air, retakes). Gaps the user already cut stay cut unless `reset` is true. The result appears live in the app as one undoable step.",
        "inputSchema": {"type":"object","required":["switches"],"properties":{
          "project":{"type":"string"},
          "switches":{"type":"array","items":{"type":"object","required":["angle"],"properties":{
            "at_s":{"type":"number","description":"Seconds on the timeline."},
            "sentence":{"type":"integer","description":"Sentence id to cut at its start (alternative to at_s)."},
            "angle":{"type":"string","description":"Letter (A, B...) or name."}
          }}},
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
        "description": "Offline first pass: rotate through the cameras, cutting on sentence starts with shots between min_s and max_s. Good as a base to refine with set_edit.",
        "inputSchema": {"type":"object","properties":{
          "project":{"type":"string"},
          "min_s":{"type":"number","description":"Shortest shot (default 3.5)."},
          "max_s":{"type":"number","description":"Longest shot (default 9)."},
          "angles":{"type":"array","items":{"type":"string"},"description":"Cameras to use (default all)."}
        }}
      },
      {
        "name": "remove_silences",
        "description": "Ripple-delete pauses longer than min_ms from the current edit, keeping a little air around speech. Keeps your camera choices.",
        "inputSchema": {"type":"object","properties":{"project":{"type":"string"},"min_ms":{"type":"integer","description":"Shortest pause to remove (default 700)."}}}
      }
    ])
}

fn prompts() -> Value {
    json!([{
      "name": "edit_video",
      "description": "Cut the open Stagehand project between its cameras.",
      "arguments": [
        {"name":"style","description":"e.g. fast and punchy, calm interview, podcast","required":false}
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
        "\"{}\" · {} cameras · timeline {} · edit {} in {} shots · transcript {}\n",
        p.title,
        p.angles.len(),
        fmt_ts(p.timeline_len()),
        fmt_ts(p.out_len()),
        p.segs.len(),
        if p.transcribed { "ready" } else { "still being made" }
    );
    if let Some(m) = &p.master {
        s.push_str(&format!("Master track (the song, the only sound): {} · {}\n", m.path, ts(m.duration_ms)));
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
    let mut s = format!("{} shots, {} long\n", p.segs.len(), fmt_ts(p.out_len()));
    for (n, g) in p.segs.iter().enumerate() {
        if n >= 300 {
            s.push_str(&format!("… {} more shots\n", p.segs.len() - n));
            break;
        }
        s.push_str(&format!("{n}  {}–{}  {}\n", ts(g.start_ms), ts(g.end_ms), letter(g.angle)));
    }
    let gp = gaps(p);
    if !gp.is_empty() {
        s.push_str("removed: ");
        s.push_str(&gp.iter().take(60).map(|(a, b)| format!("{}–{}", ts(*a), ts(*b))).collect::<Vec<_>>().join(", "));
        s.push('\n');
    }
    Ok(text_result(s))
}

/// Write `p.segs` as the next suggestion for the app to apply.
fn publish(l: &Loaded, p: &Project, note: &str) -> Result<String, String> {
    let prev = store::load_suggestion(&l.dir);
    let rev = prev.rev.max(l.p.applied_rev) + 1;
    store::save_suggestion(&l.dir, &store::Suggestion { rev, segs: p.segs.clone(), note: note.to_string() })?;
    Ok(format!("Saved: {} shots, {} long (was {}). It appears in Stagehand now; the user can undo with ⌘Z.", p.segs.len(), fmt_ts(p.out_len()), fmt_ts(l.p.out_len())))
}

fn tool_set_edit(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
    let need_talk = |v: &Value| v.get("sentence").is_some() || v.get("from_sentence").is_some() || v.get("to_sentence").is_some();
    let sw_in = args.get("switches").and_then(Value::as_array).ok_or("switches is required")?;
    let rm_in: Vec<Value> = args.get("remove").and_then(Value::as_array).cloned().unwrap_or_default();
    let tk = if sw_in.iter().chain(rm_in.iter()).any(need_talk) { Some(talk(&l)?) } else { None };
    let sent_t0 = |id: u64| -> Result<u64, String> {
        tk.as_ref().and_then(|t| t.sents.get(id as usize)).map(|s| s.t0 as u64).ok_or_else(|| format!("No sentence {id}."))
    };
    let sent_t1 = |id: u64| -> Result<u64, String> {
        tk.as_ref().and_then(|t| t.sents.get(id as usize)).map(|s| s.t1 as u64).ok_or_else(|| format!("No sentence {id}."))
    };
    let mut switches = Vec::new();
    for s in sw_in {
        let a = angle_ref(&l.p, s.get("angle").and_then(Value::as_str).unwrap_or(""))?;
        let t = match (secs(s, "at_s"), s.get("sentence").and_then(Value::as_u64)) {
            (Some(t), _) => t,
            (None, Some(id)) => sent_t0(id)?,
            _ => return Err("Each switch needs at_s or sentence.".into()),
        };
        switches.push((t, a));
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
    if !args.get("reset").and_then(Value::as_bool).unwrap_or(false) {
        removes.extend(gaps(&l.p));
    }
    let mut p = l.p.clone();
    p.from_switches(&switches, &removes);
    if p.segs.is_empty() {
        return Err("That would leave nothing in the edit.".into());
    }
    let note = args.get("note").and_then(Value::as_str).unwrap_or("Claude cut the video");
    Ok(text_result(publish(&l, &p, note)?))
}

fn tool_auto_cut(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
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

fn tool_silences(args: &Value) -> Result<Value, String> {
    let l = load(args)?;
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
        "get_transcript" => tool_transcript(args),
        "get_frames" => tool_frames(args),
        "set_angle_note" => tool_note(args),
        "get_edit" => tool_get_edit(args),
        "set_edit" => tool_set_edit(args),
        "auto_cut" => tool_auto_cut(args),
        "remove_silences" => tool_silences(args),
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
            let mut t = String::from("Edit my open Stagehand project between its cameras: get_project, read the transcript, look at a few frames, then set_edit. Cut to the speaker, use the wide for transitions, keep shots over two seconds, and remove dead air. Keep your reply brief.");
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
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 13);
    }

    /// Tests that point STAGEHAND_HOME somewhere run one at a time.
    static HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
