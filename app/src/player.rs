//! The preview: one AVPlayer plays the whole edit (every camera, cut exactly as the exporter will
//! cut it, plus the sound) and each frame is shown as a texture. When the edit changes the player is
//! handed the new plan and keeps its place.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

use crate::engine;
use crate::native::Player;
use crate::state::Editor;

pub struct PlayerView {
    native: Player,
    pub tex: Option<TextureHandle>,
    buf: Vec<u8>,
    last_size: (usize, usize),
    applied_rev: u64,
    seeks: u32,
    pub error: Option<String>,
    has_plan: bool,
    /// Show the angle viewer (every take at once) instead of the edit. Music projects only.
    pub grid: bool,
    applied_grid: Option<u64>,
    /// Which proxies the current plan plays from; a change rebuilds it.
    applied_videos: Vec<Option<String>>,
}

impl PlayerView {
    pub fn new() -> Self {
        Self { native: Player::new(), tex: None, buf: Vec::new(), last_size: (0, 0), applied_rev: 0, seeks: 0, error: None, has_plan: false, grid: false, applied_grid: None, applied_videos: Vec::new() }
    }

    /// Forget the open project.
    pub fn close(&mut self) {
        self.native.pause();
        self.tex = None;
        self.applied_rev = 0;
        self.has_plan = false;
        self.error = None;
        self.grid = false;
        self.applied_grid = None;
        self.applied_videos.clear();
    }

    pub fn playing(&self) -> bool {
        self.has_plan && self.native.playing()
    }

    pub fn pause(&mut self) {
        self.native.pause();
    }

    pub fn play(&mut self, ed: &mut Editor) {
        if !self.has_plan {
            return;
        }
        // start inside the trim: from the playhead, or from the start trim when outside it / at its end
        let out = ed.plan.t_to_out(ed.t as u64);
        let from = ed.play_range().play_from(out, 80);
        if from != out {
            self.seek_out(ed, from);
        }
        self.native.play();
    }

    pub fn toggle(&mut self, ed: &mut Editor) {
        if self.playing() {
            self.pause();
        } else {
            self.play(ed);
        }
    }

    /// Move the playhead to timeline time `t` (ms).
    pub fn seek(&mut self, ed: &mut Editor, t: f64) {
        let t = t.clamp(0.0, ed.duration());
        ed.t = t;
        if self.has_plan {
            self.native.seek(ed.plan.t_to_out(t as u64) as f64);
            self.seeks = 90;
        }
    }

    /// Move the playhead to output time `out` (ms). Picture and song seek together.
    pub fn seek_out(&mut self, ed: &mut Editor, out: u64) {
        let t = ed.plan.out_to_t(out) as f64;
        self.seek(ed, t);
    }

    /// Back to where play starts: the start trim, or 0 without one (Home).
    pub fn to_start(&mut self, ed: &mut Editor) {
        let r = ed.play_range();
        self.seek_out(ed, r.start);
    }

    /// Just before where play stops: the end trim, or the end of the edit (End).
    pub fn to_end(&mut self, ed: &mut Editor) {
        let r = ed.play_range();
        self.seek_out(ed, r.end.saturating_sub(100).max(r.start));
    }

    /// Hand the player the current edit if it changed. Call once per frame.
    fn sync(&mut self, ed: &Editor) {
        if self.grid && !ed.project.has_master() {
            self.grid = false;
        }
        // a proxy finished, or proxies were switched on or off: rebuild with the new files
        if self.applied_videos.as_slice() != ed.preview_videos() && !ed.in_gesture() {
            self.applied_videos = ed.preview_videos().to_vec();
            self.applied_rev = 0;
            self.applied_grid = None;
        }
        if self.grid {
            // the angle viewer only changes when the takes or their places do, not on every cut
            let key = engine::grid_key(&ed.project, ed.level());
            if self.applied_grid == Some(key) || ed.in_gesture() {
                return;
            }
            self.applied_grid = Some(key);
            self.applied_rev = 0;
            let (w, h) = engine::frame_size(&ed.project, 720);
            let json = engine::grid_plan_json(&ed.project, ed.level(), w, h, engine::out_fps(&ed.project).preview(), ed.preview_videos());
            match self.native.set_plan(&json, ed.t) {
                Ok(()) => {
                    self.has_plan = true;
                    self.error = None;
                    self.seeks = 90;
                }
                Err(e) => {
                    self.has_plan = false;
                    self.error = Some(e);
                }
            }
            return;
        }
        if self.applied_grid.take().is_some() {
            self.applied_rev = 0;
        }
        if self.applied_rev == ed.plan_rev || ed.in_gesture() {
            return;
        }
        self.applied_rev = ed.plan_rev;
        if ed.plan.video.is_empty() {
            self.has_plan = false;
            self.native.pause();
            return;
        }
        // a half-size render is plenty for the preview and much lighter than the camera's own size
        let (w, h) = engine::frame_size(&ed.project, 720);
        let json = engine::plan_json(&ed.project, w, h, engine::out_fps(&ed.project).preview(), ed.preview_videos());
        match self.native.set_plan(&json, ed.plan.t_to_out(ed.t as u64) as f64) {
            Ok(()) => {
                self.has_plan = true;
                self.error = None;
                self.seeks = 90;
            }
            Err(e) => {
                self.has_plan = false;
                self.error = Some(e);
            }
        }
    }

    /// Advance playback and produce the frame for this egui frame.
    pub fn tick(&mut self, ctx: &egui::Context, ed: &mut Editor, size_px: (usize, usize)) {
        self.sync(ed);
        if !self.has_plan {
            return;
        }
        let playing = self.native.playing();
        let out = self.native.time();
        if playing {
            // play stays inside the trim: stop or loop at its end, never run before its start
            let r = ed.play_range();
            let now = out.max(0.0) as u64;
            let mut at = now;
            if r.ended(now, 40) {
                if ed.looping {
                    at = r.start;
                    self.native.seek(r.start as f64);
                } else {
                    self.native.pause();
                    at = r.end;
                    self.native.seek(r.end as f64);
                }
                self.seeks = 90;
            } else if r.before_start(now, 100) {
                at = r.start;
                self.native.seek(r.start as f64);
                self.seeks = 90;
            }
            ed.t = ed.plan.out_to_t(at) as f64;
        }
        let moved = size_px != self.last_size;
        let want = playing || moved || self.seeks > 0 || self.tex.is_none();
        if !want {
            return;
        }
        if self.seeks > 0 {
            self.seeks -= 1;
        }
        if self.native.frame(size_px.0, size_px.1, &mut self.buf, moved || self.seeks > 0 || self.tex.is_none()) {
            let img = ColorImage::from_rgba_unmultiplied([size_px.0, size_px.1], &self.buf);
            match &mut self.tex {
                Some(t) if self.last_size == size_px => t.set(img, TextureOptions::LINEAR),
                _ => self.tex = Some(ctx.load_texture("preview", img, TextureOptions::LINEAR)),
            }
            self.last_size = size_px;
            self.seeks = 0;
        }
        if playing || self.seeks > 0 {
            ctx.request_repaint();
        } else if self.tex.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
}
