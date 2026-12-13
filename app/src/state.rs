//! The open project: the edit, the undo history, the timeline view and the background-job status.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::TextureHandle;
use stagehand_core::project::{Level, Pick, Plan, Project, Shot};
use stagehand_core::store;
use stagehand_core::transcript::{sentences, Sentence, Word};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Edit,
    Sync,
    Export,
}

#[derive(Default, Clone)]
pub struct ExportState {
    pub running: bool,
    pub pct: f32,
    pub path: Option<String>,
    pub error: Option<String>,
}

/// A drag on the timeline in progress.
#[derive(Clone, Debug)]
pub enum Drag {
    /// Dragging the edge between shot `i` and `i + 1` (or the end of the last shot): `start` is true for a shot's left edge.
    Edge { i: usize, start: bool },
    /// Painting a camera across a stretch of time.
    Paint { angle: usize, from: f64, to: f64 },
    Scrub,
    Pan,
}

pub struct Editor {
    pub dir: PathBuf,
    pub project: Project,
    pub words: Vec<Word>,
    pub sents: Vec<Sentence>,
    pub waves: Vec<Option<Vec<u8>>>,
    /// The song's waveform (music projects).
    pub master_wave: Option<Vec<u8>>,
    /// Playhead, ms on the timeline.
    pub t: f64,
    pub sel: Option<usize>,
    undo: Vec<Project>,
    redo: Vec<Project>,
    gesture: bool,
    pub plan: Plan,
    /// Bumped whenever the edit changes, so the player knows to rebuild.
    pub plan_rev: u64,
    save_due: Option<Instant>,
    pub saved_at: Option<Instant>,
    /// Timeline view: ms at the left edge of the lanes, and zoom.
    pub view_t0: f64,
    pub pps: f32,
    pub tab: Tab,
    pub tl_h: f32,
    pub thumbs: HashMap<(String, u64), TextureHandle>,
    pub thumb_miss: HashSet<(String, u64)>,
    pub previews: Option<f32>,
    /// 720p proxies being made: overall progress.
    pub proxies: Option<f32>,
    /// Play takes from their proxies while editing (export always uses the originals).
    pub use_proxies: bool,
    /// Per take: its proxy file, once ready.
    pub proxy_files: Vec<Option<String>>,
    pub transcribing: Option<(String, f32)>,
    pub syncing: Option<f32>,
    pub export: ExportState,
    pub drag: Option<Drag>,
    pub editing_title: Option<String>,
    pub rename: Option<(usize, String)>,
    pub min_shot_s: f32,
    /// Music projects: auto-cut changes shot every this many bars.
    pub bars_per_shot: f32,
    /// The song's beats as everything uses them (music projects): the user's tempo grid when the
    /// project has one, else what the beat tracker found. Kept in step by [`Editor::refresh_beats`].
    pub beats: Option<stagehand_core::beats::Beats>,
    /// What the beat tracker found on the last sync (`beats.json`), before any user tempo.
    pub detected_beats: Option<stagehand_core::beats::Beats>,
    /// The ruler and lanes show bars and beats (bar numbers, beat ticks, downbeats emphasised).
    pub show_beats: bool,
    /// The tempo being typed in the top bar.
    pub editing_bpm: Option<String>,
    /// A cut picked by its marker on the edit (timeline ms): the inspector's transition is for it
    /// while the selected shot contains it.
    pub sel_cut: Option<u64>,
    /// The song's sections (music projects), from Gemini or fixed by hand.
    pub sections: Option<stagehand_core::sections::Sections>,
    /// Gemini is listening to the song.
    pub finding_sections: bool,
    /// A section boundary being dragged on the ruler band: the section whose start moves.
    pub sec_drag: Option<usize>,
    /// The AI cut: the director's brief, and whether Gemini is planning.
    pub ai_brief: String,
    pub ai_cutting: bool,
    pub max_shot_s: f32,
    pub silence_ms: f32,
    pub follow: bool,
    pub looping: bool,
    /// Whether the first fit-to-window has happened.
    pub fitted: bool,
    /// Camera groups: the cut being edited (the whole song, or inside one group).
    pub level: Level,
    /// Group cards folded shut in the left panel.
    pub folded: HashSet<String>,
}

impl Editor {
    /// The proxies the preview should play from (none when switched off).
    pub fn preview_videos(&self) -> &[Option<String>] {
        if self.use_proxies { &self.proxy_files[..] } else { &[] }
    }

    pub fn new(dir: PathBuf, project: Project, words: Vec<Word>, waves: Vec<Option<Vec<u8>>>) -> Self {
        let sents = sentences(&words);
        let plan = project.plan();
        let mut e = Self {
            dir,
            project,
            words,
            sents,
            waves,
            master_wave: None,
            t: 0.0,
            sel: None,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: false,
            plan,
            plan_rev: 1,
            save_due: None,
            saved_at: None,
            view_t0: 0.0,
            pps: 20.0,
            tab: Tab::Edit,
            tl_h: 330.0,
            thumbs: HashMap::new(),
            thumb_miss: HashSet::new(),
            previews: None,
            proxies: None,
            use_proxies: true,
            proxy_files: Vec::new(),
            transcribing: None,
            syncing: None,
            export: ExportState::default(),
            drag: None,
            editing_title: None,
            rename: None,
            min_shot_s: 3.5,
            bars_per_shot: 2.0,
            beats: None,
            detected_beats: None,
            show_beats: false,
            editing_bpm: None,
            sel_cut: None,
            sections: None,
            finding_sections: false,
            sec_drag: None,
            ai_brief: String::new(),
            ai_cutting: false,
            max_shot_s: 9.0,
            silence_ms: 700.0,
            follow: true,
            looping: false,
            fitted: false,
            level: Level::Song,
            folded: HashSet::new(),
        };
        e.sel = if e.project.segs.is_empty() { None } else { Some(0) };
        e
    }

    // ───────── time helpers

    /// Length of the timeline.
    pub fn duration(&self) -> f64 {
        self.project.timeline_len() as f64
    }

    pub fn out_len(&self) -> f64 {
        self.plan.out_len as f64
    }

    /// What play covers (output ms): the start/end trim in music projects, else the whole edit.
    pub fn play_range(&self) -> stagehand_core::project::PlayRange {
        self.project.preview_range(self.plan.out_len)
    }

    pub fn sel_seg(&self) -> Option<stagehand_core::project::Seg> {
        self.sel.and_then(|i| self.project.segs.get(i).copied())
    }

    /// The shot under the playhead, if it is not in a removed gap.
    pub fn shot_at_playhead(&self) -> Option<usize> {
        if self.project.grouped() {
            return self.project.shot_at(self.level(), self.t as u64);
        }
        self.project.seg_at(self.t as u64)
    }

    /// The cut being edited (always the whole song without camera groups).
    pub fn level(&self) -> Level {
        self.project.level_ok(self.level)
    }

    /// The shots of the cut being edited.
    pub fn shots(&self) -> Vec<Shot> {
        self.project.shots(self.level())
    }

    pub fn sel_shot(&self) -> Option<Shot> {
        self.sel.and_then(|i| self.shots().get(i).copied())
    }

    /// What number keys 1–9 pick at the current level.
    pub fn choices(&self) -> Vec<Pick> {
        self.project.choices(self.level())
    }

    // ───────── editing

    fn push_undo(&mut self) {
        self.undo.push(self.project.clone());
        if self.undo.len() > 300 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Re-derive [`Editor::beats`] from the project's tempo (undo and redo included) and the
    /// detected beats.
    pub fn refresh_beats(&mut self) {
        let want = self.project.song_beats(self.detected_beats.clone());
        if want != self.beats {
            self.beats = want;
        }
    }

    /// Set the song's tempo grid (one undo step). `None` goes back to the detected bar lines.
    pub fn set_tempo(&mut self, tempo: Option<stagehand_core::beats::Tempo>) {
        let tempo = tempo.map(|t| t.clamped());
        if tempo == self.project.tempo {
            return;
        }
        self.commit(|p| p.tempo = tempo);
    }

    /// The cut the inspector's transition is for: a cut picked by its marker inside the selected
    /// shot, else the cut at the start of the selected shot.
    pub fn sel_transition_cut(&self) -> Option<u64> {
        let s = self.sel_shot()?;
        let p = &self.project;
        if let Some(t) = self.sel_cut.filter(|&t| t >= s.start_ms && t < s.end_ms && p.is_cut(t)) {
            return Some(t);
        }
        Some(s.start_ms).filter(|&t| p.is_cut(t))
    }

    fn changed(&mut self) {
        self.project.normalize();
        self.level = self.project.level_ok(self.level);
        let n = self.shots().len();
        if let Some(s) = self.sel {
            if s >= n {
                self.sel = n.checked_sub(1);
            }
        }
        self.plan = self.project.plan();
        self.refresh_beats();
        if !self.gesture {
            self.plan_rev += 1;
        }
        self.save_due = Some(Instant::now() + Duration::from_millis(500));
    }

    /// One undoable change.
    pub fn commit(&mut self, f: impl FnOnce(&mut Project)) {
        self.push_undo();
        f(&mut self.project);
        // music projects: every cut sits on a frame of the output
        if self.project.has_master() {
            let fps = stagehand_core::timebase::project_fps(&self.project);
            self.project.snap_to_frames(fps);
        }
        self.changed();
    }

    /// Start a drag: one undo step for all the changes until [`Editor::end_gesture`].
    pub fn begin_gesture(&mut self) {
        if !self.gesture {
            self.push_undo();
            self.gesture = true;
        }
    }
    /// A change inside a gesture. The player is told once, when the gesture ends.
    pub fn live(&mut self, f: impl FnOnce(&mut Project)) {
        f(&mut self.project);
        self.changed();
    }
    pub fn end_gesture(&mut self) {
        if self.gesture {
            self.gesture = false;
            // a drag that changed nothing should not leave an undo step
            if self.undo.last().map_or(false, |p| p.segs == self.project.segs && p.angles == self.project.angles && p.audio == self.project.audio && p.trim == self.project.trim) {
                self.undo.pop();
            }
            self.project.merge_adjacent();
            self.changed();
            self.plan_rev += 1;
        }
    }
    pub fn in_gesture(&self) -> bool {
        self.gesture
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.changed();
            self.plan_rev += 1;
        }
    }
    pub fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, p));
            self.changed();
            self.plan_rev += 1;
        }
    }

    // ───────── saving

    pub fn save(&mut self) {
        let _ = store::save_project(&self.dir, &self.project);
        self.save_due = None;
        self.saved_at = Some(Instant::now());
    }
    /// Save when a change has settled. Called every frame.
    pub fn tick_save(&mut self) {
        if let Some(due) = self.save_due {
            if Instant::now() >= due && !self.gesture {
                self.save();
            }
        }
    }
    pub fn unsaved(&self) -> bool {
        self.save_due.is_some()
    }

    pub fn set_words(&mut self, words: Vec<Word>) {
        self.sents = sentences(&words);
        self.words = words;
    }

    // ───────── timeline view

    pub fn fit_view(&mut self, lane_w: f32) {
        let d = self.duration().max(1000.0);
        self.pps = (lane_w as f64 / (d / 1000.0) * 0.98).max(0.5) as f32;
        self.view_t0 = 0.0;
        self.fitted = true;
    }

    pub fn x_of(&self, t: f64, lane_left: f32) -> f32 {
        lane_left + ((t - self.view_t0) / 1000.0 * self.pps as f64) as f32
    }
    pub fn t_of(&self, x: f32, lane_left: f32) -> f64 {
        self.view_t0 + (x - lane_left) as f64 / self.pps as f64 * 1000.0
    }

    pub fn zoom_at(&mut self, factor: f32, anchor_t: f64, lane_w: f32) {
        let min = (lane_w / (self.duration() as f32 / 1000.0).max(1.0)) * 0.5;
        let new = (self.pps * factor).clamp(min.max(0.3), 600.0);
        // keep the anchor under the same pixel
        let frac = ((anchor_t - self.view_t0) / 1000.0 * self.pps as f64) as f32;
        self.pps = new;
        self.view_t0 = (anchor_t - (frac / new) as f64 * 1000.0).max(0.0);
    }

    pub fn clamp_view(&mut self, lane_w: f32) {
        let vis = lane_w as f64 / self.pps as f64 * 1000.0;
        let max0 = (self.duration() - vis * 0.5).max(0.0);
        self.view_t0 = self.view_t0.clamp(0.0, max0.max(0.0));
    }
}
