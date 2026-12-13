//! Song sections in the editor: the band under the ruler (drag a boundary to move it onto another
//! bar, right-click to rename, split or merge), finding them with Gemini, and the AI settings window
//! where the Gemini key is saved to the Keychain.

use std::path::PathBuf;

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, Ui};

use crate::app::{App, Modal, Msg};
use crate::editor::wrap_lines;
use crate::theme::*;
use stagehand_core::llm;
use stagehand_core::sections::{self, Sections};
use stagehand_core::store::WAVE_STEP_MS;

/// Height of the sections band under the ruler.
pub const BAND_H: f32 = 30.0;

pub struct AiSettings {
    pub key: String,
    pub model: String,
    /// Where the key in use comes from now, if any.
    pub source: Option<String>,
    pub error: Option<String>,
    /// Find sections once the key is saved.
    pub then_find: bool,
}

/// A colour per kind of section: familiar kinds keep their colour from song to song.
pub fn section_color(kind: &str) -> Color32 {
    let k = kind.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| k.contains(x));
    if has(&["pre-chorus", "pre chorus", "build", "lift", "riser"]) {
        ANGLE[3]
    } else if has(&["chorus", "hook", "drop", "refrain"]) {
        ANGLE[4]
    } else if has(&["verse", "rap"]) {
        ANGLE[0]
    } else if has(&["bridge", "breakdown", "break"]) {
        ANGLE[2]
    } else if has(&["solo", "instrumental", "interlude"]) {
        ANGLE[6]
    } else if has(&["intro", "outro", "coda"]) {
        MUTED
    } else {
        let h = k.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
        ANGLE[(h % ANGLE.len() as u32) as usize]
    }
}

enum BandAction {
    Seek(f64),
    Moved,
    Rename(usize, String),
    Split,
    Merge(usize),
    Again,
    Clear,
}

impl App {
    pub fn open_ai_settings(&mut self, then_find: bool, error: Option<String>) {
        let cfg = llm::config().ok();
        let model = cfg.as_ref().map(|c| c.model.clone()).unwrap_or_else(|| llm::DEFAULT_MODEL.to_string());
        self.modal = Modal::Ai(Box::new(AiSettings { key: String::new(), model, source: cfg.map(|c| c.source), error, then_find }));
    }

    /// Ask Gemini for the song's sections, in the background.
    pub fn find_sections(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.finding_sections {
            return;
        }
        if !ed.project.has_master() {
            return self.toast("Song sections need a song: this project has no master track");
        }
        if let Err(e) = llm::config() {
            return self.open_ai_settings(true, Some(e));
        }
        ed.finding_sections = true;
        let (dir, project) = (ed.dir.clone(), ed.project.clone());
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = sections::find(&dir, &project);
            let _ = tx.send(Msg::Sections(dir, r));
            c2.request_repaint();
        });
    }

    pub fn on_sections(&mut self, dir: PathBuf, r: Result<Sections, String>) {
        let Some(ed) = &mut self.ed else { return };
        if ed.dir != dir {
            return;
        }
        ed.finding_sections = false;
        match r {
            Ok(s) => {
                let n = s.sections.len();
                let genre = if s.genre.is_empty() { String::new() } else { format!(" ({})", s.genre) };
                ed.sections = Some(s);
                self.toast(format!("Found {n} song sections{genre}. Right-click one to fix it"));
            }
            Err(e) if e.contains("API key") || e.contains("key was") => self.open_ai_settings(true, Some(e)),
            Err(e) => self.toast(format!("Could not find sections: {e}")),
        }
    }

    /// The inspector's block for song sections (music projects).
    pub fn sections_block(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let (finding, summary) = {
            let ed = self.ed.as_ref().unwrap();
            let summary = match &ed.sections {
                Some(s) if !s.sections.is_empty() => {
                    let genre = if s.genre.is_empty() { String::new() } else { format!("{} · ", s.genre) };
                    let names: Vec<&str> = s.sections.iter().map(|x| x.label.as_str()).collect();
                    Some(format!("{genre}{} sections: {}", names.len(), names.join(", ")))
                }
                _ => None,
            };
            (ed.finding_sections, summary)
        };
        section_title(ui, pos2(x, y), "Song sections");
        y += 22.0;
        let blurb = if finding {
            "Gemini is listening to the song. This takes up to a minute.".to_string()
        } else {
            summary.clone().unwrap_or_else(|| "Gemini listens to the song (only the song's audio is sent, with your own key) and names its sections the way its genre does, on the bar lines. Auto-cut then paces each section.".to_string())
        };
        for l in wrap_lines(ui, &blurb, font(12.0), w, 4) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        let main = if summary.is_some() { "Find again" } else { "Find sections" };
        let bw = text_w(ui, main, font(13.0)) + 28.0;
        let b = Rect::from_min_size(pos2(x, y), vec2(bw, 32.0));
        if pill(ui, Id::new("i_secs"), b, main, false, false, !finding).clicked() && !finding {
            self.find_sections(ctx);
        }
        let sw = text_w(ui, "AI settings…", font(13.0)) + 28.0;
        let s = Rect::from_min_size(pos2(b.right() + 8.0, y), vec2(sw, 32.0));
        if pill(ui, Id::new("i_ai"), s, "AI settings…", false, false, true).clicked() {
            self.open_ai_settings(false, None);
        }
        y + 32.0
    }

    /// Ask Gemini to plan the whole cut, in the background.
    pub fn run_ai_cut(&mut self, ctx: &egui::Context) {
        let Some(ed) = &mut self.ed else { return };
        if ed.ai_cutting {
            return;
        }
        if ed.beats.is_none() {
            return self.toast("The song's beats are not analysed yet: Sync again first");
        }
        if let Err(e) = llm::config() {
            return self.open_ai_settings(false, Some(e));
        }
        ed.ai_cutting = true;
        let (dir, project, brief) = (ed.dir.clone(), ed.project.clone(), ed.ai_brief.clone());
        let (tx, c2) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = stagehand_core::aicut::run(&dir, &project, &brief);
            let _ = tx.send(Msg::AiCut(dir, r));
            c2.request_repaint();
        });
    }

    pub fn on_ai_cut(&mut self, dir: PathBuf, r: Result<(stagehand_core::project::Project, String), String>) {
        let Some(ed) = &mut self.ed else { return };
        if ed.dir != dir {
            return;
        }
        ed.ai_cutting = false;
        match r {
            Ok((p, note)) => {
                ed.commit(|cur| {
                    cur.groups = p.groups;
                    cur.top = p.top;
                    cur.segs = p.segs;
                });
                ed.sel = Some(0);
                let n = ed.shots().len();
                self.toast(format!("{note} · {n} shots (⌘Z to undo)"));
            }
            Err(e) if e.contains("API key") || e.contains("key was") => self.open_ai_settings(false, Some(e)),
            Err(e) => self.toast(format!("AI cut failed: {e}")),
        }
    }

    /// The inspector's AI cut block: a brief and a button.
    pub fn ai_cut_block(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let (busy, has_secs) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.ai_cutting, ed.sections.as_ref().is_some_and(|s| !s.sections.is_empty()))
        };
        section_title(ui, pos2(x, y), "AI cut");
        y += 22.0;
        let blurb = if busy {
            "Gemini is planning the cut…"
        } else if has_secs {
            "Gemini plans the whole cut from the song sections, your takes, groups and notes (sent as text, no audio or footage). You can undo it and keep editing."
        } else {
            "Gemini plans the whole cut from the bars, your takes, groups and notes (sent as text). Find the song sections first for a better cut."
        };
        for l in wrap_lines(ui, blurb, font(12.0), w, 4) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        let br = Rect::from_min_size(pos2(x, y), vec2(w, 32.0));
        fill(ui, br, 7, BG);
        border(ui, br, 7, LINE2);
        {
            let ed = self.ed.as_mut().unwrap();
            field(ui, br, egui::TextEdit::singleline(&mut ed.ai_brief).hint_text("Brief (optional): e.g. favour the singer, fast in choruses"), font(12.5), 12.0);
        }
        y += 32.0 + 10.0;
        let text = if busy { "Planning…" } else { "AI cut" };
        let bw = text_w(ui, text, bold(13.0)) + 30.0 + 25.0;
        let b = Rect::from_min_size(pos2(x, y), vec2(bw, 34.0));
        if primary(ui, Id::new("i_aicut"), b, text, Some(&self.icons), "wand").clicked() && !busy {
            self.run_ai_cut(ctx);
        }
        y + 34.0
    }

    /// Start and end trim (music projects): two handles on the band, the stretch outside shaded.
    /// Dragging snaps to bar lines (and beats in the bars & beats view); one undo step per drag.
    /// Only the play and export range changes: the edit, the timeline and the song stay where they are.
    fn trim_handles(&mut self, ui: &mut Ui, clip: &egui::Painter, band: Rect, lane_left: f32, lane_right: f32, x_of: &dyn Fn(f64) -> f32) {
        use stagehand_core::project::Trim;
        let (len, trim, pps) = {
            let ed = self.ed.as_ref().unwrap();
            if !ed.project.has_master() {
                return;
            }
            (ed.project.timeline_len(), ed.project.export_trim(), ed.pps)
        };
        let t = trim.unwrap_or(Trim { in_ms: 0, out_ms: len });
        let (xi, xo) = (x_of(t.in_ms as f64), x_of(t.out_ms as f64));
        let shade = alpha(SHADE, 0.7);
        if xi > lane_left {
            clip.rect_filled(Rect::from_min_max(pos2(lane_left, band.top()), pos2(xi.min(lane_right), band.bottom())), 4.0, shade);
        }
        if xo < lane_right {
            clip.rect_filled(Rect::from_min_max(pos2(xo.max(lane_left), band.top()), pos2(lane_right, band.bottom())), 4.0, shade);
        }
        for (which, x) in [(0, xi), (1, xo)] {
            if x < lane_left - 8.0 || x > lane_right + 8.0 {
                continue;
            }
            let inner = if which == 0 { x + 4.0 } else { x - 4.0 };
            let h = Rect::from_center_size(pos2(inner, band.center().y), vec2(10.0, band.height()));
            let resp = ui.interact(h, Id::new(("trim", which)), Sense::click_and_drag());
            let hot = resp.hovered() || resp.dragged();
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            let col = if trim.is_some() || hot { ACCENT } else { alpha(TEXT, 0.55) };
            let bar = Rect::from_min_max(pos2(if which == 0 { x } else { x - 4.0 }, band.top()), pos2(if which == 0 { x + 4.0 } else { x }, band.bottom()));
            clip.rect_filled(bar, 2.0, col);
            let tip = if which == 0 { "Start trim: play and export begin here. Drag; snaps to bar lines. Double-click to reset." } else { "End trim: play and export stop here. Drag; snaps to bar lines. Double-click to reset." };
            let resp = resp.on_hover_text(tip);
            if resp.double_clicked() {
                let ed = self.ed.as_mut().unwrap();
                let nt = if which == 0 { Trim { in_ms: 0, ..t } } else { Trim { out_ms: len, ..t } };
                ed.commit(|p| p.set_trim(Some(nt)));
                continue;
            }
            if resp.drag_started() {
                self.ed.as_mut().unwrap().begin_gesture();
            }
            if resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let ed = self.ed.as_mut().unwrap();
                    let raw = ed.t_of(p.x, lane_left).clamp(0.0, len as f64);
                    // snap to the song's grid within 8 px, and to its very start and end
                    let tol = 8.0 / pps as f64 * 1000.0;
                    let mut best = (tol, raw);
                    let mut consider = |c: f64| {
                        if (c - raw).abs() < best.0 {
                            best = ((c - raw).abs(), c);
                        }
                    };
                    consider(0.0);
                    consider(len as f64);
                    if let Some(b) = &ed.beats {
                        b.downbeats_ms.iter().for_each(|&d| consider(d as f64));
                        if ed.show_beats {
                            b.beats_ms.iter().for_each(|&d| consider(d as f64));
                        }
                    }
                    let ms = best.1.round() as u64;
                    let cur = ed.project.export_trim().unwrap_or(Trim { in_ms: 0, out_ms: len });
                    let nt = if which == 0 { Trim { in_ms: ms.min(cur.out_ms.saturating_sub(1000)), ..cur } } else { Trim { out_ms: ms.max(cur.in_ms + 1000), ..cur } };
                    ed.live(|p| p.set_trim(Some(nt)));
                }
            }
            if resp.drag_stopped() {
                self.ed.as_mut().unwrap().end_gesture();
            }
        }
    }

    /// The band of sections under the ruler. `x_of` maps song time (ms) to x.
    pub fn sections_band(&mut self, ui: &mut Ui, band: Rect, gutter_x: f32, lane_left: f32, lane_right: f32, x_of: &dyn Fn(f64) -> f32) {
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(pos2(lane_left - 1.0, band.top()), pos2(lane_right + 1.0, band.bottom())));
        let secs = self.ed.as_ref().unwrap().sections.clone().unwrap_or_default();
        label(ui, pos2(gutter_x, band.center().y), Align2::LEFT_CENTER, if secs.sections.is_empty() { "Song" } else { "Sections" }, font(11.0), MUTED);
        // the song's waveform under the sections, so hits and beats can be seen against the cuts
        if let Some(wave) = &self.ed.as_ref().unwrap().master_wave {
            clip.rect_filled(band, 4.0, alpha(BG, 0.55));
            let (view_t0, pps) = (self.ed.as_ref().unwrap().view_t0, self.ed.as_ref().unwrap().pps);
            let px_ms = 1000.0 / pps as f64;
            let (cy, maxh) = (band.center().y, band.height() * 0.46);
            let mut x = lane_left;
            while x < lane_right {
                let t0 = view_t0 + ((x - lane_left) as f64) * px_ms;
                let s0 = (t0 / WAVE_STEP_MS as f64).floor().max(0.0) as usize;
                let s1 = ((t0 + px_ms * 1.5) / WAVE_STEP_MS as f64).ceil().max(0.0) as usize;
                if s0 >= wave.len() {
                    break;
                }
                let m = wave[s0..s1.clamp(s0 + 1, wave.len())].iter().copied().max().unwrap_or(0) as f32 / 255.0;
                let h = (m * m * maxh).max(0.5);
                clip.vline(x, cy - h..=cy + h, Stroke::new(1.5, alpha(Color32::WHITE, 0.30)));
                x += 1.5;
            }
        }
        let mut action: Option<BandAction> = None;
        let dragging = self.ed.as_ref().unwrap().sec_drag;
        for (i, s) in secs.sections.iter().enumerate() {
            let (xa, xb) = (x_of(s.start_ms as f64), x_of(s.end_ms as f64));
            if xb < lane_left || xa > lane_right {
                continue;
            }
            let r = Rect::from_min_max(pos2(xa.max(lane_left) + 1.0, band.top()), pos2(xb.min(lane_right) - 1.0, band.bottom()));
            if r.width() < 1.0 {
                continue;
            }
            let col = section_color(&s.kind);
            let resp = ui.interact(r, Id::new(("sec_body", i)), Sense::click());
            clip.rect_filled(r, 4.0, alpha(col, if resp.hovered() { 0.34 } else { 0.2 }));
            clip.vline(r.left() + 1.0, r.top() + 2.0..=r.bottom() - 2.0, Stroke::new(2.0, col));
            if r.width() > 26.0 {
                // the label sits on a small backing at the top so the waveform never hides it
                let p = clip.with_clip_rect(r.shrink2(vec2(4.0, 0.0)).intersect(clip.clip_rect()));
                let tw = (text_w(ui, &s.label, bold(11.0)) + 8.0).min(r.width() - 8.0);
                p.rect_filled(Rect::from_min_size(pos2(r.left() + 4.0, r.top() + 2.0), vec2(tw, 14.0)), 3.0, alpha(PANEL, 0.82));
                p.text(pos2(r.left() + 8.0, r.top() + 9.0), Align2::LEFT_CENTER, &s.label, bold(11.0), TEXT);
            }
            let mut tip = format!("{} · {}", s.label, s.kind);
            if s.start_bar > 0 {
                tip.push_str(&format!(" · bar {}", s.start_bar));
            }
            if !s.energy.is_empty() {
                tip.push_str(&format!(" · {} energy", s.energy));
            }
            if !s.notes.is_empty() {
                tip.push_str(&format!("\n{}", s.notes));
            }
            tip.push_str("\nClick to jump here · drag an edge to move it · right-click to rename, split or merge");
            let resp = resp.on_hover_text(tip);
            if resp.clicked() {
                action = Some(BandAction::Seek(s.start_ms as f64));
            }
            resp.context_menu(|ui| {
                let id = Id::new(("sec_name", i));
                let mut buf = ui.data_mut(|d| d.get_temp_mut_or_insert_with(id, || s.label.clone()).clone());
                let te = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(180.0).hint_text("Section name"));
                let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.data_mut(|d| d.insert_temp(id, buf.clone()));
                if ui.button("Rename").clicked() || enter {
                    action = Some(BandAction::Rename(i, buf.clone()));
                    ui.data_mut(|d| d.remove::<String>(id));
                    ui.close();
                }
                ui.separator();
                if ui.button("Split at the playhead").clicked() {
                    action = Some(BandAction::Split);
                    ui.close();
                }
                if i + 1 < secs.sections.len() && ui.button(format!("Merge with {}", secs.sections[i + 1].label)).clicked() {
                    action = Some(BandAction::Merge(i));
                    ui.close();
                }
                ui.separator();
                if ui.button("Find sections again").clicked() {
                    action = Some(BandAction::Again);
                    ui.close();
                }
                if ui.button("Remove all sections").clicked() {
                    action = Some(BandAction::Clear);
                    ui.close();
                }
            });
        }
        // boundaries: drag to move a section's start onto another bar
        for i in 1..secs.sections.len() {
            let x = x_of(secs.sections[i].start_ms as f64);
            if x < lane_left || x > lane_right {
                continue;
            }
            let hit = Rect::from_center_size(pos2(x, band.center().y), vec2(8.0, band.height()));
            let resp = ui.interact(hit, Id::new(("sec_edge", i)), Sense::drag());
            if resp.hovered() || dragging == Some(i) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                clip.vline(x, band.top()..=band.bottom(), Stroke::new(2.0, TEXT));
            }
            if resp.drag_started() {
                self.ed.as_mut().unwrap().sec_drag = Some(i);
            }
            if resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let ed = self.ed.as_mut().unwrap();
                    let t = ed.t_of(p.x, lane_left).max(0.0) as u64;
                    let beats = ed.beats.clone();
                    if let Some(s) = &mut ed.sections {
                        s.move_start(i, t, beats.as_ref());
                    }
                }
            }
            if resp.drag_stopped() {
                self.ed.as_mut().unwrap().sec_drag = None;
                action = Some(BandAction::Moved);
            }
        }
        self.trim_handles(ui, &clip, band, lane_left, lane_right, x_of);
        let Some(a) = action else { return };
        match a {
            BandAction::Seek(t) => {
                let ed = self.ed.as_mut().unwrap();
                self.player.seek(ed, t);
            }
            BandAction::Again => self.find_sections(ui.ctx()),
            BandAction::Clear => {
                let ed = self.ed.as_mut().unwrap();
                ed.sections = None;
                let _ = std::fs::remove_file(sections::sections_file(&ed.dir));
                self.toast("Removed the song sections");
            }
            other => {
                let ed = self.ed.as_mut().unwrap();
                let (t, beats) = (ed.t as u64, ed.beats.clone());
                let Some(s) = &mut ed.sections else { return };
                let changed = match other {
                    BandAction::Rename(i, name) => s.rename(i, &name),
                    BandAction::Split => s.split_at(t, beats.as_ref()).is_some(),
                    BandAction::Merge(i) => s.merge_next(i),
                    _ => true,
                };
                if changed {
                    let r = sections::save(&ed.dir, s);
                    if let Err(e) = r {
                        self.toast(format!("Could not save the sections: {e}"));
                    }
                }
            }
        }
    }

    pub fn ai_settings_ui(&mut self, ctx: &egui::Context) {
        let Modal::Ai(st) = &mut self.modal else { return };
        let screen = ctx.content_rect();
        egui::Area::new(Id::new("scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, alpha(SCRIM, 0.68));
        });
        let mut save = false;
        let mut close = false;
        let mut forget = false;
        egui::Area::new(Id::new("ai_dialog")).order(egui::Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            let h = 380.0 + if st.error.is_some() { 60.0 } else { 0.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(500.0, h), Sense::hover());
            ui.painter().add(egui::epaint::Shadow { offset: [0, 24], blur: 70, spread: 0, color: alpha(Color32::BLACK, 0.55) }.as_shape(rect, r(14)));
            fill(ui, rect, 14, PANEL);
            border(ui, rect, 14, LINE2);
            let x = rect.left() + 24.0;
            let iw = rect.width() - 48.0;
            let mut y = rect.top() + 24.0;
            label(ui, pos2(x, y + 9.0), Align2::LEFT_CENTER, "AI settings", bold(17.0), TEXT);
            y += 30.0;
            for l in wrap_lines(ui, "Stagehand uses Google Gemini, with your own API key, to name the song's sections. Only the song's audio is sent, never your footage. The key is kept in your Mac's Keychain.", font(13.0), iw, 4) {
                label(ui, pos2(x, y + 9.0), Align2::LEFT_CENTER, &l, font(13.0), BODY);
                y += 20.0;
            }
            y += 10.0;
            if let Some(e) = &st.error {
                for l in wrap_lines(ui, e, font(12.0), iw, 3) {
                    label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), WARN);
                    y += 18.0;
                }
                y += 6.0;
            }
            label(ui, pos2(x, y + 7.0), Align2::LEFT_CENTER, "Gemini API key", bold(13.0), TEXT);
            let link = "Get a key";
            let lr = label(ui, pos2(x + iw, y + 7.0), Align2::RIGHT_CENTER, link, font(12.0), ACCENT2);
            if ui.interact(lr, Id::new("ai_getkey"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab("https://aistudio.google.com/apikey"));
            }
            y += 20.0;
            let kr = Rect::from_min_size(pos2(x, y), vec2(iw, 34.0));
            fill(ui, kr, 7, BG);
            border(ui, kr, 7, LINE2);
            let hint = match &st.source {
                Some(s) => format!("In use: {s}"),
                None => "Paste your key".to_string(),
            };
            field(ui, kr, egui::TextEdit::singleline(&mut st.key).password(true).hint_text(hint), font(13.0), 12.0);
            y += 34.0 + 14.0;
            label(ui, pos2(x, y + 7.0), Align2::LEFT_CENTER, "Model", bold(13.0), TEXT);
            y += 20.0;
            let mr = Rect::from_min_size(pos2(x, y), vec2(iw, 34.0));
            fill(ui, mr, 7, BG);
            border(ui, mr, 7, LINE2);
            field(ui, mr, egui::TextEdit::singleline(&mut st.model).hint_text(llm::DEFAULT_MODEL), font(13.0), 12.0);
            y += 34.0 + 10.0;
            for l in wrap_lines(ui, "A GEMINI_API_KEY in the environment or a .env file wins over the key saved here.", font(12.0), iw, 2) {
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), HINT);
                y += 17.0;
            }
            let foot = rect.bottom() - 24.0 - 34.0;
            let main = if st.then_find { "Save and find sections" } else { "Save" };
            let sw = text_w(ui, main, bold(13.0)) + 30.0;
            let sb = Rect::from_min_size(pos2(rect.right() - 24.0 - sw, foot), vec2(sw, 34.0));
            if primary(ui, Id::new("ai_save"), sb, main, None, "").clicked() {
                save = true;
            }
            let cb = Rect::from_min_size(pos2(sb.left() - 8.0 - 84.0, foot), vec2(84.0, 34.0));
            if crate::modals::ghost_button(ui, "ai_cancel", cb, "Cancel") {
                close = true;
            }
            if st.source.as_deref() == Some("the key saved in Stagehand's settings") {
                let fw = text_w(ui, "Forget saved key", font(12.0));
                let fr = label(ui, pos2(x, foot + 17.0), Align2::LEFT_CENTER, "Forget saved key", font(12.0), MUTED);
                let _ = fw;
                if ui.interact(fr, Id::new("ai_forget"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    forget = true;
                }
            }
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if forget {
            let _ = llm::keychain_set(llm::KEY_VAR, "");
            self.modal = Modal::None;
            return self.toast("Forgot the saved Gemini key");
        }
        if close {
            self.modal = Modal::None;
            return;
        }
        if !save {
            return;
        }
        let Modal::Ai(st) = std::mem::replace(&mut self.modal, Modal::None) else { return };
        let key = st.key.trim().to_string();
        let model = st.model.trim().to_string();
        let mut r = Ok(());
        if !key.is_empty() {
            r = llm::keychain_set(llm::KEY_VAR, &key);
        }
        if r.is_ok() && !model.is_empty() {
            r = llm::keychain_set(llm::MODEL_VAR, if model == llm::DEFAULT_MODEL { "" } else { &model });
        }
        if let Err(e) = r {
            self.modal = Modal::Ai(Box::new(AiSettings { error: Some(format!("Could not save to the Keychain: {e}")), ..*st }));
            return;
        }
        if st.then_find {
            if llm::config().is_ok() {
                self.find_sections(ctx);
            } else {
                self.open_ai_settings(true, Some("Paste a Gemini API key first.".into()));
            }
        } else {
            self.toast("Saved the AI settings");
        }
    }
}
