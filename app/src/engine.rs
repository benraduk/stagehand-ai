//! The import pipeline (probe, hear every camera, line them up, waveforms, preview stills,
//! transcript) and the render plan handed to the native player and exporter.
//! Used by the app and by the headless `Stagehand import` / `Stagehand export` commands.

use crate::native;
use crate::whisper;
use stagehand_core::master_project;
use stagehand_core::probe::VideoInfo;
use stagehand_core::timebase::Fps;
use stagehand_core::project::{new_id, now_ms, slug, Angle, Level, Pick, Project};
use stagehand_core::store::{self, THUMB_STEP_MS, WAVE_STEP_MS};
use stagehand_core::sync;
use stagehand_core::transcript::{Transcript, Word};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub fn unique_dir(title: &str) -> PathBuf {
    store::unique_dir(title)
}

pub fn default_export_dir() -> String {
    let h = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    format!("{h}/Movies/Stagehand")
}

fn file_title(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Camera".into())
}

fn probe_angle(path: &str, name: String) -> Result<Angle, String> {
    let pr = native::probe(path).map_err(|e| format!("{}: {e}", file_title(path)))?;
    Ok(Angle {
        id: new_id("a"),
        name,
        path: path.to_string(),
        duration_ms: pr.duration_ms,
        width: pr.width,
        height: pr.height,
        fps: pr.fps,
        has_audio: pr.has_audio,
        ..Angle::default()
    })
}

/// Create the project folder from the camera files and return immediately; call [`run_pipeline`] to fill it.
pub fn create_project(paths: &[String]) -> Result<(PathBuf, Project), String> {
    if paths.is_empty() {
        return Err("choose at least one video".into());
    }
    let mut angles = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let mut a = probe_angle(p, format!("Cam {}", i + 1))?;
        // a descriptive file name makes a better camera name than "Cam 3"
        let stem = file_title(p);
        if stem.len() <= 18 && !stem.chars().all(|c| c.is_ascii_digit()) && !stem.to_lowercase().starts_with("img_") && !stem.to_lowercase().starts_with("c0") {
            a.name = stem;
        }
        angles.push(a);
    }
    if !angles.iter().any(|a| a.has_audio) {
        return Err("none of these videos has an audio track, so they cannot be lined up by sound".into());
    }
    let first = file_title(&paths[0]);
    let title = if paths.len() == 1 { first.replace(['_', '-'], " ") } else { format!("{} + {}", first.replace(['_', '-'], " "), paths.len() - 1) };
    let dir = unique_dir(&title);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut proj = Project { id: new_id("p"), title, created_ms: now_ms(), audio: angles.iter().position(|a| a.has_audio).unwrap_or(0), angles, ..Project::default() };
    proj.export.dir = default_export_dir();
    store::save_project(&dir, &proj)?;
    store::remember(&dir, &proj);
    Ok((dir, proj))
}

// ───────── music projects: a master track (the song) plus camera takes

/// Waveform file id for the master track.
pub const MASTER_WAVE: &str = "master";

/// Song files the app accepts as a master track.
pub fn is_audio_file(path: &str) -> bool {
    matches!(Path::new(path).extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("wav" | "aif" | "aiff" | "flac" | "mp3" | "m4a"))
}

fn native_probe(path: &Path) -> Result<VideoInfo, String> {
    let p = native::probe(&path.to_string_lossy())?;
    Ok(VideoInfo { duration_ms: p.duration_ms, width: p.width, height: p.height, fps: p.fps, has_audio: p.has_audio })
}

/// Create a music project from the song and the camera takes; call [`run_music_pipeline`] to sync it.
pub fn create_music_project(master: &str, takes: &[String]) -> Result<(PathBuf, Project), String> {
    let takes: Vec<PathBuf> = takes.iter().map(PathBuf::from).collect();
    let (dir, mut proj) = master_project::create(Path::new(master), &takes, &native_probe)?;
    proj.export.dir = default_export_dir();
    store::save_project(&dir, &proj)?;
    Ok((dir, proj))
}

/// Sync every take to the master with AVFoundation's decoder, saving waveforms on the way.
/// Emits `sync` progress, then `synced`.
fn music_sync(dir: &Path, emit: &Emit, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let mut proj = store::load_project(dir)?;
    let dstr = dir.to_string_lossy().to_string();
    let master_path = proj.master.as_ref().map(|m| m.path.clone()).ok_or("this project has no song")?;
    let ids: Vec<(String, String)> = proj.angles.iter().map(|a| (a.path.clone(), a.id.clone())).collect();
    let files = proj.angles.iter().filter(|a| a.has_audio && a.sync_status != stagehand_core::project::SyncStatus::Manual).count() + 1;
    let done = AtomicUsize::new(0);
    emit("import-progress", json!({"dir": dstr, "stage": "sync", "pct": 0.0}));
    let decode = |path: &Path| -> Result<Vec<f32>, String> {
        let ps = path.to_string_lossy().to_string();
        let pcm = native::decode_audio(&ps, &|_| cancel.load(Ordering::Relaxed))?;
        let id = if ps == master_path { Some(MASTER_WAVE.to_string()) } else { ids.iter().find(|(p, _)| *p == ps).map(|(_, id)| id.clone()) };
        if let Some(id) = id {
            let _ = store::save_wave(dir, &id, &wave_of(&pcm));
        }
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        emit("import-progress", json!({"dir": dstr, "stage": "sync", "pct": (n as f64 / files as f64 * 95.0).min(95.0)}));
        Ok(pcm)
    };
    master_project::sync(dir, &mut proj, &decode)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    emit("import-progress", json!({"dir": dstr, "stage": "sync", "pct": 100.0}));
    emit("import-progress", json!({"dir": dstr, "stage": "synced", "pct": 100.0}));
    Ok(())
}

/// Preview stills for some cameras, in the background.
fn spawn_thumbs(dir: &Path, angles: Vec<Angle>, emit: &Emit, cancel: &Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    let (dir, emit, cancel) = (dir.to_path_buf(), emit.clone(), cancel.clone());
    let dstr = dir.to_string_lossy().to_string();
    std::thread::spawn(move || {
        let share = Mutex::new(vec![0.0f64; angles.len()]);
        std::thread::scope(|sc| {
            for (i, a) in angles.iter().enumerate() {
                let (share, emit, cancel, dstr, dir) = (&share, &emit, &cancel, &dstr, &dir);
                sc.spawn(move || {
                    let d = dir.join("thumbs").join(&a.id);
                    let _ = native::thumbs(&a.path, THUMB_STEP_MS as i32, 144, &d.to_string_lossy(), &|p| {
                        let mut s = share.lock().unwrap();
                        s[i] = p;
                        let avg = s.iter().sum::<f64>() / s.len() as f64;
                        drop(s);
                        emit("import-progress", json!({"dir": dstr, "stage": "previews", "pct": avg}));
                        cancel.load(Ordering::Relaxed)
                    });
                });
            }
        });
        emit("import-progress", json!({"dir": dstr, "stage": "previews", "pct": 100.0}));
    })
}

/// Everything after creating a music project: previews and sync to the song. No transcript.
pub fn run_music_pipeline(dir: &Path, emit: &Emit, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let proj = store::load_project(dir)?;
    let dstr = dir.to_string_lossy().to_string();
    let thumbs = spawn_thumbs(dir, proj.angles.clone(), emit, cancel);
    music_sync(dir, emit, cancel)?;
    emit("import-progress", json!({"dir": dstr, "stage": "ready", "pct": 100.0}));
    let _ = thumbs.join();
    emit("import-progress", json!({"dir": dstr, "stage": "done", "pct": 100.0}));
    Ok(())
}

/// 20 ms loudness bins: dBFS -60..0 mapped to 0..255.
pub fn wave_of(pcm: &[f32]) -> Vec<u8> {
    let bin = (16 * WAVE_STEP_MS) as usize;
    pcm.chunks(bin)
        .map(|c| {
            let ms = c.iter().map(|x| x * x).sum::<f32>() / c.len().max(1) as f32;
            let db = 10.0 * ms.max(1e-9).log10();
            (((db + 60.0) / 60.0).clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect()
}

pub struct ImportOpts {
    pub model: String,
    pub language: String,
    /// false: skip speech recognition (the editor still works, Claude just has no transcript)
    pub transcribe: bool,
}

struct Heard {
    wave: Vec<u8>,
    prep: Vec<f32>,
    pcm: Option<Vec<f32>>,
}

/// Hear every angle in `which` in parallel: waveform, the 4 kHz signal sync needs, and (for `keep_pcm`) the full audio.
fn hear(dir: &Path, proj: &Project, which: &[usize], keep_pcm: Option<usize>, ev: &(dyn Fn(&str, f64) + Sync), cancel: &AtomicBool) -> Result<Vec<(usize, Heard)>, String> {
    let done = Mutex::new(vec![0.0f64; proj.angles.len()]);
    let out = Mutex::new(Vec::new());
    let err: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|sc| {
        for &i in which {
            let (done, out, err) = (&done, &out, &err);
            let a = &proj.angles[i];
            sc.spawn(move || {
                if !a.has_audio {
                    return;
                }
                let r = native::decode_audio(&a.path, &|p| {
                    let mut d = done.lock().unwrap();
                    d[i] = p;
                    let avg = which.iter().map(|&k| d[k]).sum::<f64>() / which.len() as f64;
                    drop(d);
                    ev("audio", avg);
                    cancel.load(Ordering::Relaxed)
                });
                match r {
                    Ok(pcm) => {
                        let wave = wave_of(&pcm);
                        let _ = store::save_wave(dir, &a.id, &wave);
                        let prep = sync::prepare(&pcm);
                        out.lock().unwrap().push((i, Heard { wave, prep, pcm: if keep_pcm == Some(i) { Some(pcm) } else { None } }));
                    }
                    Err(e) => *err.lock().unwrap() = Some(format!("{}: {e}", a.name)),
                }
            });
        }
    });
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    if let Some(e) = err.into_inner().unwrap() {
        return Err(e);
    }
    Ok(out.into_inner().unwrap())
}

/// Line the `targets` up against the angles that are already placed. Returns the offsets found.
fn line_up(proj: &mut Project, heard: &[(usize, Heard)], targets: &[usize], placed: &[usize]) {
    let prep = |i: usize| heard.iter().find(|h| h.0 == i).map(|h| &h.1.prep);
    for &t in targets {
        let Some(tp) = prep(t) else { continue };
        let mut best: Option<(i64, f32, usize)> = None;
        for &r in placed.iter().filter(|&&r| r != t) {
            let Some(rp) = prep(r) else { continue };
            if let Some(m) = sync::estimate(rp, tp) {
                let off = proj.angles[r].offset_ms + m.offset_ms;
                if best.map_or(true, |b| m.score > b.1) {
                    best = Some((off, m.score, r));
                }
                if m.score >= sync::GOOD_SCORE {
                    break;
                }
            }
        }
        if let Some((off, score, _)) = best {
            proj.angles[t].offset_ms = off;
            proj.angles[t].sync_score = score;
            proj.angles[t].sync_manual = false;
        }
    }
}

/// Everything after creating the project: hear and line up the cameras, build previews, transcribe.
/// Emits `import-progress` events (`audio`, `sync`, `previews`, `model`, `transcribe`, `ready`, `done`).
pub fn run_pipeline(dir: &Path, opts: &ImportOpts, emit: &Emit, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let mut proj = store::load_project(dir)?;
    let dstr = dir.to_string_lossy().to_string();
    let ev = |stage: &str, pct: f64| emit("import-progress", json!({"dir": dstr, "stage": stage, "pct": pct}));
    let all: Vec<usize> = (0..proj.angles.len()).collect();

    // preview stills for every camera, alongside everything else
    let thumbs = spawn_thumbs(dir, proj.angles.clone(), emit, cancel);

    ev("audio", 0.0);
    let master = proj.audio.min(proj.angles.len() - 1);
    let heard = hear(dir, &proj, &all, if opts.transcribe { Some(master) } else { None }, &|s, p| ev(s, p), cancel)?;

    ev("sync", 0.0);
    let placed: Vec<usize> = all.iter().copied().filter(|&i| heard.iter().any(|h| h.0 == i)).take(1).collect();
    let targets: Vec<usize> = all.iter().copied().filter(|i| !placed.contains(i)).collect();
    // the first angle with sound is the reference; every other angle is matched against it (or, if that is weak, against the others already placed)
    let mut placed_now = placed.clone();
    for t in targets {
        line_up(&mut proj, &heard, &[t], &placed_now);
        placed_now.push(t);
    }
    // an angle without sound cannot be matched: it stays at 0 and is flagged by its zero score
    let shift = proj.rebase();
    proj.reset_edit(0);
    store::save_project(dir, &proj)?;
    ev("sync", 100.0);
    ev("ready", 100.0);

    if opts.transcribe {
        if let Some(pcm) = heard.iter().find(|h| h.0 == master).and_then(|h| h.1.pcm.as_ref()) {
            let off = proj.angles[master].offset_ms.max(0) as u32;
            ev("model", 0.0);
            let model_file = whisper::ensure_model(&opts.model, &|p| ev("model", p))?;
            ev("transcribe", 0.0);
            let (emit2, dstr2) = (emit.clone(), dstr.clone());
            let words: Vec<Word> = whisper::transcribe(&model_file, &opts.model, &opts.language, pcm, move |p| {
                emit2("import-progress", json!({"dir": dstr2, "stage": "transcribe", "pct": p as f64}));
            })?;
            let words = words.into_iter().map(|Word(t, a, b)| Word(t, a + off, b + off)).collect();
            store::save_transcript(dir, &Transcript { model: opts.model.clone(), words })?;
            let mut p2 = store::load_project(dir).unwrap_or(proj.clone());
            p2.transcribed = true;
            p2.model = opts.model.clone();
            store::save_project(dir, &p2)?;
            ev("transcribed", 100.0);
        }
    }
    let _ = (thumbs.join(), shift);
    ev("done", 100.0);
    Ok(())
}

/// Add camera files to an open project and line them up with what is already there.
/// Returns how far the timeline moved (a new camera that started earliest shifts everything later).
pub fn add_angles(dir: &Path, paths: &[String], emit: &Emit, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let mut proj = store::load_project(dir)?;
    let dstr = dir.to_string_lossy().to_string();
    let ev = |stage: &str, pct: f64| emit("import-progress", json!({"dir": dstr, "stage": stage, "pct": pct}));
    let first_new = proj.angles.len();
    for (k, p) in paths.iter().enumerate() {
        let mut a = probe_angle(p, format!("Cam {}", first_new + k + 1))?;
        let stem = file_title(p);
        if stem.len() <= 18 && !stem.chars().all(|c| c.is_ascii_digit()) {
            a.name = stem;
        }
        proj.angles.push(a);
    }
    store::save_project(dir, &proj)?;
    if proj.has_master() {
        // music project: sync the new takes (and any not set by hand) to the song
        let _ = spawn_thumbs(dir, proj.angles[first_new..].to_vec(), emit, cancel);
        return music_sync(dir, emit, cancel);
    }
    let news: Vec<usize> = (first_new..proj.angles.len()).collect();
    let placed: Vec<usize> = (0..first_new).filter(|&i| proj.angles[i].has_audio).collect();
    let needed: Vec<usize> = placed.iter().take(3).copied().chain(news.iter().copied()).collect();
    ev("audio", 0.0);
    let heard = hear(dir, &proj, &needed, None, &|s, p| ev(s, p), cancel)?;
    ev("sync", 0.0);
    let mut placed_now: Vec<usize> = placed.iter().take(3).copied().collect();
    for &t in &news {
        line_up(&mut proj, &heard, &[t], &placed_now);
        placed_now.push(t);
    }
    let shift = proj.rebase();
    if shift != 0 {
        shift_transcript(dir, shift);
    }
    proj.normalize();
    store::save_project(dir, &proj)?;
    for &i in &news {
        let a = proj.angles[i].clone();
        let (emit2, dstr2, cancel2) = (emit.clone(), dstr.clone(), cancel.clone());
        let d = dir.join("thumbs").join(&a.id);
        std::thread::spawn(move || {
            let _ = native::thumbs(&a.path, THUMB_STEP_MS as i32, 144, &d.to_string_lossy(), &|p| {
                emit2("import-progress", json!({"dir": dstr2, "stage": "previews", "pct": p}));
                cancel2.load(Ordering::Relaxed)
            });
            emit2("import-progress", json!({"dir": dstr2, "stage": "previews", "pct": 100.0}));
        });
    }
    ev("synced", 100.0);
    Ok(())
}

/// Line the project's cameras up again (those not set by hand), keeping the edit.
pub fn resync(dir: &Path, emit: &Emit, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let mut proj = store::load_project(dir)?;
    if proj.has_master() {
        return music_sync(dir, emit, cancel);
    }
    let dstr = dir.to_string_lossy().to_string();
    let ev = |stage: &str, pct: f64| emit("import-progress", json!({"dir": dstr, "stage": stage, "pct": pct}));
    let all: Vec<usize> = (0..proj.angles.len()).collect();
    ev("audio", 0.0);
    let heard = hear(dir, &proj, &all, None, &|s, p| ev(s, p), cancel)?;
    ev("sync", 0.0);
    let Some(&reference) = all.iter().find(|&&i| heard.iter().any(|h| h.0 == i)) else { return Err("no camera has sound".into()) };
    let mut placed = vec![reference];
    for &t in &all {
        if t == reference {
            continue;
        }
        if !proj.angles[t].sync_manual {
            line_up(&mut proj, &heard, &[t], &placed);
        }
        placed.push(t);
    }
    let shift = proj.rebase();
    if shift != 0 {
        shift_transcript(dir, shift);
    }
    proj.normalize();
    store::save_project(dir, &proj)?;
    ev("synced", 100.0);
    Ok(())
}

fn shift_transcript(dir: &Path, shift: i64) {
    if let Ok(mut t) = store::load_transcript(dir) {
        for w in &mut t.words {
            w.1 = (w.1 as i64 + shift).max(0) as u32;
            w.2 = (w.2 as i64 + shift).max(0) as u32;
        }
        let _ = store::save_transcript(dir, &t);
    }
}

/// Re-run only the speech recognition (after the user skipped it, or to change the model).
pub fn transcribe_project(dir: &Path, model: &str, emit: &Emit) -> Result<(), String> {
    let proj = store::load_project(dir)?;
    let dstr = dir.to_string_lossy().to_string();
    let ev = |stage: &str, pct: f64| emit("import-progress", json!({"dir": dstr, "stage": stage, "pct": pct}));
    let master = proj.audio.min(proj.angles.len().saturating_sub(1));
    let a = proj.angles.get(master).ok_or("no cameras")?;
    ev("audio", 0.0);
    let pcm = native::decode_audio(&a.path, &|p| {
        ev("audio", p);
        false
    })?;
    ev("model", 0.0);
    let model_file = whisper::ensure_model(model, &|p| ev("model", p))?;
    ev("transcribe", 0.0);
    let (emit2, dstr2) = (emit.clone(), dstr.clone());
    let words = whisper::transcribe(&model_file, model, "en", &pcm, move |p| {
        emit2("import-progress", json!({"dir": dstr2, "stage": "transcribe", "pct": p as f64}));
    })?;
    let off = a.offset_ms.max(0) as u32;
    let words = words.into_iter().map(|Word(t, a, b)| Word(t, a + off, b + off)).collect();
    store::save_transcript(dir, &Transcript { model: model.to_string(), words })?;
    let mut p2 = store::load_project(dir)?;
    p2.transcribed = true;
    p2.model = model.to_string();
    store::save_project(dir, &p2)?;
    ev("transcribed", 100.0);
    Ok(())
}

// ───────── playback and export

/// Output frame size for the first camera's aspect ratio at `height` pixels (0: the camera's own size).
pub fn frame_size(proj: &Project, height: u32) -> (u32, u32) {
    let a = proj.angles.first();
    let (aw, ah) = a.map_or((16, 9), |a| (a.width.max(2), a.height.max(2)));
    if height == 0 {
        return (aw & !1, ah & !1);
    }
    let w = ((height as f64) * aw as f64 / ah as f64).round() as u32;
    (w & !1, height & !1)
}

/// The output frame rate: the fastest camera's rate, kept exact (23.976 stays 24000/1001).
pub fn out_fps(proj: &Project) -> Fps {
    stagehand_core::timebase::project_fps(proj)
}

/// The JSON the native layer builds its composition from.
// ───────── proxies

/// Takes bigger than this on their long edge get a 720p proxy for editing.
pub const PROXY_EDGE: u32 = 1280;

pub fn proxy_file(dir: &Path, a: &Angle) -> PathBuf {
    dir.join("proxies").join(format!("{}.mp4", a.id))
}

pub fn wants_proxy(a: &Angle) -> bool {
    a.width.max(a.height) > PROXY_EDGE
}

/// For each take, the proxy to play its picture from while editing, if one is ready.
pub fn ready_proxies(dir: &Path, proj: &Project) -> Vec<Option<String>> {
    proj.angles.iter().map(|a| Some(proxy_file(dir, a)).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned())).collect()
}

/// Make 720p proxies, one take at a time (they share the hardware encoder). Only takes larger
/// than 720p unless `all`. A proxy is written beside its final name and renamed when complete, so
/// a half-made file is never played. `progress` gets 0..100 overall and returns true to stop.
pub fn make_proxies(dir: &Path, angles: &[Angle], all: bool, progress: &(dyn Fn(f64) -> bool + Sync)) -> Result<usize, String> {
    let todo: Vec<&Angle> = angles.iter().filter(|a| (all || wants_proxy(a)) && !proxy_file(dir, a).exists() && Path::new(&a.path).exists()).collect();
    if todo.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(dir.join("proxies")).map_err(|e| e.to_string())?;
    let n = todo.len() as f64;
    let mut made = 0;
    for (k, a) in todo.iter().enumerate() {
        let out = proxy_file(dir, a);
        let part = out.with_extension("part.mp4");
        let r = native::proxy(&a.path, &part.to_string_lossy(), &|p| progress((k as f64 + p / 100.0) / n * 100.0));
        match r {
            Ok(()) => {
                std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
                made += 1;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                if e == "cancelled" {
                    return Err(e);
                }
                // one unreadable take should not stop the others; it just plays from the original
                eprintln!("proxy for {} failed: {e}", a.name);
            }
        }
    }
    progress(100.0);
    Ok(made)
}

fn files_json(proj: &Project, videos: &[Option<String>]) -> Vec<Value> {
    proj.angles
        .iter()
        .enumerate()
        .map(|(i, a)| match videos.get(i).cloned().flatten() {
            // picture from the proxy, sound (if any) still from the original
            Some(v) => json!({"path": a.path, "video": v}),
            None => json!({"path": a.path}),
        })
        .collect()
}

/// The composition the player or exporter builds. `videos` are proxies to show the picture from
/// (see [`ready_proxies`]); pass `&[]` to use the original files, as export always does.
pub fn plan_json(proj: &Project, width: u32, height: u32, fps: Fps, videos: &[Option<String>]) -> String {
    build_plan_json(proj, &proj.plan(), width, height, fps, videos)
}

/// What export renders: the plan cut to the project's trim (music projects), from the originals.
pub fn export_plan_json(proj: &Project, width: u32, height: u32, fps: Fps) -> String {
    build_plan_json(proj, &proj.export_plan(), width, height, fps, &[])
}

fn build_plan_json(proj: &Project, plan: &stagehand_core::project::Plan, width: u32, height: u32, fps: Fps, videos: &[Option<String>]) -> String {
    // the native layer only knows a list of files: the master track goes after the cameras
    let master_index = proj.angles.len();
    let seg = |s: &stagehand_core::project::PlanSeg| {
        let angle = if s.angle == stagehand_core::project::MASTER { master_index } else { s.angle };
        json!({"out": s.out_ms, "src": s.src_ms, "len": s.len_ms, "angle": angle})
    };
    let mut files = files_json(proj, videos);
    if let Some(m) = &proj.master {
        files.push(json!({"path": m.path}));
    }
    let mut v = json!({
        "angles": files,
        "video": plan.video.iter().map(seg).collect::<Vec<_>>(),
        "audio": plan.audio.iter().map(seg).collect::<Vec<_>>(),
        "outLen": plan.out_len,
        "width": width,
        "height": height,
        "fps": fps.as_f64().round() as u32,
        "fpsNum": fps.num,
        "fpsDen": fps.den,
    });
    // transitions (music projects), fully resolved by the core: the native layer only draws them.
    // Left out when there are none, so a project without transitions builds exactly as before.
    if !plan.transitions.is_empty() {
        v["transitions"] = transitions_json(proj, &plan.transitions);
    }
    v.to_string()
}

/// The plan's transitions for the native layer: where (`out`), how long each side runs
/// (`before`, `after`), the look, the two takes, and where in each file the overlap starts
/// (`fromSrc`: the outgoing take at the cut, `toSrc`: the incoming take `before` ms early).
pub fn transitions_json(proj: &Project, tr: &[stagehand_core::project::PlanTransition]) -> Value {
    tr.iter()
        .map(|x| {
            json!({
                "out": x.out_ms,
                "before": x.before_ms,
                "after": x.after_ms,
                "kind": x.kind.name(),
                "from": x.from,
                "to": x.to,
                "fromSrc": proj.angles[x.from].src_ms(x.t_ms),
                "toSrc": proj.angles[x.to].src_ms(x.t_ms - x.before_ms),
            })
        })
        .collect()
}

// ───────── angle viewer

/// Most takes the angle viewer shows at once (each is a live decode).
pub const MAX_GRID: usize = 9;

/// The angle viewer's layout: (columns, rows, what each cell shows, in order). Without camera
/// groups every placed take gets a cell. With groups, the whole song shows one cell per group
/// (playing that group's own cut) plus the loose takes; inside a group, its takes.
pub fn angle_grid(proj: &Project, level: Level) -> (usize, usize, Vec<Pick>) {
    let cells: Vec<Pick> = proj
        .choices(level)
        .into_iter()
        .filter(|p| match *p {
            Pick::Angle(a) => proj.usable(a),
            Pick::Group(g) => proj.groups[g].members.iter().any(|&a| proj.usable(a)),
        })
        .take(MAX_GRID)
        .collect();
    let n = cells.len().max(1);
    let cols = (n as f64).sqrt().ceil() as usize;
    let rows = (n + cols - 1) / cols;
    (cols, rows, cells)
}

/// Changes whenever what the angle viewer shows changes (takes, their places, and with groups
/// each shown group's own cut), but not on other cuts.
pub fn grid_key(proj: &Project, level: Level) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let (_, _, cells) = angle_grid(proj, level);
    for p in cells {
        p.hash(&mut h);
        match p {
            Pick::Angle(i) => (&proj.angles[i].path, proj.angles[i].offset_ms).hash(&mut h),
            Pick::Group(g) => {
                for s in &proj.groups[g].segs {
                    let a = &proj.angles[s.angle];
                    (s.start_ms, s.end_ms, &a.path, a.offset_ms).hash(&mut h);
                }
            }
        }
    }
    proj.master.as_ref().map(|m| (&m.path, m.duration_ms)).hash(&mut h);
    h.finish()
}

/// The angle viewer's composition: every cell playing over the song. Output time is song time.
pub fn grid_plan_json(proj: &Project, level: Level, width: u32, height: u32, fps: Fps, videos: &[Option<String>]) -> String {
    let len = proj.timeline_len();
    let (cols, rows, cells) = angle_grid(proj, level);
    let master_index = proj.angles.len();
    let mut files = files_json(proj, videos);
    let mut audio = Vec::new();
    if let Some(m) = &proj.master {
        files.push(json!({"path": m.path}));
        audio.push(json!({"out": 0, "src": 0, "len": len, "angle": master_index}));
    }
    let mut video = Vec::new();
    // a take's footage over [s, e) of the song, in cell k
    let mut put = |k: usize, i: usize, s: u64, e: u64| {
        let (fs, fe) = proj.angles[i].span();
        let (s, e) = (s.max(fs).min(len), e.min(fe).min(len));
        if e > s && proj.usable(i) {
            video.push(json!({"out": s, "src": proj.angles[i].src_ms(s), "len": e - s, "angle": i, "cell": k}));
        }
    };
    for (k, &p) in cells.iter().enumerate() {
        match p {
            Pick::Angle(i) => put(k, i, 0, len),
            Pick::Group(g) => {
                for s in &proj.groups[g].segs {
                    put(k, s.angle, s.start_ms, s.end_ms);
                }
            }
        }
    }
    json!({
        "angles": files,
        "video": video,
        "audio": audio,
        "outLen": len,
        "width": width,
        "height": height,
        "fps": fps.as_f64().round() as u32,
        "fpsNum": fps.num,
        "fpsDen": fps.den,
        "grid": {"cols": cols, "rows": rows, "cells": cells.iter().enumerate().map(|(k, _)| json!({"col": k % cols, "row": k / cols})).collect::<Vec<_>>()},
    })
    .to_string()
}

fn unique_file(dir: &Path, stem: &str) -> PathBuf {
    let mut i = 1;
    loop {
        let name = if i == 1 { format!("{stem}.mp4") } else { format!("{stem} {i}.mp4") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        i += 1;
    }
}

/// Render the edit to an MP4. Returns the output path.
pub fn export_edit(proj: &Project, progress: &(dyn Fn(f64) -> bool + Sync)) -> Result<String, String> {
    if proj.segs.is_empty() {
        return Err("the edit is empty".into());
    }
    let out_dir = if proj.export.dir.is_empty() { default_export_dir() } else { proj.export.dir.clone() };
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("cannot create {out_dir}: {e}"))?;
    let h: u32 = match proj.export.size.as_str() {
        "source" => 0,
        s => s.parse().unwrap_or(1080),
    };
    let (w, h) = frame_size(proj, h);
    let file = unique_file(Path::new(&out_dir), &slug(&proj.title));
    // always the original files, never the proxies
    native::export(&export_plan_json(proj, w, h, out_fps(proj)), &file.to_string_lossy(), &proj.export.codec, progress)?;
    Ok(file.to_string_lossy().into_owned())
}
