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

pub fn home() -> PathBuf {
    if let Ok(p) = std::env::var("STAGEHAND_HOME") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let h = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(h).join("Stagehand Projects")
}

/// A new, unused project folder for `title` under [`home`].
pub fn unique_dir(title: &str) -> PathBuf {
    let base = home();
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

fn read_json<T: for<'a> Deserialize<'a>>(p: &Path) -> Result<T, String> {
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
}

pub fn list() -> Vec<Summary> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(home()) else { return out };
    for e in rd.flatten() {
        let dir = e.path();
        if dir.extension().and_then(|s| s.to_str()) != Some(EXT) {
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
    let all = list();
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
