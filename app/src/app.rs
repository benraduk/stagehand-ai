//! Application state, message handling and the per-frame update loop.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, ViewportCommand};
use stagehand_core::autocut;
use stagehand_core::project::now_ms;
use stagehand_core::store::{self, Summary};
use serde_json::{json, Value};

use crate::engine::{self, Emit};
use crate::icons::Icons;
use crate::player::PlayerView;
use crate::state::{Editor, ExportState, Tab};
use crate::{menu, native, theme, whisper};

pub enum Msg {
    Import(Value),
    Export(Value),
    ModelProgress(f32),
    ModelDone(Result<(), String>),
    /// Gemini answered (or failed) for the project in this folder.
    Sections(std::path::PathBuf, Result<stagehand_core::sections::Sections, String>),
    /// Gemini planned a cut (the new project and a note), or failed.
    AiCut(std::path::PathBuf, Result<(stagehand_core::project::Project, String), String>),
}

pub enum Modal {
    None,
    Import { dir: String, stages: Vec<(String, String, f32, bool)> },
    Connect { result: Option<(bool, String)>, mcp_path: String, mcp_exists: bool },
    ConfirmDelete { dir: String, title: String },
    ConfirmRemoveAngle { idx: usize, name: String },
    /// Camera groups: make, rename, recolour and fill groups.
    Groups(Box<crate::groups_ui::GroupSetup>),
    /// The Gemini key and model.
    Ai(Box<crate::sections_ui::AiSettings>),
}

pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub mb: u64,
    pub present: bool,
}

pub struct HomeState {
    pub models: Vec<ModelInfo>,
    pub model_idx: usize,
    pub projects: Vec<Summary>,
    pub drag_over: bool,
    pub model_open: bool,
    pub model_dl: Option<f32>,
    /// Camera files chosen so far for a new project.
    pub staged: Vec<String>,
    pub transcribe: bool,
    /// When the project list was last read (it is re-read while home is showing, so a drive
    /// plugged in or out shows up on its own).
    pub listed_at: Option<Instant>,
}

pub struct App {
    pub icons: Icons,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ed: Option<Editor>,
    pub player: PlayerView,
    pub home: HomeState,
    pub modal: Modal,
    pub toast: Option<(String, Instant)>,
    pub claude_seen: Option<u64>,
    pub cancel_import: Arc<AtomicBool>,
    /// Stops the open project's proxy encoding (set when it closes).
    pub cancel_proxies: Arc<AtomicBool>,
    pub cancel_export: Arc<AtomicBool>,
    last_poll: Instant,
    sug_mtime: Option<std::time::SystemTime>,
    /// sync.json, which the CLI and Claude rewrite when they sync or place a take.
    pub(crate) sync_mtime: Option<std::time::SystemTime>,
    seen_mtime: Option<std::time::SystemTime>,
    _menu: Option<menu::AppMenu>,
    pub app_icon: Option<egui::TextureHandle>,
    pub pending_export: bool,
    pub pending_home: bool,
    pub thumb_budget: u32,
    shot_key: String,
    shot_at: Option<Instant>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        native::trim_edit_menu();
        let (tx, rx) = channel();
        let mut app = Self {
            icons: Icons::new(&cc.egui_ctx),
            tx,
            rx,
            ed: None,
            player: PlayerView::new(),
            home: HomeState { models: Vec::new(), model_idx: 0, projects: Vec::new(), drag_over: false, model_open: false, model_dl: None, staged: Vec::new(), transcribe: true, listed_at: None },
            modal: Modal::None,
            toast: None,
            claude_seen: None,
            cancel_import: Arc::new(AtomicBool::new(false)),
            cancel_proxies: Arc::new(AtomicBool::new(false)),
            cancel_export: Arc::new(AtomicBool::new(false)),
            last_poll: Instant::now(),
            sug_mtime: None,
            sync_mtime: None,
            seen_mtime: None,
            _menu: menu::install(&cc.egui_ctx),
            app_icon: None,
            pending_export: false,
            pending_home: false,
            thumb_budget: 0,
            shot_key: String::new(),
            shot_at: None,
        };
        if let Ok(img) = image::load_from_memory(include_bytes!("../icons/icon.png")) {
            let rgba = img.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            app.app_icon = Some(cc.egui_ctx.load_texture("app-icon", ci, egui::TextureOptions::LINEAR));
        }
        app.refresh_home();
        app
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn refresh_home(&mut self) {
        self.home.models = whisper::MODELS.iter().map(|(id, label, _, size)| ModelInfo { id, label, mb: size / 1_000_000, present: whisper::model_present(id) }).collect();
        // a model that is already on this Mac is the better default
        if self.home.models.get(self.home.model_idx).map_or(false, |m| !m.present) {
            if let Some(i) = self.home.models.iter().position(|m| m.present) {
                self.home.model_idx = i;
            }
        }
        self.home.projects = store::list();
        self.home.listed_at = Some(Instant::now());
    }

    pub fn mcp_path() -> String {
        let exe = std::env::current_exe().unwrap_or_default();
        exe.parent().map(|d| d.join("stagehand-mcp")).unwrap_or_default().to_string_lossy().into_owned()
    }

    // ───────── projects
    pub fn open_project(&mut self, ctx: &egui::Context, dir: PathBuf) {
        let mut project = match store::load_project(&dir) {
            Ok(p) => p,
            Err(e) => return self.toast(e),
        };
        // files on a drive that is not connected: say which drive rather than asking for each file
        let all_paths: Vec<String> = project.angles.iter().map(|a| a.path.clone()).chain(project.master.iter().map(|m| m.path.clone())).collect();
        if let Some(vol) = all_paths.iter().find_map(|p| store::missing_volume(Path::new(p))) {
            return self.toast(format!("Connect the drive “{vol}”: this project's footage is on it"));
        }
        // files that moved: ask once, then look for the rest in the folders already chosen
        let mut hints: Vec<PathBuf> = Vec::new();
        let find = |hints: &[PathBuf], old: &str| -> Option<String> {
            let name = Path::new(old).file_name()?;
            hints.iter().map(|h| h.join(name)).find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned())
        };
        let mut relinked = 0;
        for i in 0..project.angles.len() {
            if !Path::new(&project.angles[i].path).exists() {
                if let Some(p) = find(&hints, &project.angles[i].path) {
                    project.angles[i].path = p;
                    relinked += 1;
                    continue;
                }
                self.toast(format!("“{}” moved. Choose it again.", project.angles[i].name));
                let Some(p) = rfd::FileDialog::new().add_filter("Video", &["mp4", "mov", "m4v"]).pick_file() else { return };
                if let Some(d) = p.parent() {
                    hints.push(d.to_path_buf());
                }
                let p = p.to_string_lossy().into_owned();
                if native::probe(&p).is_err() {
                    return self.toast("That file could not be read");
                }
                project.angles[i].path = p;
            }
        }
        if let Some(m) = project.master.as_mut() {
            if !Path::new(&m.path).exists() {
                if let Some(p) = find(&hints, &m.path) {
                    m.path = p;
                    relinked += 1;
                } else {
                    self.toast("The song moved. Choose it again.");
                    let Some(p) = rfd::FileDialog::new().add_filter("Song", &["wav", "aif", "aiff", "flac", "mp3", "m4a"]).pick_file() else { return };
                    m.path = p.to_string_lossy().into_owned();
                }
            }
        }
        if relinked > 0 {
            self.toast(format!("Found {relinked} more moved file{} in the same folder", if relinked == 1 { "" } else { "s" }));
        }
        let _ = store::save_project(&dir, &project);
        let words = if project.transcribed { store::load_transcript(&dir).map(|t| t.words).unwrap_or_default() } else { Vec::new() };
        let waves = project.angles.iter().map(|a| store::load_wave(&dir, &a.id)).collect();
        store::mark_current(&dir);
        let mut ed = Editor::new(dir.clone(), project, words, waves);
        ed.master_wave = store::load_wave(&dir, engine::MASTER_WAVE);
        ed.detected_beats = stagehand_core::master_project::load_detected_beats(&dir);
        ed.refresh_beats();
        ed.sections = stagehand_core::sections::load(&dir);
        ed.proxy_files = engine::ready_proxies(&dir, &ed.project);
        self.player.close();
        self.cancel_proxies.store(true, Ordering::Relaxed);
        self.ed = Some(ed);
        self.ensure_proxies(ctx);
        self.sug_mtime = None;
        self.sync_mtime = std::fs::metadata(stagehand_core::master_project::report_file(&dir)).and_then(|m| m.modified()).ok();
        self.poll_files();
        if let Some((t, _)) = store::read_mcp_seen() {
            self.claude_seen = Some(t);
        }
        ctx.request_repaint();
    }

    /// Make 720p proxies in the background for takes bigger than that which have none yet.
    pub fn ensure_proxies(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.proxies.is_some() {
            return;
        }
        let need: Vec<_> = ed.project.angles.iter().filter(|a| engine::wants_proxy(a) && !engine::proxy_file(&ed.dir, a).exists()).cloned().collect();
        if need.is_empty() {
            return;
        }
        ed.proxies = Some(0.0);
        // a fresh flag per run, so stopping an old project's run cannot stop this one
        self.cancel_proxies = Arc::new(AtomicBool::new(false));
        let (cancel, dir) = (self.cancel_proxies.clone(), ed.dir.clone());
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let d = dir.to_string_lossy().to_string();
            let send = |pct: f64| {
                let _ = tx.send(Msg::Import(json!({"dir": d, "stage": "proxies", "pct": pct})));
                c2.request_repaint();
            };
            let last = std::sync::atomic::AtomicI64::new(-1);
            let r = engine::make_proxies(&dir, &need, false, &|p| {
                // a proxy is ready each time a whole take is done: report often enough to pick it up
                if last.swap(p as i64, Ordering::Relaxed) != p as i64 {
                    send(p.min(99.0));
                }
                cancel.load(Ordering::Relaxed)
            });
            if r.is_ok() || !cancel.load(Ordering::Relaxed) {
                send(100.0);
            }
        });
    }

    pub fn close_project(&mut self) {
        self.cancel_proxies.store(true, Ordering::Relaxed);
        if let Some(ed) = &mut self.ed {
            ed.save();
        }
        self.player.close();
        self.ed = None;
        self.refresh_home();
    }

    /// Re-read what the pipeline wrote (cameras, offsets, waveforms, transcript) into the open project.
    fn reload_from_disk(&mut self, with_words: bool) {
        let Some(ed) = &mut self.ed else { return };
        let Ok(p) = store::load_project(&ed.dir) else { return };
        let dir = ed.dir.clone();
        let waves = p.angles.iter().map(|a| store::load_wave(&dir, &a.id)).collect();
        ed.commit(|cur| *cur = p);
        ed.waves = waves;
        ed.master_wave = store::load_wave(&dir, engine::MASTER_WAVE);
        ed.detected_beats = stagehand_core::master_project::load_detected_beats(&dir);
        ed.refresh_beats();
        ed.sections = stagehand_core::sections::load(&dir);
        ed.proxy_files = engine::ready_proxies(&dir, &ed.project);
        ed.thumb_miss.clear();
        if with_words {
            if let Ok(t) = store::load_transcript(&dir) {
                ed.set_words(t.words);
            }
        }
        ed.save();
    }

    // ───────── import
    pub fn start_import(&mut self, ctx: &egui::Context, paths: Vec<String>) {
        let (songs, takes): (Vec<String>, Vec<String>) = paths.iter().cloned().partition(|p| engine::is_audio_file(p));
        if songs.len() > 1 {
            return self.toast("Add one song only: the mastered track everything syncs to");
        }
        if let Some(song) = songs.first() {
            return self.start_music_import(ctx, song.clone(), takes);
        }
        let model = self.home.models[self.home.model_idx].id.to_string();
        let transcribe = self.home.transcribe;
        let (dir, _) = match engine::create_project(&paths) {
            Ok(r) => r,
            Err(e) => return self.toast(e),
        };
        self.cancel_import.store(false, Ordering::Relaxed);
        let cancel = self.cancel_import.clone();
        let tx = self.tx.clone();
        let c2 = ctx.clone();
        let emit: Emit = Arc::new(move |_name: &str, v: Value| {
            let _ = tx.send(Msg::Import(v));
            c2.request_repaint();
        });
        let d2 = dir.clone();
        std::thread::spawn(move || {
            if let Err(e) = engine::run_pipeline(&d2, &engine::ImportOpts { model, language: "en".into(), transcribe }, &emit, &cancel) {
                emit("import-progress", json!({"dir": d2.to_string_lossy(), "stage": "error", "pct": 0, "error": e}));
            }
        });
        let stages = vec![("audio".to_string(), "Listening to each camera".to_string(), 0.0, false), ("sync".into(), "Lining the cameras up by sound".into(), 0.0, false)];
        self.modal = Modal::Import { dir: dir.to_string_lossy().into_owned(), stages };
        self.home.staged.clear();
    }

    /// A music project: the song is the clock and the sound; every take is synced to it.
    fn start_music_import(&mut self, ctx: &egui::Context, song: String, takes: Vec<String>) {
        if takes.is_empty() {
            return self.toast("Add the camera takes too");
        }
        let (dir, _) = match engine::create_music_project(&song, &takes) {
            Ok(r) => r,
            Err(e) => return self.toast(e),
        };
        self.cancel_import.store(false, Ordering::Relaxed);
        let cancel = self.cancel_import.clone();
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        let emit: Emit = Arc::new(move |_name: &str, v: Value| {
            let _ = tx.send(Msg::Import(v));
            c2.request_repaint();
        });
        let d2 = dir.clone();
        std::thread::spawn(move || {
            if let Err(e) = engine::run_music_pipeline(&d2, &emit, &cancel) {
                emit("import-progress", json!({"dir": d2.to_string_lossy(), "stage": "error", "pct": 0, "error": e}));
            }
        });
        let stages = vec![("sync".to_string(), "Syncing every take to the song".to_string(), 0.0, false)];
        self.modal = Modal::Import { dir: dir.to_string_lossy().into_owned(), stages };
        self.home.staged.clear();
    }

    /// Add camera files to the open project.
    pub fn add_cameras(&mut self, ctx: &egui::Context, paths: Vec<String>) {
        let Some(ed) = &mut self.ed else { return };
        if ed.syncing.is_some() {
            return self.toast("Still lining up the last cameras");
        }
        ed.save();
        ed.syncing = Some(0.0);
        let dir = ed.dir.clone();
        self.cancel_import.store(false, Ordering::Relaxed);
        let cancel = self.cancel_import.clone();
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        let emit: Emit = Arc::new(move |_n: &str, v: Value| {
            let _ = tx.send(Msg::Import(v));
            c2.request_repaint();
        });
        std::thread::spawn(move || {
            if let Err(e) = engine::add_angles(&dir, &paths, &emit, &cancel) {
                emit("import-progress", json!({"dir": dir.to_string_lossy(), "stage": "error", "pct": 0, "error": e}));
            }
        });
    }

    /// Line the cameras up again.
    pub fn resync(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.syncing.is_some() {
            return;
        }
        ed.save();
        ed.syncing = Some(0.0);
        let dir = ed.dir.clone();
        self.cancel_import.store(false, Ordering::Relaxed);
        let cancel = self.cancel_import.clone();
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        let emit: Emit = Arc::new(move |_n: &str, v: Value| {
            let _ = tx.send(Msg::Import(v));
            c2.request_repaint();
        });
        std::thread::spawn(move || {
            if let Err(e) = engine::resync(&dir, &emit, &cancel) {
                emit("import-progress", json!({"dir": dir.to_string_lossy(), "stage": "error", "pct": 0, "error": e}));
            }
        });
    }

    /// Run speech recognition on a project that skipped it.
    pub fn transcribe_now(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.transcribing.is_some() {
            return;
        }
        let model = self.home.models.get(self.home.model_idx).map_or("base.en", |m| m.id).to_string();
        ed.transcribing = Some(("Reading audio".into(), 0.0));
        ed.save();
        let dir = ed.dir.clone();
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        let emit: Emit = Arc::new(move |_n: &str, v: Value| {
            let _ = tx.send(Msg::Import(v));
            c2.request_repaint();
        });
        std::thread::spawn(move || {
            if let Err(e) = engine::transcribe_project(&dir, &model, &emit) {
                emit("import-progress", json!({"dir": dir.to_string_lossy(), "stage": "error", "pct": 0, "error": e}));
            }
        });
    }

    fn on_import(&mut self, ctx: &egui::Context, v: Value) {
        let dir = v["dir"].as_str().unwrap_or("").to_string();
        let stage = v["stage"].as_str().unwrap_or("").to_string();
        let pct = v["pct"].as_f64().unwrap_or(0.0) as f32;
        if let Modal::Import { dir: d, stages } = &mut self.modal {
            if *d == dir {
                if let Some(s) = stages.iter_mut().find(|s| s.0 == stage) {
                    s.2 = pct;
                    s.3 = true;
                    if stage == "sync" {
                        if let Some(a) = stages.iter_mut().find(|s| s.0 == "audio") {
                            a.2 = 100.0;
                        }
                    }
                }
                match stage.as_str() {
                    "ready" => {
                        let d = PathBuf::from(&dir);
                        self.modal = Modal::None;
                        self.open_project(ctx, d);
                        if let Some(ed) = &mut self.ed {
                            ed.previews = Some(0.0);
                            let music = ed.project.has_master();
                            ed.transcribing = if self.home.transcribe && !music { Some(("Starting".into(), 0.0)) } else { None };
                        }
                        return;
                    }
                    "error" => {
                        self.modal = Modal::None;
                        self.toast(format!("Import failed: {}", v["error"].as_str().unwrap_or("unknown error")));
                        self.refresh_home();
                        return;
                    }
                    _ => {}
                }
                return;
            }
        }
        let Some(ed) = &mut self.ed else { return };
        if ed.dir.to_string_lossy() != dir {
            return;
        }
        match stage.as_str() {
            "audio" => ed.syncing = Some(pct / 2.0).filter(|_| ed.syncing.is_some()),
            "sync" => ed.syncing = Some(50.0 + pct / 2.0).filter(|_| ed.syncing.is_some()),
            "synced" => {
                ed.syncing = None;
                self.reload_from_disk(true);
                // new takes may need proxies
                self.ensure_proxies(ctx);
                let msg = match &self.ed {
                    Some(ed) if ed.project.has_master() => {
                        let hidden = ed.project.angles.iter().filter(|a| !a.sync_status.usable()).count();
                        if hidden == 0 { "Every take synced to the song".to_string() } else { format!("Synced to the song. {hidden} take(s) need a look in the Sync tab") }
                    }
                    _ => "Cameras lined up".to_string(),
                };
                self.sync_mtime = self.ed.as_ref().and_then(|ed| std::fs::metadata(stagehand_core::master_project::report_file(&ed.dir)).and_then(|m| m.modified()).ok());
                self.toast(msg);
            }
            "proxies" => {
                ed.proxies = if pct >= 100.0 { None } else { Some(pct) };
                ed.proxy_files = engine::ready_proxies(&ed.dir, &ed.project);
                if pct >= 100.0 {
                    let n = ed.proxy_files.iter().filter(|p| p.is_some()).count();
                    if n > 0 {
                        self.toast(format!("720p proxies ready for {n} take(s). Export still uses the originals"));
                    }
                }
            }
            "previews" => {
                ed.previews = if pct >= 100.0 { None } else { Some(pct) };
                if pct >= 100.0 {
                    ed.thumb_miss.clear();
                }
            }
            "model" => {
                if ed.transcribing.is_some() {
                    ed.transcribing = Some(("Downloading model".into(), pct));
                }
            }
            "transcribe" => ed.transcribing = Some(("Transcribing".into(), pct)),
            "transcribed" => {
                ed.transcribing = None;
                if let Ok(p) = store::load_project(&ed.dir) {
                    ed.project.transcribed = p.transcribed;
                    ed.project.model = p.model;
                }
                if let Ok(t) = store::load_transcript(&ed.dir) {
                    ed.set_words(t.words);
                }
                self.toast("Transcript ready for Claude");
            }
            "error" => {
                ed.syncing = None;
                ed.transcribing = None;
                self.toast(format!("Failed: {}", v["error"].as_str().unwrap_or("unknown error")));
            }
            _ => {}
        }
    }

    // ───────── edit operations
    pub fn split_here(&mut self) {
        let Some(ed) = &mut self.ed else { return };
        let t = ed.t as u64;
        if ed.project.seg_at(t).is_none() {
            return;
        }
        let mut at = None;
        ed.commit(|p| at = p.split_at(t));
        if let Some(i) = at {
            ed.sel = Some(i);
        }
    }

    pub fn delete_selected(&mut self) {
        let Some(ed) = &mut self.ed else { return };
        if ed.project.grouped() {
            // camera groups: the shot before takes over at the level being edited
            let (Some(i), Some(s)) = (ed.sel, ed.sel_shot()) else { return };
            let level = ed.level();
            ed.commit(|p| p.heal_shot(level, i));
            ed.sel = ed.project.shot_at(level, s.start_ms);
            return;
        }
        let Some(s) = ed.sel_seg() else { return };
        let keep = ed.sel;
        if ed.project.has_master() {
            // the song is the clock: removing a shot hands its time to the shot before it
            let Some(i) = ed.sel else { return };
            ed.commit(|p| p.heal(i));
            ed.sel = ed.project.seg_at(s.start_ms);
            return;
        }
        ed.commit(|p| p.delete_range(s.start_ms, s.end_ms));
        ed.sel = keep.map(|i| i.min(ed.project.segs.len().saturating_sub(1))).filter(|_| !ed.project.segs.is_empty());
    }

    /// Switch the viewer between the edit and the angle viewer (every take at once).
    pub fn toggle_angles(&mut self) {
        let Some(ed) = &self.ed else { return };
        if !ed.project.has_master() {
            return self.toast("The angle viewer is for music projects (a song plus takes)");
        }
        self.player.grid = !self.player.grid;
    }

    /// Number key `k` (0-based): cut to the k-th choice at the current level (a camera, or with
    /// camera groups a group or a loose camera on the whole song, a group's camera inside it).
    pub fn cut_key(&mut self, k: usize) {
        let Some(ed) = &self.ed else { return };
        if !ed.project.grouped() {
            return self.cut_to(k);
        }
        if let Some(&p) = ed.choices().get(k) {
            self.cut_to_pick(p);
        }
    }

    /// Camera groups: show `pick` from the playhead to the end of the shot it is in, at the
    /// level being edited.
    pub fn cut_to_pick(&mut self, pick: stagehand_core::project::Pick) {
        let Some(ed) = &mut self.ed else { return };
        let level = ed.level();
        let t = ed.t as u64;
        let shots = ed.shots();
        let Some(i) = ed.project.shot_at(level, t) else { return };
        let s = shots[i];
        if s.pick == pick {
            return;
        }
        let from = if t < s.start_ms + 150 { s.start_ms } else { t };
        ed.commit(|p| p.set_shot(level, from, s.end_ms, pick));
        ed.sel = ed.project.shot_at(level, from);
    }

    /// Camera groups: edit inside group `g` (its own cut).
    pub fn open_group(&mut self, g: usize) {
        let Some(ed) = &mut self.ed else { return };
        if !ed.project.grouped() || g >= ed.project.groups.len() {
            return;
        }
        ed.level = stagehand_core::project::Level::Group(g);
        ed.sel = ed.shot_at_playhead();
    }

    /// Camera groups: back to cutting the whole song.
    pub fn close_group(&mut self) {
        let Some(ed) = &mut self.ed else { return };
        ed.level = stagehand_core::project::Level::Song;
        ed.sel = ed.shot_at_playhead();
    }

    /// Show `angle` from the playhead to the end of the shot it is in.
    pub fn cut_to(&mut self, angle: usize) {
        let Some(ed) = &mut self.ed else { return };
        if angle >= ed.project.angles.len() {
            return;
        }
        let t = ed.t as u64;
        let Some(i) = ed.project.seg_at(t) else { return };
        let end = ed.project.segs[i].end_ms;
        if ed.project.segs[i].angle == angle {
            return;
        }
        // a cut right at the start of a shot just re-labels the whole shot
        let from = if t < ed.project.segs[i].start_ms + 150 { ed.project.segs[i].start_ms } else { t };
        ed.commit(|p| p.assign(from, end, angle));
        ed.sel = ed.project.seg_at(from);
    }

    pub fn run_autocut(&mut self) {
        let Some(ed) = &mut self.ed else { return };
        if ed.project.grouped() {
            let Some(beats) = ed.beats.clone() else { return self.toast("The song's beats are not analysed yet: Sync again first") };
            let level = ed.level();
            let bars = ed.bars_per_shot.round().max(1.0) as usize;
            let mut ok = false;
            let secs = ed.sections.as_ref().map(|s| s.sections.clone()).unwrap_or_default();
            ed.commit(|p| ok = p.bar_cut(level, &beats, bars, &secs));
            if !ok {
                return self.toast("No synced takes to cut between");
            }
            ed.sel = Some(0);
            let n = ed.shots().len();
            let what = match level {
                stagehand_core::project::Level::Group(g) => format!("Cut inside {}", ed.project.groups[g].name),
                _ => "Cut between the groups".to_string(),
            };
            let how = if secs.is_empty() { "on the bar lines" } else { "by song section" };
            return self.toast(format!("{what} {how}: {n} shots"));
        }
        if ed.project.has_master() {
            // music: cut on bar lines, rotating through the takes that cover each stretch
            let Some(beats) = ed.beats.clone() else { return self.toast("The song's beats are not analysed yet: Sync again first") };
            let secs = ed.sections.as_ref().map(|s| s.sections.clone()).unwrap_or_default();
            let sw = stagehand_core::beats::first_cut(&ed.project, &beats, ed.bars_per_shot.round().max(1.0) as usize, &secs);
            if sw.is_empty() {
                return self.toast("No synced takes to cut between");
            }
            ed.commit(|p| {
                // transitions on cuts that survive at the same (frame-snapped) time are kept; the
                // project default applies to the new cuts
                let kept = p.transitions.clone();
                p.from_switches(&sw, &[]);
                p.snap_to_frames(stagehand_core::timebase::project_fps(p));
                p.keep_transitions_from(&kept);
            });
            ed.sel = Some(0);
            let n = ed.project.segs.len();
            let how = if secs.is_empty() { "on the bar lines" } else { "by song section" };
            return self.toast(format!("Cut {how}: {n} shots at {:.0} BPM", beats.bpm));
        }
        let o = autocut::Opts { min_ms: (ed.min_shot_s * 1000.0) as u64, max_ms: (ed.max_shot_s * 1000.0) as u64, angles: Vec::new() };
        let total = ed.project.timeline_len();
        let sents = if ed.sents.is_empty() {
            (1..total / 2500).map(|i| stagehand_core::transcript::Sentence { w0: 0, w1: 0, t0: (i * 2500) as u32, t1: (i * 2500 + 2000) as u32 }).collect()
        } else {
            ed.sents.clone()
        };
        let spans: Vec<(u64, u64)> = ed.project.angles.iter().map(|a| a.span()).collect();
        let sw = autocut::plan(&sents, total, &spans, &o);
        // keep the sections the user already cut out
        let gaps = removed_gaps(&ed.project);
        ed.commit(|p| p.from_switches(&sw, &gaps));
        ed.sel = Some(0);
        let n = ed.project.segs.len();
        self.toast(format!("Auto-cut made {n} shots"));
    }

    pub fn run_silences(&mut self) {
        let Some(ed) = &mut self.ed else { return };
        if ed.project.has_master() {
            return self.toast("Music projects never remove time: the song sets the length");
        }
        let a = &ed.project.angles[ed.project.audio.min(ed.project.angles.len() - 1)];
        let Some(wave) = ed.waves.get(ed.project.audio).and_then(|w| w.as_ref()) else { return self.toast("The audio is not analysed yet") };
        let found = autocut::silences(wave, store::WAVE_STEP_MS, ed.silence_ms as u64);
        if found.is_empty() {
            return self.toast("No pauses that long");
        }
        let off = a.offset_ms.max(0) as u64;
        let n = found.len();
        let total: u64 = found.iter().map(|f| f.1 - f.0).sum();
        ed.commit(|p| {
            for &(s, e) in found.iter().rev() {
                p.delete_range(off + s, off + e);
            }
        });
        self.toast(format!("Removed {n} pauses ({:.1}s)", total as f64 / 1000.0));
    }

    // ───────── export
    pub fn run_export(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.export.running {
            return;
        }
        if ed.project.segs.is_empty() {
            return self.toast("The edit is empty");
        }
        ed.save();
        ed.export = ExportState { running: true, ..Default::default() };
        ed.tab = Tab::Export;
        self.cancel_export.store(false, Ordering::Relaxed);
        let cancel = self.cancel_export.clone();
        let project = ed.project.clone();
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let last = std::sync::atomic::AtomicI64::new(-1);
            let send = |v: Value| {
                let _ = tx.send(Msg::Export(v));
                c2.request_repaint();
            };
            let r = engine::export_edit(&project, &|p| {
                let q = p as i64;
                if last.swap(q, Ordering::Relaxed) != q {
                    send(json!({"state": "running", "pct": p}));
                }
                cancel.load(Ordering::Relaxed)
            });
            match r {
                Ok(path) => send(json!({"state": "done", "pct": 100.0, "path": path})),
                Err(e) => send(json!({"state": if e == "cancelled" { "cancelled" } else { "error" }, "error": e})),
            }
        });
    }

    // ───────── Claude's edits and notes
    fn poll_files(&mut self) {
        let mut toast = None;
        let Some(ed) = &mut self.ed else { return };
        let m = std::fs::metadata(ed.dir.join("suggestions.json")).and_then(|m| m.modified()).ok();
        if m != self.sug_mtime {
            self.sug_mtime = m;
            let mut sug = store::load_suggestion(&ed.dir);
            if sug.rev > ed.project.applied_rev && !sug.segs.is_empty() {
                let n = sug.segs.len();
                let note = std::mem::take(&mut sug.note);
                // camera groups and transitions come with the shots (one undo step); an older
                // writer sends no transitions, so the project's own stay where their cut survives
                ed.commit(|p| store::apply_suggestion(p, sug));
                ed.sel = Some(0);
                ed.save();
                let note = if note.is_empty() { "Claude updated the edit".to_string() } else { note };
                toast = Some(format!("{note}: {n} shots (⌘Z to undo)"));
            }
        }
        // the CLI or Claude synced or placed a take: take their project.json
        let sm = std::fs::metadata(stagehand_core::master_project::report_file(&ed.dir)).and_then(|m| m.modified()).ok();
        let mut sync_changed = false;
        if sm != self.sync_mtime {
            self.sync_mtime = sm;
            sync_changed = ed.syncing.is_none() && sm.is_some();
        }
        // camera notes Claude left
        let notes = ed.dir.join("notes.json");
        if let Ok(b) = std::fs::read(&notes) {
            if let Ok(map) = serde_json::from_slice::<serde_json::Map<String, Value>>(&b) {
                for a in &mut ed.project.angles {
                    if let Some(n) = map.get(&a.id).and_then(Value::as_str) {
                        a.note = n.to_string();
                    }
                }
                ed.save();
            }
            let _ = std::fs::remove_file(&notes);
        }
        if let Some(t) = toast {
            self.toast(t);
        }
        if sync_changed {
            self.reload_from_disk(false);
            self.toast("Sync updated from outside the app (⌘Z to undo)");
        }
    }

    // ───────── thumbnails
    /// A preview still of camera `angle` at timeline time `t` (loaded lazily, a few per frame).
    pub fn thumb(&mut self, ctx: &egui::Context, angle: usize, t: u64) -> Option<egui::TextureId> {
        let ed = self.ed.as_mut()?;
        let a = ed.project.angles.get(angle)?;
        let idx = (a.src_ms(t).min(a.duration_ms) + store::THUMB_STEP_MS / 2) / store::THUMB_STEP_MS;
        let key = (a.id.clone(), idx);
        if let Some(tex) = ed.thumbs.get(&key) {
            return Some(tex.id());
        }
        if ed.thumb_miss.contains(&key) || self.thumb_budget == 0 {
            return None;
        }
        self.thumb_budget -= 1;
        let path = store::thumb_path(&ed.dir, &a.id, idx);
        match image::open(&path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                let tex = ctx.load_texture(format!("th-{}-{}", key.0, key.1), ci, egui::TextureOptions::LINEAR);
                let id = tex.id();
                ed.thumbs.insert(key, tex);
                Some(id)
            }
            Err(_) => {
                // not written yet (previews still building): try again when they finish
                if ed.previews.is_none() {
                    ed.thumb_miss.insert(key);
                }
                None
            }
        }
    }

    pub fn finish_quit(&mut self, ctx: &egui::Context) {
        if let Some(ed) = &mut self.ed {
            ed.save();
        }
        self.player.pause();
        ALLOW_CLOSE.store(true, Ordering::SeqCst);
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// The stretches inside the footage that the user has cut out of the edit.
pub fn removed_gaps(p: &stagehand_core::project::Project) -> Vec<(u64, u64)> {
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

pub static ALLOW_CLOSE: AtomicBool = AtomicBool::new(false);

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::BG.to_normalized_gamma_f32()
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.thumb_budget = 6;
        // messages from worker threads
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Import(v) => self.on_import(ctx, v),
                Msg::Export(v) => {
                    if let Some(ed) = &mut self.ed {
                        let st = v["state"].as_str().unwrap_or("");
                        match st {
                            "running" => ed.export.pct = v["pct"].as_f64().unwrap_or(0.0) as f32,
                            "done" => {
                                ed.export.running = false;
                                ed.export.pct = 100.0;
                                ed.export.path = v["path"].as_str().map(String::from);
                                self.toast("Exported");
                            }
                            "cancelled" => ed.export.running = false,
                            _ => {
                                ed.export.running = false;
                                ed.export.error = v["error"].as_str().map(String::from);
                            }
                        }
                    }
                }
                Msg::Sections(dir, r) => self.on_sections(dir, r),
                Msg::AiCut(dir, r) => self.on_ai_cut(dir, r),
                Msg::ModelProgress(p) => self.home.model_dl = Some(p),
                Msg::ModelDone(r) => {
                    self.home.model_dl = None;
                    if let Err(e) = r {
                        self.toast(format!("Download failed: {e}"));
                    }
                    self.refresh_home();
                }
            }
        }
        for id in menu::take() {
            if id == "app.quit" {
                self.finish_quit(ctx);
            }
        }
        // window close button
        if ctx.input(|i| i.viewport().close_requested()) && !ALLOW_CLOSE.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.finish_quit(ctx);
        }
        // F12 saves a screenshot of the window (used for the docs and the website)
        let mut want_shot = ctx.input(|i| i.key_pressed(Key::F12));
        // STAGEHAND_AUTO_SHOT=1 also saves one whenever the open tab changes (for scripted doc screenshots)
        if std::env::var("STAGEHAND_AUTO_SHOT").is_ok() {
            let key = self.ed.as_ref().map_or("home".to_string(), |e| format!("{:?}", e.tab));
            if key != self.shot_key {
                self.shot_key = key;
                self.shot_at = Some(Instant::now() + Duration::from_millis(1800));
            }
            if self.shot_at.map_or(false, |t| Instant::now() >= t) {
                self.shot_at = None;
                want_shot = true;
            }
        }
        if want_shot {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let shots: Vec<Arc<egui::ColorImage>> = ctx.input(|i| i.raw.events.iter().filter_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }).collect());
        for img in shots {
            let dir = std::env::var("HOME").map(|h| format!("{h}/Pictures")).unwrap_or_else(|_| ".".into());
            let path = format!("{dir}/Stagehand-{}.png", now_ms());
            let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if image::save_buffer(&path, &rgba, img.width() as u32, img.height() as u32, image::ColorType::Rgba8).is_ok() {
                self.toast(format!("Saved {path}"));
            }
        }
        // home: notice drives coming and going
        if self.ed.is_none() && self.home.listed_at.map_or(true, |t| t.elapsed() > Duration::from_secs(3)) {
            self.home.projects = store::list();
            self.home.listed_at = Some(Instant::now());
            ctx.request_repaint_after(Duration::from_secs(3));
        }
        // dropped files
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        self.home.drag_over = hovering;
        let dropped: Vec<String> = ctx
            .input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>())
            .into_iter()
            .filter(|p| matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("mp4" | "mov" | "m4v")) || engine::is_audio_file(&p.to_string_lossy()))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let any_dropped = ctx.input(|i| !i.raw.dropped_files.is_empty());
        if matches!(self.modal, Modal::None) && any_dropped {
            if dropped.is_empty() {
                self.toast("Drop MP4 or MOV camera files, and optionally one song (WAV, AIFF, FLAC, MP3, M4A)");
            } else if self.ed.is_none() {
                for d in dropped {
                    if !self.home.staged.contains(&d) {
                        self.home.staged.push(d);
                    }
                }
            } else if dropped.iter().any(|d| engine::is_audio_file(d)) {
                self.toast("A song is set when the project is made. Drop camera files to add takes.");
            } else {
                self.add_cameras(ctx, dropped);
            }
        }
        // file watcher for Claude's edits + heartbeat
        if self.last_poll.elapsed() > Duration::from_millis(400) {
            self.last_poll = Instant::now();
            self.poll_files();
            let m = std::fs::metadata(store::home().join("mcp-seen")).and_then(|m| m.modified()).ok();
            if m != self.seen_mtime {
                self.seen_mtime = m;
                if let Some((t, _)) = store::read_mcp_seen() {
                    self.claude_seen = Some(t);
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(400));
        if let Some(ed) = &mut self.ed {
            ed.tick_save();
        }

        {
            let full = root.max_rect();
            root.painter().rect_filled(full, 0.0, theme::BG);
            if self.ed.is_some() {
                self.editor_ui(ctx, root, full);
            } else {
                self.home_ui(ctx, root, full);
            }
        }
        self.modal_ui(ctx);
        self.toast_ui(ctx);
        if std::mem::take(&mut self.pending_home) {
            self.close_project();
        }
        if std::mem::take(&mut self.pending_export) {
            self.run_export(ctx);
        }
        if self.ed.is_some() {
            self.keyboard(ctx);
        }
    }
}

impl App {
    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = &self.toast else { return };
        if at.elapsed() > Duration::from_millis(3200) {
            self.toast = None;
            return;
        }
        let screen = ctx.content_rect();
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("toast")));
        let w = p.layout_no_wrap(msg.clone(), theme::font(13.0), theme::TEXT).size().x + 32.0;
        let rect = egui::Rect::from_center_size(egui::pos2(screen.center().x, screen.bottom() - 48.0), egui::vec2(w.min(screen.width() * 0.7), 40.0));
        p.rect_filled(rect, theme::r(10), theme::RAISE);
        p.rect_stroke(rect, theme::r(10), egui::Stroke::new(1.0, theme::LINE2), egui::StrokeKind::Inside);
        p.text(rect.center(), egui::Align2::CENTER_CENTER, msg, theme::font(13.0), theme::TEXT);
        ctx.request_repaint_after(Duration::from_millis(200));
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if !matches!(self.modal, Modal::None) || ctx.egui_wants_keyboard_input() {
            return;
        }
        let cmd = ctx.input(|i| i.modifiers.command);
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        let pressed_shift = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, k));
        let pressed_alt = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, k));
        if cmd {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z)) {
                if let Some(ed) = &mut self.ed {
                    ed.redo();
                }
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Z)) {
                if let Some(ed) = &mut self.ed {
                    ed.undo();
                }
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::S)) {
                if let Some(ed) = &mut self.ed {
                    ed.save();
                }
                self.toast("Saved");
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::E)) {
                self.run_export(ctx);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::D)) {
                // duplicate nothing; reserved
            }
            return;
        }
        if pressed(Key::Space) {
            if let Some(ed) = &mut self.ed {
                self.player.toggle(ed);
            }
        }
        // step through shots
        if pressed(Key::ArrowDown) || pressed(Key::ArrowUp) || pressed(Key::J) || pressed(Key::K) {
            let dir = if ctx.input(|i| i.key_down(Key::ArrowUp) || i.key_down(Key::K)) { -1i32 } else { 1 };
            if let Some(ed) = &mut self.ed {
                let shots = ed.shots();
                let n = shots.len() as i32;
                if n > 0 {
                    let cur = ed.shot_at_playhead().or(ed.sel).unwrap_or(0) as i32;
                    let next = (cur + dir).clamp(0, n - 1) as usize;
                    ed.sel = Some(next);
                    let t = shots[next].start_ms as f64;
                    self.player.seek(ed, t);
                }
            }
        }
        let mut seek_by = 0.0;
        if pressed_shift(Key::ArrowRight) {
            seek_by = 5000.0;
        } else if pressed_alt(Key::ArrowRight) {
            seek_by = 33.3;
        } else if pressed(Key::ArrowRight) {
            seek_by = 1000.0;
        }
        if pressed_shift(Key::ArrowLeft) {
            seek_by = -5000.0;
        } else if pressed_alt(Key::ArrowLeft) {
            seek_by = -33.3;
        } else if pressed(Key::ArrowLeft) {
            seek_by = -1000.0;
        }
        if seek_by != 0.0 {
            if let Some(ed) = &mut self.ed {
                let t = ed.t + seek_by;
                self.player.seek(ed, t);
            }
        }
        if pressed(Key::Home) {
            if let Some(ed) = &mut self.ed {
                self.player.seek(ed, 0.0);
            }
        }
        if pressed(Key::End) {
            if let Some(ed) = &mut self.ed {
                let d = ed.duration();
                self.player.seek(ed, d - 100.0);
            }
        }
        if pressed(Key::S) {
            self.split_here();
        }
        if pressed(Key::A) {
            self.toggle_angles();
        }
        if pressed(Key::Backspace) || pressed(Key::Delete) {
            self.delete_selected();
        }
        if pressed(Key::L) {
            if let Some(ed) = &mut self.ed {
                ed.looping = !ed.looping;
            }
        }
        if pressed(Key::Enter) {
            // camera groups: step into the group on screen at the playhead
            if let Some(ed) = &self.ed {
                if ed.level() == stagehand_core::project::Level::Song {
                    if let Some(stagehand_core::project::Pick::Group(g)) = ed.project.pick_at(ed.t as u64).filter(|_| ed.project.grouped()) {
                        self.open_group(g);
                    }
                }
            }
        }
        if pressed(Key::Escape) {
            if self.ed.as_ref().map_or(false, |ed| ed.level() != stagehand_core::project::Level::Song) {
                self.close_group();
            }
        }
        if pressed(Key::Num1) {
            self.cut_key(0);
        }
        if pressed(Key::Num2) {
            self.cut_key(1);
        }
        if pressed(Key::Num3) {
            self.cut_key(2);
        }
        if pressed(Key::Num4) {
            self.cut_key(3);
        }
        if pressed(Key::Num5) {
            self.cut_key(4);
        }
        if pressed(Key::Num6) {
            self.cut_key(5);
        }
        if pressed(Key::Num7) {
            self.cut_key(6);
        }
        if pressed(Key::Num8) {
            self.cut_key(7);
        }
        if pressed(Key::Num9) {
            self.cut_key(8);
        }
        if pressed(Key::E) {
            if let Some(ed) = &mut self.ed {
                ed.tab = Tab::Edit;
            }
        }
        if pressed(Key::Y) {
            if let Some(ed) = &mut self.ed {
                ed.tab = Tab::Sync;
            }
        }
        if pressed(Key::X) {
            if let Some(ed) = &mut self.ed {
                ed.tab = Tab::Export;
            }
        }
        let _ = now_ms();
    }
}
