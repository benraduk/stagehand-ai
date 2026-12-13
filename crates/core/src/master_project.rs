//! Loading a music project (master track + takes) and syncing every take to the master.
//!
//! Shared by the headless CLI, the MCP server and the app. Reading files is pluggable so the app
//! can use AVFoundation while the CLI uses the portable [`crate::audio`] and [`crate::probe`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audio::{self, SYNC_RATE};
use crate::beats;
use crate::master_sync::{self, MasterMatch};
use crate::probe::VideoInfo;
use crate::project::{letter, new_id, now_ms, Angle, Master, Project, SyncCandidate, SyncStatus};
use crate::store;
use crate::sync::prepare_secs;

/// One take's line in the sync report.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TakeReport {
    pub angle: String,
    pub name: String,
    pub path: String,
    pub status: SyncStatus,
    pub offset_ms: i64,
    pub drift_ppm: f64,
    pub coverage: Vec<(u64, u64)>,
    pub confidence: f32,
    pub score: f32,
    pub residual_ms: f64,
    pub windows_used: usize,
    pub windows_total: usize,
    pub candidates: Vec<SyncCandidate>,
    /// Why a take could not be synced (decode errors and the like).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Written to `sync.json` in the project folder after every sync.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SyncReport {
    pub master: String,
    pub master_ms: u64,
    pub synced_at_ms: u64,
    pub takes: Vec<TakeReport>,
}

/// The song's tempo, beats and bar lines, written on every sync.
pub fn beats_file(dir: &Path) -> PathBuf {
    dir.join("beats.json")
}

/// The song's beats: the user's tempo grid from the saved project when set, else the detected
/// bar lines in `beats.json`. The one source the AI cut, sections and MCP read.
pub fn load_beats(dir: &Path) -> Option<beats::Beats> {
    let detected = load_detected_beats(dir);
    match crate::store::load_project(dir) {
        Ok(p) => p.song_beats(detected),
        Err(_) => detected,
    }
}

/// What the beat tracker found on the last sync, ignoring any tempo the user set.
pub fn load_detected_beats(dir: &Path) -> Option<beats::Beats> {
    std::fs::read(beats_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn report_file(dir: &Path) -> PathBuf {
    dir.join("sync.json")
}

pub fn load_report(dir: &Path) -> Option<SyncReport> {
    serde_json::from_slice(&std::fs::read(report_file(dir)).ok()?).ok()
}

fn file_title(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Take".into())
}

fn abs(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned()
}

/// Create a project folder for a master track and its takes. Nothing is synced yet.
/// `probe` reads a camera file's picture size, frame rate and length.
pub fn create(master: &Path, takes: &[PathBuf], probe: &dyn Fn(&Path) -> Result<VideoInfo, String>) -> Result<(PathBuf, Project), String> {
    create_in(None, master, takes, probe)
}

/// [`create`] into a given folder (`None`: a new one under the projects folder).
pub fn create_in(dir: Option<PathBuf>, master: &Path, takes: &[PathBuf], probe: &dyn Fn(&Path) -> Result<VideoInfo, String>) -> Result<(PathBuf, Project), String> {
    if takes.is_empty() {
        return Err("add at least one camera take".into());
    }
    let m = audio::decode_mono_16k(master)?;
    let mut angles = Vec::new();
    for (i, t) in takes.iter().enumerate() {
        let v = probe(t)?;
        let stem = file_title(t);
        let name = if stem.len() <= 18 && !stem.chars().all(|c| c.is_ascii_digit()) { stem } else { format!("Cam {}", i + 1) };
        angles.push(Angle {
            id: new_id("a"),
            name,
            path: abs(t),
            duration_ms: v.duration_ms,
            width: v.width,
            height: v.height,
            fps: v.fps,
            has_audio: v.has_audio,
            ..Angle::default()
        });
    }
    let title = file_title(master).replace(['_', '-'], " ");
    let dir = dir.unwrap_or_else(|| store::unique_dir(&title));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut p = Project {
        id: new_id("p"),
        title,
        created_ms: now_ms(),
        master: Some(Master { path: abs(master), duration_ms: m.info.duration_ms, sample_rate: m.info.sample_rate, channels: m.info.channels }),
        angles,
        ..Project::default()
    };
    p.reset_edit(0);
    store::save_project(&dir, &p)?;
    store::remember(&dir, &p);
    Ok((dir, p))
}

/// Sync every take (except ones set by hand) to the master, save the project and `sync.json`.
/// `decode` turns a file's sound into mono [`SYNC_RATE`] samples.
pub fn sync(dir: &Path, p: &mut Project, decode: &(dyn Fn(&Path) -> Result<Vec<f32>, String> + Sync)) -> Result<SyncReport, String> {
    let master = p.master.clone().ok_or("this project has no master track")?;
    let mpcm = decode(Path::new(&master.path))?;
    let mprep = prepare_secs(&mpcm, master_sync::MAX_SECS);
    // tempo, beats and bar lines for cutting on the music
    store::write_json(&beats_file(dir), &beats::analyse(&mpcm))?;
    drop(mpcm);

    // decode and match the takes in parallel; each thread holds one take's audio
    let results: Vec<Result<MasterMatch, String>> = std::thread::scope(|sc| {
        let handles: Vec<_> = p
            .angles
            .iter()
            .map(|a| {
                let (path, has_audio, manual, mprep) = (a.path.clone(), a.has_audio, a.sync_status == SyncStatus::Manual, &mprep);
                sc.spawn(move || -> Result<MasterMatch, String> {
                    if manual {
                        return Err(String::new()); // left alone
                    }
                    if !has_audio {
                        return Err("no sound in this file, so it cannot be synced".into());
                    }
                    let pcm = decode(Path::new(&path))?;
                    Ok(master_sync::match_to_master(mprep, &prepare_secs(&pcm, master_sync::MAX_SECS)))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("sync crashed".into()))).collect()
    });

    let mut takes = Vec::new();
    for (i, (a, r)) in p.angles.iter_mut().zip(results).enumerate() {
        let (matched, error) = match r {
            Ok(m) => {
                a.sync_status = m.status;
                // an ambiguous take sits at its best candidate but is not shown until someone picks
                a.offset_ms = if m.status == SyncStatus::Ambiguous { m.candidates.first().map_or(m.offset_ms, |c| c.offset_ms) } else { m.offset_ms };
                a.sync_score = m.score;
                a.sync_manual = false;
                a.drift_ppm = m.drift_ppm;
                a.coverage = m.coverage.clone();
                a.candidates = m.candidates.clone();
                (Some(m), None)
            }
            Err(e) if e.is_empty() => (None, None), // set by hand: untouched
            Err(e) => {
                a.sync_status = SyncStatus::Failed;
                a.sync_score = 0.0;
                a.coverage.clear();
                a.candidates.clear();
                (None, Some(e))
            }
        };
        let manual = a.sync_status == SyncStatus::Manual;
        takes.push(TakeReport {
            angle: letter(i),
            name: a.name.clone(),
            path: a.path.clone(),
            status: a.sync_status,
            offset_ms: a.offset_ms,
            drift_ppm: a.drift_ppm,
            coverage: a.coverage.clone(),
            confidence: matched.as_ref().map_or(if manual { 1.0 } else { 0.0 }, |m| m.confidence),
            score: a.sync_score,
            residual_ms: matched.as_ref().map_or(0.0, |m| m.residual_ms),
            windows_used: matched.as_ref().map_or(0, |m| m.windows_used),
            windows_total: matched.as_ref().map_or(0, |m| m.windows_total),
            candidates: a.candidates.clone(),
            error,
        });
    }
    refresh_edit(p);
    store::save_project(dir, p)?;
    let report = SyncReport { master: master.path.clone(), master_ms: master.duration_ms, synced_at_ms: now_ms(), takes };
    store::write_json(&report_file(dir), &report)?;
    Ok(report)
}

/// After sync changes: keep an edit that has real cuts (clipped to what is usable now); an
/// uncut project restarts as one shot on the first usable take.
fn refresh_edit(p: &mut Project) {
    if p.segs.len() > 1 {
        p.normalize();
    }
    if p.segs.len() <= 1 {
        let first = (0..p.angles.len()).find(|&i| p.usable(i)).unwrap_or(0);
        p.reset_edit(first);
    }
}

/// Place a take by hand: an explicit offset, or one of its ambiguity candidates (0 = best).
pub fn set_sync(dir: &Path, p: &mut Project, angle: usize, offset_ms: Option<i64>, candidate: Option<usize>) -> Result<i64, String> {
    let a = p.angles.get(angle).ok_or("no such take")?;
    let off = match (offset_ms, candidate) {
        (Some(o), _) => o,
        (None, Some(c)) => a.candidates.get(c).map(|c| c.offset_ms).ok_or("that take has no such candidate")?,
        (None, None) => return Err("give an offset or a candidate".into()),
    };
    place(p, angle, off);
    store::save_project(dir, p)?;
    Ok(off)
}

/// Put a take at `offset_ms` on the master by hand (no saving): it becomes Manual, is shown, and
/// keeps its place when the project is synced again.
pub fn place(p: &mut Project, angle: usize, offset_ms: i64) {
    let Some(a) = p.angles.get_mut(angle) else { return };
    a.offset_ms = offset_ms;
    a.sync_status = SyncStatus::Manual;
    a.sync_manual = true;
    a.coverage = vec![(offset_ms.max(0) as u64, (offset_ms + a.duration_ms as i64).max(0) as u64)];
    refresh_edit(p);
}

/// Hand a take back to automatic sync (the next sync places it).
pub fn unplace(p: &mut Project, angle: usize) {
    if let Some(a) = p.angles.get_mut(angle) {
        a.sync_status = SyncStatus::Unsynced;
        a.sync_manual = false;
    }
}

/// The report as the project stands now: the last sync's numbers, with the project's current
/// placement (which a hand-set take overrides).
pub fn current_report(dir: &Path, p: &Project) -> Result<SyncReport, String> {
    let master = p.master.as_ref().ok_or("this project has no master track")?;
    let last = load_report(dir);
    let takes = p
        .angles
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let prev = last.as_ref().and_then(|r| r.takes.iter().find(|t| t.path == a.path));
            let manual = a.sync_status == SyncStatus::Manual;
            TakeReport {
                angle: letter(i),
                name: a.name.clone(),
                path: a.path.clone(),
                status: a.sync_status,
                offset_ms: a.offset_ms,
                drift_ppm: a.drift_ppm,
                coverage: a.coverage.clone(),
                confidence: if manual { 1.0 } else { prev.map_or(0.0, |t| t.confidence) },
                score: a.sync_score,
                residual_ms: prev.map_or(0.0, |t| t.residual_ms),
                windows_used: prev.map_or(0, |t| t.windows_used),
                windows_total: prev.map_or(0, |t| t.windows_total),
                candidates: a.candidates.clone(),
                error: if a.sync_status == SyncStatus::Failed { prev.and_then(|t| t.error.clone()) } else { None },
            }
        })
        .collect();
    Ok(SyncReport {
        master: master.path.clone(),
        master_ms: master.duration_ms,
        synced_at_ms: last.map_or(0, |r| r.synced_at_ms),
        takes,
    })
}

/// The report as a plain-text table, for people and agents.
pub fn report_table(r: &SyncReport) -> String {
    let mut s = format!("Master:  {} ({})\n\n", r.master, clock(r.master_ms as i64));
    s += &format!("{:<4} {:<18} {:<10} {:>10} {:>8} {:>9} {:>6}  {}\n", "", "Take", "Status", "Starts at", "Drift", "Covers", "Conf", "Notes");
    for t in &r.takes {
        let covered: u64 = t.coverage.iter().map(|(a, b)| b - a).sum();
        let pct = if r.master_ms > 0 { 100.0 * covered as f64 / r.master_ms as f64 } else { 0.0 };
        let note = match t.status {
            SyncStatus::Ambiguous => {
                let c: Vec<String> = t.candidates.iter().enumerate().map(|(i, c)| format!("{}) {}", i + 1, clock(c.offset_ms))).collect();
                format!("could be {}; pick a candidate", c.join(" or "))
            }
            SyncStatus::Failed => t.error.clone().unwrap_or_else(|| "no match with the master".into()),
            SyncStatus::Manual => "set by hand".into(),
            _ => String::new(),
        };
        s += &format!(
            "{:<4} {:<18} {:<10} {:>10} {:>8} {:>8.0}% {:>6.2}  {}\n",
            t.angle,
            trunc(&t.name, 18),
            status_word(t.status),
            clock(t.offset_ms),
            format!("{:+.0}ppm", t.drift_ppm),
            pct,
            t.confidence,
            note
        );
    }
    s
}

/// One word for a status, as the CLI and MCP tools print it.
pub fn status_word(s: SyncStatus) -> &'static str {
    match s {
        SyncStatus::Unsynced => "unsynced",
        SyncStatus::Confident => "synced",
        SyncStatus::Ambiguous => "ambiguous",
        SyncStatus::Failed => "failed",
        SyncStatus::Manual => "manual",
    }
}

/// `-0:01.500`, `2:03.250`.
pub fn clock(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let m = ms.unsigned_abs();
    format!("{sign}{}:{:02}.{:03}", m / 60_000, m / 1000 % 60, m % 1000)
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

/// The portable decoder, for callers without a native one.
pub fn decode_portable(path: &Path) -> Result<Vec<f32>, String> {
    let d = audio::decode_mono_16k(path)?;
    debug_assert_eq!(SYNC_RATE, 16_000);
    Ok(d.pcm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::write_wav;

    fn rng(seed: u64) -> impl FnMut() -> f32 {
        let mut s = seed;
        move || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        }
    }

    /// 48 kHz stereo "song" of `secs` seconds: beats + tones that never repeat.
    fn song48(secs: usize) -> Vec<f32> {
        let mut r = rng(3);
        (0..secs * 48_000)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let env = (-((i % 24_000) as f32) / 3_600.0).exp();
                env * r() + 0.2 * (t * (200.0 + 30.0 * (t * 0.37).sin()) * std::f32::consts::TAU).sin()
            })
            .collect()
    }

    #[test]
    fn create_sync_and_pick_by_hand() {
        let dir = std::env::temp_dir().join(format!("sh-mp-{}", new_id("")));
        std::fs::create_dir_all(&dir).unwrap();
        let s = song48(30);
        write_wav(&dir.join("song.wav"), 48_000, 2, &s.iter().map(|v| vec![*v, *v]).collect::<Vec<_>>());
        // take A: camera started 1.5 s before playback (mono 44.1k-ish level drop and noise)
        let mut r = rng(8);
        let mut a: Vec<Vec<f32>> = (0..72_000).map(|_| vec![r() * 0.01]).collect();
        a.extend(s.iter().map(|v| vec![v * 0.4 + r() * 0.03]));
        write_wav(&dir.join("take-a.wav"), 48_000, 1, &a);
        // take B: from 10 s to 25 s of the song
        let b: Vec<Vec<f32>> = s[480_000..1_200_000].iter().map(|v| vec![v * 0.5 + r() * 0.03]).collect();
        write_wav(&dir.join("take-b.wav"), 48_000, 1, &b);
        // take C: unrelated
        let c: Vec<Vec<f32>> = (0..480_000).map(|_| vec![r() * 0.3]).collect();
        write_wav(&dir.join("take-c.wav"), 48_000, 1, &c);

        let fake_probe = |p: &Path| -> Result<VideoInfo, String> {
            let d = audio::decode_mono_16k(p)?;
            Ok(VideoInfo { duration_ms: d.info.duration_ms, width: 1920, height: 1080, fps: 24.0, has_audio: true })
        };
        let takes: Vec<PathBuf> = ["take-a.wav", "take-b.wav", "take-c.wav"].iter().map(|f| dir.join(f)).collect();
        let pdir = dir.join("song.stagehand");
        let (pdir, mut p) = create_in(Some(pdir), &dir.join("song.wav"), &takes, &fake_probe).unwrap();
        assert_eq!(p.timeline_len(), 30_000);

        let rep = sync(&pdir, &mut p, &decode_portable).unwrap();
        assert_eq!(rep.takes[0].status, SyncStatus::Confident, "{:?}", rep.takes[0]);
        assert!((rep.takes[0].offset_ms + 1_500).abs() <= 1, "{:?}", rep.takes[0]);
        assert_eq!(rep.takes[1].status, SyncStatus::Confident, "{:?}", rep.takes[1]);
        assert!((rep.takes[1].offset_ms - 10_000).abs() <= 1, "{:?}", rep.takes[1]);
        assert_eq!(rep.takes[2].status, SyncStatus::Failed, "{:?}", rep.takes[2]);
        // compare as JSON: a float's last digit can change on the round trip
        let as_json = |r: &SyncReport| serde_json::to_value(r).unwrap();
        let saved = load_report(&pdir).expect("sync.json written");
        assert_eq!(saved.takes.len(), rep.takes.len());
        for (a, b) in saved.takes.iter().zip(&rep.takes) {
            assert_eq!((a.status, a.offset_ms, &a.coverage), (b.status, b.offset_ms, &b.coverage));
            assert!((a.drift_ppm - b.drift_ppm).abs() < 1e-9);
        }
        assert_eq!(as_json(&saved)["master"], as_json(&rep)["master"]);
        assert!(load_beats(&pdir).is_some(), "beats.json written on sync");
        assert_eq!(clock(-1500), "-0:01.500");
        assert_eq!(clock(123_250), "2:03.250");
        let t = report_table(&rep);
        assert!(t.contains("synced") && t.contains("failed") && t.contains("-0:01.500"), "{t}");
        let saved = store::load_project(&pdir).unwrap();
        assert_eq!(saved.angles[1].offset_ms, rep.takes[1].offset_ms);
        assert!(saved.plan().video.iter().all(|v| v.angle != 2), "the failed take is never shown");

        // place the unrelated take by hand at 5 s: it becomes usable and survives a re-sync
        set_sync(&pdir, &mut p, 2, Some(5_000), None).unwrap();
        assert!(p.usable(2));
        let rep = sync(&pdir, &mut p, &decode_portable).unwrap();
        assert_eq!((rep.takes[2].status, rep.takes[2].offset_ms), (SyncStatus::Manual, 5_000));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
