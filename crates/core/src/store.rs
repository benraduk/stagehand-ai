//! Where projects live and how the app, the CLI and the MCP server share them.
//!
//! The app owns `project.json` and saves it after every edit. Claude (through the MCP server) never
//! writes it; it drops a finished edit into `suggestions.json`, which the app applies (undoably) as
//! soon as it changes.

use crate::project::{Project, Seg};
use crate::transcript::Transcript;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const EXT: &str = "stagehand";
/// Milliseconds per waveform bin.
pub const WAVE_STEP_MS: u64 = 20;
/// Milliseconds between preview stills of each angle.
pub const THUMB_STEP_MS: u64 = 5000;

/// Tests that set STAGEHAND_HOME (process-wide) hold this so they don't race.
#[cfg(test)]
pub static TEST_HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn home() -> PathBuf {
    if let Ok(p) = std::env::var("STAGEHAND_HOME") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let h = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(h).join("Stagehand Projects")
}

// ───────── where projects live
//
// `home()` holds the app's own small files (the library index, which project is open) and is the
// default place for new projects. Projects can live anywhere, an external drive included: the
// library remembers each one so it can be listed (or shown as offline while its drive is away).

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Library {
    /// Where new projects go; `None`: [`home`].
    #[serde(default)]
    pub save_dir: Option<String>,
    /// Every project this Mac has made or opened, most recent first.
    #[serde(default)]
    pub known: Vec<Known>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Known {
    pub dir: String,
    pub id: String,
    pub title: String,
}

fn library_file() -> PathBuf {
    home().join("library.json")
}

pub fn load_library() -> Library {
    read_json(&library_file()).unwrap_or_default()
}

fn save_library(l: &Library) {
    let _ = std::fs::create_dir_all(home());
    let _ = write_json(&library_file(), l);
}

/// Where new projects are made: the folder the user chose, if it is there, else [`home`].
pub fn save_dir() -> PathBuf {
    load_library().save_dir.map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(home)
}

/// The folder the user chose for new projects (it may be on a drive that is not connected now).
pub fn chosen_save_dir() -> Option<PathBuf> {
    load_library().save_dir.map(PathBuf::from)
}

pub fn set_save_dir(dir: Option<&Path>) {
    let mut l = load_library();
    l.save_dir = dir.map(|d| d.to_string_lossy().into_owned());
    save_library(&l);
}

/// Add (or move to the front) a project in the library.
pub fn remember(dir: &Path, p: &Project) {
    let mut l = load_library();
    let k = Known { dir: dir.to_string_lossy().into_owned(), id: p.id.clone(), title: p.title.clone() };
    if l.known.first() == Some(&k) {
        return;
    }
    l.known.retain(|x| x.dir != k.dir);
    l.known.insert(0, k);
    l.known.truncate(500);
    save_library(&l);
}

pub fn forget(dir: &Path) {
    let mut l = load_library();
    let d = dir.to_string_lossy();
    let before = l.known.len();
    l.known.retain(|x| x.dir != d);
    if l.known.len() != before {
        save_library(&l);
    }
}

/// The drive a path lives on, when that drive is not connected (macOS mounts them under /Volumes).
pub fn missing_volume(dir: &Path) -> Option<String> {
    let mut parts = dir.components();
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    let is_volumes = matches!(first, std::path::Component::RootDir) && second.as_os_str() == "Volumes";
    let vol = Path::new("/Volumes").join(third.as_os_str());
    (is_volumes && !vol.exists()).then(|| third.as_os_str().to_string_lossy().into_owned())
}

/// A new, unused project folder for `title` in [`save_dir`].
pub fn unique_dir(title: &str) -> PathBuf {
    unique_dir_in(&save_dir(), title)
}

/// A new, unused project folder for `title` in `base`.
pub fn unique_dir_in(base: &Path, title: &str) -> PathBuf {
    let s = crate::project::slug(title);
    let mut i = 1;
    loop {
        let name = if i == 1 { format!("{s}.{EXT}") } else { format!("{s}-{i}.{EXT}") };
        let p = base.join(name);
        if !p.exists() {
            return p;
        }
        i += 1;
    }
}

pub fn project_file(dir: &Path) -> PathBuf {
    dir.join("project.json")
}

pub fn read_json<T: for<'a> Deserialize<'a>>(p: &Path) -> Result<T, String> {
    let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display()))
}

/// Write via a temp file and rename, so a reader never sees half a file.
pub fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), String> {
    let tmp = p.with_extension("json.tmp");
    let bytes = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

pub fn load_project(dir: &Path) -> Result<Project, String> {
    read_json(&project_file(dir))
}
pub fn save_project(dir: &Path, p: &Project) -> Result<(), String> {
    write_json(&project_file(dir), p)
}
pub fn load_transcript(dir: &Path) -> Result<Transcript, String> {
    read_json(&dir.join("transcript.json"))
}
pub fn save_transcript(dir: &Path, t: &Transcript) -> Result<(), String> {
    write_json(&dir.join("transcript.json"), t)
}

/// Loudness per [`WAVE_STEP_MS`], 0..255 mapping -60..0 dBFS. One per angle.
pub fn load_wave(dir: &Path, angle_id: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(format!("wave-{angle_id}.bin"))).ok()
}
pub fn save_wave(dir: &Path, angle_id: &str, w: &[u8]) -> Result<(), String> {
    std::fs::write(dir.join(format!("wave-{angle_id}.bin")), w).map_err(|e| e.to_string())
}
pub fn thumb_path(dir: &Path, angle_id: &str, index: u64) -> PathBuf {
    dir.join("thumbs").join(angle_id).join(format!("{index}.jpg"))
}

/// An edit Claude built, waiting for the app to apply it.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Suggestion {
    pub rev: u32,
    pub segs: Vec<Seg>,
    #[serde(default)]
    pub note: String,
    /// Music projects: the camera groups that go with `segs` (None: leave the project's alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<crate::project::Group>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top: Vec<crate::project::TopSeg>,
    /// Transition overrides that go with `segs` (None: an older writer; keep the project's own
    /// where their cut survives).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transitions: Option<Vec<crate::project::Transition>>,
    /// The project default that goes with `transitions` (applied only when `transitions` is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_transition: Option<crate::project::TransitionStyle>,
}
/// Apply a suggestion to a project the way the app does (shots, groups, transitions).
pub fn apply_suggestion(p: &mut crate::project::Project, sug: Suggestion) {
    if let Some(g) = sug.groups {
        p.groups = g;
        p.top = sug.top;
    }
    p.segs = sug.segs;
    if let Some(t) = sug.transitions {
        p.transitions = t;
        p.default_transition = sug.default_transition;
    }
    p.prune_transitions();
    p.applied_rev = sug.rev;
}

pub fn load_suggestion(dir: &Path) -> Suggestion {
    read_json(&dir.join("suggestions.json")).unwrap_or_default()
}
pub fn save_suggestion(dir: &Path, s: &Suggestion) -> Result<(), String> {
    write_json(&dir.join("suggestions.json"), s)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub dir: String,
    pub id: String,
    pub title: String,
    pub angles: usize,
    pub duration_ms: u64,
    pub shots: usize,
    pub transcribed: bool,
    pub modified_ms: u64,
    pub missing: usize,
    /// The project is on a drive that is not connected: only `dir`, `id`, `title` are known.
    #[serde(default)]
    pub offline: Option<String>,
}

fn project_dirs_in(base: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(base) else { return Vec::new() };
    rd.flatten().map(|e| e.path()).filter(|d| d.extension().and_then(|s| s.to_str()) == Some(EXT)).collect()
}

/// Every project: those in [`home`] and the save folder, plus every one the library knows,
/// wherever it is. Projects on a drive that is not connected come back with `offline` set.
pub fn list() -> Vec<Summary> {
    let lib = load_library();
    let mut dirs: Vec<PathBuf> = project_dirs_in(&home());
    if let Some(sd) = &lib.save_dir {
        dirs.extend(project_dirs_in(Path::new(sd)));
    }
    dirs.extend(lib.known.iter().map(|k| PathBuf::from(&k.dir)));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        if !seen.insert(dir.clone()) {
            continue;
        }
        if !project_file(&dir).exists() {
            // a known project whose drive is away: list it so the user knows where it went
            if let (Some(vol), Some(k)) = (missing_volume(&dir), lib.known.iter().find(|k| Path::new(&k.dir) == dir)) {
                out.push(Summary { dir: k.dir.clone(), id: k.id.clone(), title: k.title.clone(), angles: 0, duration_ms: 0, shots: 0, transcribed: true, modified_ms: 0, missing: 0, offline: Some(vol) });
            }
            continue;
        }
        let Ok(p) = load_project(&dir) else { continue };
        let modified_ms = std::fs::metadata(project_file(&dir))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        out.push(Summary {
            dir: dir.to_string_lossy().into(),
            id: p.id.clone(),
            title: p.title.clone(),
            angles: p.angles.len(),
            duration_ms: p.timeline_len(),
            shots: p.segs.len(),
            transcribed: p.transcribed,
            modified_ms,
            missing: p.angles.iter().filter(|a| !Path::new(&a.path).exists()).count(),
            offline: None,
        });
    }
    out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    out
}

/// Find a project by id, folder name or title fragment. `None` means the project open in the app,
/// else the most recently changed one.
pub fn resolve(which: Option<&str>) -> Result<PathBuf, String> {
    if let Some(q) = which {
        let p = PathBuf::from(q);
        if project_file(&p).exists() {
            return Ok(p);
        }
    }
    let all: Vec<Summary> = list().into_iter().filter(|s| s.offline.is_none()).collect();
    if all.is_empty() {
        return Err("No Stagehand projects yet. Open Stagehand and drop your camera files in first.".into());
    }
    match which.map(str::trim).filter(|s| !s.is_empty()) {
        Some(q) => {
            let ql = q.to_lowercase();
            all.iter()
                .find(|s| s.id == q)
                .or_else(|| all.iter().find(|s| s.title.to_lowercase() == ql))
                .or_else(|| all.iter().find(|s| s.title.to_lowercase().contains(&ql)))
                .map(|s| PathBuf::from(&s.dir))
                .ok_or_else(|| format!("No project matches \"{q}\". Call list_projects."))
        }
        None => {
            if let Ok(cur) = std::fs::read_to_string(home().join("current")) {
                let p = PathBuf::from(cur.trim());
                if project_file(&p).exists() {
                    return Ok(p);
                }
            }
            Ok(PathBuf::from(&all[0].dir))
        }
    }
}

/// Remember which project the app has open so Claude can default to it.
pub fn mark_current(dir: &Path) {
    let _ = std::fs::create_dir_all(home());
    let _ = std::fs::write(home().join("current"), dir.to_string_lossy().as_bytes());
    if let Ok(p) = load_project(dir) {
        remember(dir, &p);
    }
}

/// The MCP server stamps this on every call so the app can show "Claude connected".
pub fn mark_mcp_seen(tool: &str) {
    let _ = std::fs::create_dir_all(home());
    let line = format!("{} {}", crate::project::now_ms(), tool);
    let _ = std::fs::write(home().join("mcp-seen"), line);
}

pub fn read_mcp_seen() -> Option<(u64, String)> {
    let s = std::fs::read_to_string(home().join("mcp-seen")).ok()?;
    let (t, tool) = s.split_once(' ')?;
    Some((t.parse().ok()?, tool.trim().to_string()))
}
