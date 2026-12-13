//! The right-hand panel: Edit (shot, auto-cut, tighten), Sync (line-up and nudging) and Export.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, Ui};

use crate::app::App;
use crate::editor::{fmt, wrap_lines};
use crate::engine;
use crate::home::ellipsize;
use crate::state::Tab;
use crate::theme::*;
use stagehand_core::master_project;
use stagehand_core::project::{letter, Level, Pick, SyncStatus};
use stagehand_core::sync::GOOD_SCORE;
use stagehand_core::timebase::{self, Fps};
use stagehand_core::transitions::{frames_to_ms, TransitionKind, TransitionStyle, DEFAULT_FRAMES, PRESET_FRAMES};

impl App {
    pub fn inspector_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        fill(ui, rect, 0, PANEL);
        ui.painter().vline(rect.left() + 0.5, rect.y_range(), Stroke::new(1.0, LINE));
        // tabs
        let tab = self.ed.as_ref().unwrap().tab;
        let cur = match tab {
            Tab::Edit => 0,
            Tab::Sync => 1,
            Tab::Export => 2,
        };
        let pad = 16.0;
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), 52.0));
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, LINE));
        let opts = ["Edit", "Sync", "Export"];
        let tw = (rect.width() - pad * 2.0 - 2.0) / 3.0;
        let pad_x = (tw - text_w(ui, "Export", font(13.0))) / 2.0;
        if let Some(i) = seg(ui, Id::new("tabs"), pos2(rect.left() + pad, head.center().y - 15.0), &opts, cur, pad_x, 30.0, 13.0) {
            self.ed.as_mut().unwrap().tab = [Tab::Edit, Tab::Sync, Tab::Export][i];
        }
        let body = Rect::from_min_max(pos2(rect.left() + 1.0, head.bottom()), rect.max);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("inspector_body").max_rect(body));
        egui::ScrollArea::vertical().id_salt("inspector_body_scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let top0 = ui.cursor().min.y;
            let x = body.left() + pad;
            let w = body.width() - pad * 2.0;
            let y = match tab {
                Tab::Edit => self.tab_edit(ctx, ui, x, top0 + 18.0, w),
                Tab::Sync => self.tab_sync(ctx, ui, x, top0 + 18.0, w),
                Tab::Export => self.tab_export(ctx, ui, x, top0 + 18.0, w),
            };
            ui.allocate_rect(Rect::from_min_max(pos2(body.left(), top0), pos2(body.right(), y + 24.0)), Sense::hover());
        });
    }

    fn tab_edit(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let _ = ctx;
        // ── selected shot
        section_title(ui, pos2(x, y), "Selected shot");
        y += 22.0;
        let (sel, n_angles) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.sel_seg(), ed.project.angles.len())
        };
        let grouped = self.ed.as_ref().unwrap().project.grouped();
        if grouped {
            y = self.selected_group_shot(ui, x, y, w);
        }
        match sel.filter(|_| !grouped) {
            Some(s) => {
                let idx = self.ed.as_ref().unwrap().sel.unwrap();
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &format!("{} – {}  ·  {:.1}s", fmt(s.start_ms as f64, true), fmt(s.end_ms as f64, true), s.len() as f64 / 1000.0), mono(12.0), LABEL);
                y += 26.0;
                // camera buttons
                let bw = ((w - 6.0 * (n_angles.min(5) as f32 - 1.0)) / n_angles.min(5) as f32).max(40.0);
                let mut set: Option<usize> = None;
                for k in 0..n_angles {
                    let (col, row) = (k % 5, k / 5);
                    let r = Rect::from_min_size(pos2(x + col as f32 * (bw + 6.0), y + row as f32 * 38.0), vec2(bw, 32.0));
                    let on = s.angle == k;
                    let resp = ui.interact(r, Id::new(("shot_cam", k)), Sense::click());
                    fill(ui, r, 8, if on { alpha(angle_color(k), 0.25) } else if resp.hovered() { RAISE } else { PANEL2 });
                    border(ui, r, 8, if on { angle_color(k) } else { LINE });
                    let b = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(18.0, 16.0));
                    fill(ui, b, 4, angle_color(k));
                    label(ui, b.center(), Align2::CENTER_CENTER, &letter(k), bold(10.5), ON_BADGE);
                    let nm = ellipsize(ui, &self.ed.as_ref().unwrap().project.angles[k].name, font(11.5), r.width() - 34.0);
                    label(ui, pos2(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, &nm, font(11.5), if on { TEXT } else { LABEL });
                    if resp.clicked() {
                        set = Some(k);
                    }
                }
                y += ((n_angles + 4) / 5) as f32 * 38.0 + 4.0;
                if let Some(k) = set {
                    let ed = self.ed.as_mut().unwrap();
                    ed.commit(|p| {
                        if let Some(sg) = p.segs.get_mut(idx) {
                            sg.angle = k;
                        }
                        p.merge_adjacent();
                    });
                }
                // actions
                let sw = pill_size(ui, "Split at playhead", true).x;
                let r = Rect::from_min_size(pos2(x, y), vec2(sw, 28.0));
                if pill(ui, Id::new("i_split"), r, "Split at playhead", false, true, true).clicked() {
                    self.split_here();
                }
                let dw = pill_size(ui, "Delete shot", true).x;
                let r2 = Rect::from_min_size(pos2(r.right() + 8.0, y), vec2(dw, 28.0));
                if pill(ui, Id::new("i_del"), r2, "Delete shot", false, true, true).clicked() {
                    self.delete_selected();
                }
                y += 28.0 + 6.0;
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Delete closes the gap. ⌘Z brings it back.", font(11.5), MUTED);
                y += 22.0;
            }
            None if grouped => {}
            None => {
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Click a shot in the timeline.", font(12.5), MUTED);
                y += 28.0;
            }
        }
        // ── transition into the selected shot, and the project default (music projects)
        if self.ed.as_ref().unwrap().project.has_master() && n_angles > 1 {
            y = self.transitions_block(ui, x, y, w);
        }
        y += 14.0;
        ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
        y += 18.0;

        // ── song sections (music projects)
        if self.ed.as_ref().unwrap().project.has_master() {
            y = self.sections_block(ctx, ui, x, y, w);
            y += 16.0;
            ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
            y += 18.0;
            if n_angles > 1 {
                y = self.ai_cut_block(ctx, ui, x, y, w);
                y += 16.0;
                ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
                y += 18.0;
            }
        }

        // ── auto-cut
        let ac_title = match self.ed.as_ref().unwrap().level() {
            Level::Group(g) if self.ed.as_ref().unwrap().project.grouped() => format!("Auto-cut · {}", self.ed.as_ref().unwrap().project.groups[g].name),
            _ if self.ed.as_ref().unwrap().project.grouped() => "Auto-cut · groups".to_string(),
            _ => "Auto-cut".to_string(),
        };
        section_title(ui, pos2(x, y), &ac_title);
        y += 22.0;
        let music = self.ed.as_ref().unwrap().project.has_master();
        let level = self.ed.as_ref().unwrap().level();
        let has_secs = self.ed.as_ref().unwrap().sections.as_ref().is_some_and(|s| !s.sections.is_empty());
        let paced = if has_secs { ", paced by song section" } else { "" };
        let blurb = if grouped {
            match level {
                Level::Group(g) => {
                    let name = self.ed.as_ref().unwrap().project.groups[g].name.clone();
                    format!("Cuts between {name}'s cameras on the bar lines{paced}. The cuts between groups stay as they are.")
                }
                Level::Song => format!("Cuts between the groups on the bar lines{paced}. Each group keeps its own cut; step into a group to auto-cut its cameras."),
            }
        } else if music {
            match &self.ed.as_ref().unwrap().beats {
                Some(b) if has_secs => format!("Cuts on the bar lines ({:.0} BPM) with a cut at every song section: faster in choruses and drops, slower in intros and verses. A first pass to refine by hand or with Claude.", b.bpm),
                Some(b) => format!("Cuts on the bar lines of the song ({:.0} BPM), rotating through the takes that have footage there. A first pass to refine by hand or with Claude.", b.bpm),
                None => "Cuts on the bar lines of the song once its beats are analysed (Sync again).".to_string(),
            }
        } else {
            "Rotates through your cameras, cutting on sentence starts. A quick first pass; ask Claude to direct it for a better one.".to_string()
        };
        for l in wrap_lines(ui, &blurb, font(12.0), w, 4) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        if music {
            let mut bars = self.ed.as_ref().unwrap().bars_per_shot;
            y = slider_row(ui, "Bars per shot", &format!("{}", bars.round() as i32), x, y, w, &mut bars, 1.0, 8.0, 1.0, "sl_bars");
            self.ed.as_mut().unwrap().bars_per_shot = bars.round();
        } else {
            let (mut mn, mut mx) = {
                let ed = self.ed.as_ref().unwrap();
                (ed.min_shot_s, ed.max_shot_s)
            };
            y = slider_row(ui, "Shortest shot", &format!("{mn:.1}s"), x, y, w, &mut mn, 1.5, 12.0, 0.5, "sl_min");
            y = slider_row(ui, "Longest shot", &format!("{mx:.1}s"), x, y, w, &mut mx, 3.0, 30.0, 0.5, "sl_max");
            let ed = self.ed.as_mut().unwrap();
            ed.min_shot_s = mn;
            ed.max_shot_s = mx.max(mn + 1.0);
        }
        y += 4.0;
        let multi = n_angles > 1;
        let bw = text_w(ui, "Auto-cut", bold(13.0)) + 30.0 + 25.0;
        let b = Rect::from_min_size(pos2(x, y), vec2(bw, 34.0));
        if primary(ui, Id::new("i_auto"), b, "Auto-cut", Some(&self.icons), "wand").clicked() {
            if multi {
                self.run_autocut();
            } else {
                self.toast("Add a second camera to cut between");
            }
        }
        y += 34.0 + 16.0;
        ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
        y += 18.0;

        // ── tighten (talk shows only: a music project never removes time)
        if !self.ed.as_ref().unwrap().project.has_master() {
            section_title(ui, pos2(x, y), "Tighten");
            y += 22.0;
            let mut sl = self.ed.as_ref().unwrap().silence_ms;
            y = slider_row(ui, "Shortest pause to cut", &format!("{:.1}s", sl / 1000.0), x, y, w, &mut sl, 400.0, 2500.0, 100.0, "sl_sil");
            self.ed.as_mut().unwrap().silence_ms = sl;
            let sw = text_w(ui, "Remove silences", font(13.0)) + 28.0;
            let r = Rect::from_min_size(pos2(x, y + 4.0), vec2(sw, 32.0));
            if pill(ui, Id::new("i_sil"), r, "Remove silences", false, false, true).clicked() {
                self.run_silences();
            }
            y += 36.0 + 18.0;
            ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
            y += 18.0;

        }

        // ── claude
        section_title(ui, pos2(x, y), "Claude");
        y += 22.0;
        let music = self.ed.as_ref().unwrap().project.has_master();
        // music projects need no transcript: Claude reads the song's bars instead
        let transcribed = music || self.ed.as_ref().unwrap().project.transcribed;
        let busy = !music && self.ed.as_ref().unwrap().transcribing.is_some();
        let msg = if music {
            "Claude can read the song's bars, see each take and cut between them on the beat. Say: “Cut my open Stagehand music video.”"
        } else if transcribed {
            "Connected cameras, a transcript and stills: Claude can read the show, see each camera and cut it. Say: “Edit my open Stagehand project.”"
        } else if busy {
            "The transcript is being made. Claude needs it to follow who is talking."
        } else {
            "No transcript yet. Claude reads the show through it, so make one first."
        };
        for l in wrap_lines(ui, msg, font(12.0), w, 6) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        if !transcribed && !busy {
            let tw = text_w(ui, "Make transcript", font(13.0)) + 28.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(tw, 32.0));
            if pill(ui, Id::new("i_trans"), r, "Make transcript", false, false, true).clicked() {
                self.transcribe_now(ctx);
            }
            y += 40.0;
        }
        let cw = text_w(ui, "Connect Claude…", font(13.0)) + 28.0;
        let r = Rect::from_min_size(pos2(x, y), vec2(cw, 32.0));
        if pill(ui, Id::new("i_conn"), r, "Connect Claude…", false, false, true).clicked() {
            self.modal = crate::app::Modal::Connect { result: None, mcp_path: App::mcp_path(), mcp_exists: std::path::Path::new(&App::mcp_path()).exists() };
        }
        y + 32.0
    }

    /// The transition on the cut at the start of the selected shot (what plays going into it), and
    /// the project default every other cut uses. Each change is one undo step.
    fn transitions_block(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let (cut, fps, def, here, drawn) = {
            let ed = self.ed.as_ref().unwrap();
            let p = &ed.project;
            let cut = ed.sel_transition_cut();
            let drawn = cut.and_then(|t| ed.plan.transitions.iter().find(|x| x.t_ms == t).copied());
            (cut, timebase::project_fps(p), p.default_transition, cut.map(|t| p.effective_transition(t)), drawn)
        };
        if let (Some(t), Some(cur)) = (cut, here) {
            y += 6.0;
            let has_override = self.ed.as_ref().unwrap().project.transition_at(t).is_some();
            let title = format!("This cut · {}", fmt(t as f64, true));
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &title, bold(12.0), LABEL);
            let tag = if has_override { "its own" } else { "project default" };
            label(ui, pos2(x + w, y + 8.0), Align2::RIGHT_CENTER, tag, font(11.5), if has_override { ACCENT2 } else { MUTED });
            y += 22.0;
            let (ny, pick) = transition_picker(ui, x, y, w, "tr_cut", cur, fps);
            y = ny;
            let note = match (drawn, cur.is_cut()) {
                (Some(d), _) => format!("{} frames, centred on the cut. The song and the cut stay where they are.", d.frames),
                (None, false) => "Not enough footage either side: this plays as a hard cut.".to_string(),
                (None, true) => String::new(),
            };
            for l in wrap_lines(ui, &note, font(11.5), w, 3) {
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(11.5), MUTED);
                y += 16.0;
            }
            if has_override {
                let rw = pill_size(ui, "Use the default", true).x;
                if pill(ui, Id::new("tr_reset"), Rect::from_min_size(pos2(x, y + 2.0), vec2(rw, 26.0)), "Use the default", false, true, true).clicked() {
                    self.ed.as_mut().unwrap().commit(|p| {
                        p.set_transition(t, None);
                    });
                }
                y += 32.0;
            }
            if let Some(st) = pick {
                self.ed.as_mut().unwrap().commit(|p| {
                    p.set_transition(t, Some(st));
                });
            }
        }
        if cut.is_none() {
            y += 6.0;
            let hint = if self.ed.as_ref().unwrap().sel_shot().is_some() {
                "No cut leads into this shot on the final picture (it is the first shot, or its group is off screen there). Select another shot, or click a ◆ on the edit, to give that cut its own transition."
            } else {
                "Select a shot, or click a ◆ on the edit, to give that cut its own transition."
            };
            for l in wrap_lines(ui, hint, font(11.5), w, 4) {
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(11.5), MUTED);
                y += 16.0;
            }
        }
        y += 8.0;
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Project default", bold(12.0), LABEL);
        y += 22.0;
        let (ny, pick) = transition_picker(ui, x, y, w, "tr_default", def.unwrap_or_default(), fps);
        y = ny;
        if let Some(st) = pick {
            self.ed.as_mut().unwrap().commit(|p| p.set_default_transition(Some(st)));
        }
        let hint = "For every cut without its own. Auto-cut and the AI cut use it too.";
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, hint, font(11.5), MUTED);
        y + 18.0
    }

    /// Camera groups: the selected shot at the level being edited, with a chip per choice.
    fn selected_group_shot(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let (sel, idx, choices, level) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.sel_shot(), ed.sel, ed.choices(), ed.level())
        };
        let (Some(s), Some(_)) = (sel, idx) else {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Click a shot in the timeline.", font(12.5), MUTED);
            return y + 28.0;
        };
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &format!("{} – {}  ·  {:.1}s", fmt(s.start_ms as f64, true), fmt(s.end_ms as f64, true), s.len() as f64 / 1000.0), mono(12.0), LABEL);
        y += 26.0;
        let per = choices.len().clamp(1, 4);
        let bw = ((w - 6.0 * (per as f32 - 1.0)) / per as f32).max(40.0);
        let mut set: Option<Pick> = None;
        for (k, &c) in choices.iter().enumerate() {
            let (col_i, row) = (k % per, k / per);
            let r = Rect::from_min_size(pos2(x + col_i as f32 * (bw + 6.0), y + row as f32 * 38.0), vec2(bw, 32.0));
            let (badge, col, name) = crate::timeline::pick_look(&self.ed.as_ref().unwrap().project, level, c);
            let on = s.pick == c;
            let resp = ui.interact(r, Id::new(("shot_pick", k)), Sense::click());
            fill(ui, r, 8, if on { col } else if resp.hovered() { RAISE } else { PANEL2 });
            border(ui, r, 8, if on { col } else { LINE });
            let b = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(18.0, 16.0));
            fill(ui, b, 4, if on { ON_BADGE } else { col });
            label(ui, b.center(), Align2::CENTER_CENTER, &badge, bold(10.5), if on { col } else { ON_BADGE });
            // short name: a group's first word ("Sam · Vocals" shows "Sam")
            let short = if matches!(c, Pick::Group(_)) { name.split(|ch: char| ch == '·' || ch == '-').next().unwrap_or(&name).trim().to_string() } else { name };
            let nm = ellipsize(ui, &short, font(11.5), r.width() - 34.0);
            label(ui, pos2(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, &nm, if on { bold(11.5) } else { font(11.5) }, if on { ON_BADGE } else { LABEL });
            if resp.clicked() {
                set = Some(c);
            }
        }
        y += ((choices.len() + per - 1) / per) as f32 * 38.0 + 4.0;
        if let Some(c) = set {
            let ed = self.ed.as_mut().unwrap();
            ed.commit(|p| p.set_shot(level, s.start_ms, s.end_ms, c));
            ed.sel = ed.project.shot_at(level, s.start_ms);
        }
        let sw = pill_size(ui, "Split at playhead", true).x;
        let r = Rect::from_min_size(pos2(x, y), vec2(sw, 28.0));
        if pill(ui, Id::new("i_split"), r, "Split at playhead", false, true, true).clicked() {
            self.split_here();
        }
        let dw = pill_size(ui, "Delete shot", true).x;
        let r2 = Rect::from_min_size(pos2(r.right() + 8.0, y), vec2(dw, 28.0));
        if pill(ui, Id::new("i_del"), r2, "Delete shot", false, true, true).clicked() {
            self.delete_selected();
        }
        y += 28.0 + 6.0;
        let hint = match level {
            Level::Group(g) => {
                let ed = self.ed.as_ref().unwrap();
                format!("Press 1–{} to cut between {}'s cameras. Esc goes back to the song.", ed.project.groups[g].members.len().min(9), ed.project.groups[g].name)
            }
            Level::Song => "Double-click a group, or press Enter, to cut inside it.".to_string(),
        };
        for l in wrap_lines(ui, &hint, font(11.5), w, 3) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(11.5), MUTED);
            y += 16.0;
        }
        y + 6.0
    }

    fn tab_sync(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        if self.ed.as_ref().unwrap().project.has_master() {
            return self.tab_sync_music(ctx, ui, x, y, w);
        }
        section_title(ui, pos2(x, y), "Camera sync");
        y += 22.0;
        for l in wrap_lines(ui, "Cameras are lined up by listening for the same sound in each file. If one looks off, nudge it by eye against the waveform in the timeline.", font(12.0), w, 5) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        let busy = self.ed.as_ref().unwrap().syncing.is_some();
        let bw = text_w(ui, if busy { "Lining up…" } else { "Re-sync by sound" }, bold(13.0)) + 30.0 + 25.0;
        let b = Rect::from_min_size(pos2(x, y), vec2(bw, 34.0));
        if primary(ui, Id::new("s_resync"), b, if busy { "Lining up…" } else { "Re-sync by sound" }, Some(&self.icons), "sync").clicked() && !busy {
            self.resync(ctx);
        }
        y += 34.0 + 18.0;

        let n = self.ed.as_ref().unwrap().project.angles.len();
        let frame_ms = {
            let ed = self.ed.as_ref().unwrap();
            let fps = ed.project.angles.iter().map(|a| a.fps).fold(0.0f32, f32::max).max(1.0);
            (1000.0 / fps as f64).round() as i64
        };
        let mut nudge: Option<(usize, i64)> = None;
        let mut clear_manual: Option<usize> = None;
        for i in 0..n {
            let (name, off, score, manual, has_audio, first) = {
                let a = &self.ed.as_ref().unwrap().project.angles[i];
                (a.name.clone(), a.offset_ms, a.sync_score, a.sync_manual, a.has_audio, i == 0)
            };
            let card = Rect::from_min_size(pos2(x, y), vec2(w, 108.0));
            fill(ui, card, 12, PANEL2);
            border(ui, card, 12, LINE);
            let b = Rect::from_min_size(card.min + vec2(12.0, 12.0), vec2(22.0, 20.0));
            fill(ui, b, 6, angle_color(i));
            label(ui, b.center(), Align2::CENTER_CENTER, &letter(i), bold(12.0), ON_BADGE);
            let nm = ellipsize(ui, &name, bold(13.0), w - 150.0);
            label(ui, pos2(b.right() + 10.0, b.center().y), Align2::LEFT_CENTER, &nm, bold(13.0), TEXT);
            let (st, col) = if !has_audio {
                ("no audio".to_string(), WARN)
            } else if manual {
                ("by hand".to_string(), MUTED)
            } else if first && score == 0.0 {
                ("reference".to_string(), MUTED)
            } else if score >= GOOD_SCORE {
                (format!("strong match ({score:.0})"), OK)
            } else {
                (format!("weak match ({score:.1})"), WARN)
            };
            label(ui, pos2(card.right() - 12.0, b.center().y), Align2::RIGHT_CENTER, &st, font(11.5), col);
            label(ui, pos2(card.left() + 14.0, card.top() + 54.0), Align2::LEFT_CENTER, &format!("Starts {:+.3}s on the timeline", off as f64 / 1000.0), mono(12.0), LABEL);
            // nudge buttons
            let labels = [("−100ms", -100i64), (&*format!("−1f"), -frame_ms), (&*format!("+1f"), frame_ms), ("+100ms", 100)];
            let bw = (w - 24.0 - 3.0 * 6.0) / 4.0;
            for (j, (lab, d)) in labels.iter().enumerate() {
                let r = Rect::from_min_size(pos2(card.left() + 12.0 + j as f32 * (bw + 6.0), card.bottom() - 12.0 - 28.0), vec2(bw, 28.0));
                if pill(ui, Id::new(("nudge", i, j)), r, lab, false, true, true).clicked() {
                    nudge = Some((i, *d));
                }
            }
            if manual {
                let r = Rect::from_min_size(pos2(card.right() - 12.0 - 70.0, card.top() + 44.0), vec2(70.0, 20.0));
                let resp = ui.interact(r, Id::new(("unmanual", i)), Sense::click());
                label(ui, r.center(), Align2::CENTER_CENTER, "Auto again", font(11.0), if resp.hovered() { ACCENT2 } else { MUTED });
                if resp.clicked() {
                    clear_manual = Some(i);
                }
            }
            y += 108.0 + 10.0;
        }
        if let Some((i, d)) = nudge {
            self.nudge_camera(i, d);
        }
        if let Some(i) = clear_manual {
            self.ed.as_mut().unwrap().commit(|p| p.angles[i].sync_manual = false);
            self.resync(ctx);
        }
        y += 6.0;
        section_title(ui, pos2(x, y), "Sound");
        y += 22.0;
        let audio = self.ed.as_ref().unwrap().project.audio;
        let name = self.ed.as_ref().unwrap().project.angles[audio].name.clone();
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &format!("The edit uses the microphone of {} {}.", letter(audio), name), font(12.0), LABEL);
        y += 22.0;
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Change it with the speaker button on a camera.", font(11.5), MUTED);
        y + 24.0
    }

    /// Music projects: every take against the song, with what the sync found and a way to fix it.
    fn tab_sync_music(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        section_title(ui, pos2(x, y), "Sync to the song");
        y += 22.0;
        let (song, song_ms) = {
            let m = self.ed.as_ref().unwrap().project.master.clone().unwrap_or_default();
            (std::path::Path::new(&m.path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), m.duration_ms)
        };
        let nm = ellipsize(ui, &format!("Song: {song} ({})", master_project::clock(song_ms as i64)), font(12.0), w);
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &nm, font(12.0), LABEL);
        y += 22.0;
        for l in wrap_lines(ui, "The song is the clock and the only sound. Each take is matched to it by ear. A take that fits more than one place (a repeated chorus) or fits nowhere stays hidden until you place it.", font(12.0), w, 5) {
            label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), MUTED);
            y += 17.0;
        }
        y += 8.0;
        let busy = self.ed.as_ref().unwrap().syncing.is_some();
        let txt = if busy { "Syncing…" } else { "Sync again" };
        let bw = text_w(ui, txt, bold(13.0)) + 30.0 + 25.0;
        if primary(ui, Id::new("s_resync"), Rect::from_min_size(pos2(x, y), vec2(bw, 34.0)), txt, Some(&self.icons), "sync").clicked() && !busy {
            self.resync(ctx);
        }
        y += 34.0 + 18.0;

        let frame_ms = {
            let fps = self.ed.as_ref().unwrap().project.angles.iter().map(|a| a.fps).fold(0.0f32, f32::max).max(1.0);
            (1000.0 / fps as f64).round() as i64
        };
        let n = self.ed.as_ref().unwrap().project.angles.len();
        let mut place: Option<(usize, i64)> = None;
        let mut auto_again: Option<usize> = None;
        for i in 0..n {
            let a = self.ed.as_ref().unwrap().project.angles[i].clone();
            let covered: u64 = a.coverage.iter().map(|(s, e)| e - s).sum();
            let pct = if song_ms > 0 { 100.0 * covered as f64 / song_ms as f64 } else { 0.0 };
            let ambiguous = a.sync_status == SyncStatus::Ambiguous;
            let h = 112.0 + if ambiguous { 34.0 } else { 0.0 };
            let card = Rect::from_min_size(pos2(x, y), vec2(w, h));
            fill(ui, card, 12, PANEL2);
            border(ui, card, 12, if a.sync_status.usable() { LINE } else { WARN });
            let b = Rect::from_min_size(card.min + vec2(12.0, 12.0), vec2(22.0, 20.0));
            fill(ui, b, 6, angle_color(i));
            label(ui, b.center(), Align2::CENTER_CENTER, &letter(i), bold(12.0), ON_BADGE);
            let nm = ellipsize(ui, &a.name, bold(13.0), w - 150.0);
            label(ui, pos2(b.right() + 10.0, b.center().y), Align2::LEFT_CENTER, &nm, bold(13.0), TEXT);
            let (st, col) = match a.sync_status {
                SyncStatus::Confident => ("synced", OK),
                SyncStatus::Manual => ("placed by hand", MUTED),
                SyncStatus::Ambiguous => ("pick a place", WARN),
                SyncStatus::Failed => (if a.has_audio { "no match" } else { "no audio" }, WARN),
                SyncStatus::Unsynced => ("not synced yet", MUTED),
            };
            label(ui, pos2(card.right() - 12.0, b.center().y), Align2::RIGHT_CENTER, st, font(11.5), col);
            let line = if a.sync_status == SyncStatus::Failed {
                "No place in the song matches. Nudge it in by hand.".to_string()
            } else {
                format!("Starts {} · drift {:+.0} ppm · covers {:.0}%", master_project::clock(a.offset_ms), a.drift_ppm, pct)
            };
            label(ui, pos2(card.left() + 14.0, card.top() + 54.0), Align2::LEFT_CENTER, &line, mono(11.5), LABEL);
            let mut by = card.top() + 70.0;
            if ambiguous {
                // one button per place the take could belong
                let k = a.candidates.len().clamp(1, 3);
                let cw = (w - 24.0 - (k as f32 - 1.0) * 6.0) / k as f32;
                for (j, c) in a.candidates.iter().take(3).enumerate() {
                    let r = Rect::from_min_size(pos2(card.left() + 12.0 + j as f32 * (cw + 6.0), by), vec2(cw, 28.0));
                    if pill(ui, Id::new(("cand", i, j)), r, &format!("Use {}", master_project::clock(c.offset_ms)), false, true, true).clicked() {
                        place = Some((i, c.offset_ms));
                    }
                }
                by += 34.0;
            }
            let _ = by;
            let labels = [("−100ms", -100i64), ("−1f", -frame_ms), ("+1f", frame_ms), ("+100ms", 100)];
            let nbw = (w - 24.0 - 3.0 * 6.0) / 4.0;
            for (j, (lab, d)) in labels.iter().enumerate() {
                let r = Rect::from_min_size(pos2(card.left() + 12.0 + j as f32 * (nbw + 6.0), card.bottom() - 12.0 - 28.0), vec2(nbw, 28.0));
                if pill(ui, Id::new(("nudge", i, j)), r, lab, false, true, true).clicked() {
                    place = Some((i, a.offset_ms + d));
                }
            }
            if a.sync_status == SyncStatus::Manual {
                let r = Rect::from_min_size(pos2(card.right() - 12.0 - 70.0, card.top() + 44.0), vec2(70.0, 20.0));
                let resp = ui.interact(r, Id::new(("unmanual", i)), Sense::click());
                label(ui, r.center(), Align2::CENTER_CENTER, "Auto again", font(11.0), if resp.hovered() { ACCENT2 } else { MUTED });
                if resp.clicked() {
                    auto_again = Some(i);
                }
            }
            y += h + 10.0;
        }
        if let Some((i, off)) = place {
            self.place_take(i, off);
        }
        if let Some(i) = auto_again {
            self.ed.as_mut().unwrap().commit(|p| master_project::unplace(p, i));
            self.resync(ctx);
        }
        y
    }

    /// Music projects: put a take at `offset_ms` on the song by hand and record it in sync.json.
    pub fn place_take(&mut self, i: usize, offset_ms: i64) {
        let Some(ed) = &mut self.ed else { return };
        ed.commit(|p| master_project::place(p, i, offset_ms));
        ed.save();
        if let Ok(r) = master_project::current_report(&ed.dir, &ed.project) {
            let f = master_project::report_file(&ed.dir);
            let _ = stagehand_core::store::write_json(&f, &r);
            self.sync_mtime = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        }
    }

    /// Move a camera on the timeline by `delta` ms and remember it was set by hand.
    pub fn nudge_camera(&mut self, i: usize, delta: i64) {
        if self.ed.as_ref().map_or(false, |ed| ed.project.has_master()) {
            let off = self.ed.as_ref().unwrap().project.angles[i].offset_ms;
            return self.place_take(i, off + delta);
        }
        let Some(ed) = &mut self.ed else { return };
        let mut shift = 0i64;
        ed.commit(|p| {
            p.angles[i].offset_ms += delta;
            p.angles[i].sync_manual = true;
            shift = p.rebase();
        });
        if shift != 0 {
            let words: Vec<_> = ed.words.iter().map(|w| stagehand_core::transcript::Word(w.0.clone(), (w.1 as i64 + shift).max(0) as u32, (w.2 as i64 + shift).max(0) as u32)).collect();
            ed.set_words(words);
            ed.t = (ed.t + shift as f64).max(0.0);
            let _ = stagehand_core::store::save_transcript(&ed.dir, &stagehand_core::transcript::Transcript { model: ed.project.model.clone(), words: ed.words.clone() });
        }
    }

    fn tab_export(&mut self, ctx: &egui::Context, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let _ = ctx;
        let (size, codec, dir, shots, out_len, src_dim, st) = {
            let ed = self.ed.as_ref().unwrap();
            let (fw, fh) = engine::frame_size(&ed.project, 0);
            (ed.project.export.size.clone(), ed.project.export.codec.clone(), ed.project.export.dir.clone(), ed.project.segs.len(), ed.project.export_trim().map_or(ed.out_len(), |t| (t.out_ms - t.in_ms) as f64), (fw, fh), ed.export.clone())
        };
        section_title(ui, pos2(x, y), "Export");
        y += 22.0;
        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &format!("{} · {} shot{} · all cameras mixed into one video", fmt(out_len, false), shots, if shots == 1 { "" } else { "s" }), font(12.0), LABEL);
        y += 32.0;

        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Size", font(12.5), MUTED);
        y += 22.0;
        let sizes = ["Source", "4K", "1080p", "720p"];
        let cur = match size.as_str() {
            "source" => 0,
            "2160" => 1,
            "720" => 3,
            _ => 2,
        };
        let sw = (w - 2.0) / 4.0;
        let pad = (sw - text_w(ui, "1080p", font(13.0))) / 2.0;
        if let Some(i) = seg(ui, Id::new("exp_size"), pos2(x, y), &sizes, cur, pad.max(4.0), 30.0, 13.0) {
            let v = ["source", "2160", "1080", "720"][i].to_string();
            self.ed.as_mut().unwrap().commit(|p| p.export.size = v);
        }
        y += 38.0;
        let (ow, oh) = match size.as_str() {
            "source" => src_dim,
            s => engine::frame_size(&self.ed.as_ref().unwrap().project, s.parse().unwrap_or(1080)),
        };
        label(ui, pos2(x, y + 6.0), Align2::LEFT_CENTER, &format!("{ow} × {oh}, {} fps", engine::out_fps(&self.ed.as_ref().unwrap().project)), font(11.5), MUTED);
        y += 28.0;

        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Format", font(12.5), MUTED);
        y += 22.0;
        let curc = if codec == "hevc" { 1 } else { 0 };
        if let Some(i) = seg(ui, Id::new("exp_codec"), pos2(x, y), &["H.264 (compatible)", "HEVC (smaller)"], curc, 14.0, 30.0, 13.0) {
            let v = ["h264", "hevc"][i].to_string();
            self.ed.as_mut().unwrap().commit(|p| p.export.codec = v);
        }
        y += 44.0;

        label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, "Save to", font(12.5), MUTED);
        y += 22.0;
        let shown = ellipsize(ui, &dir.replace(&std::env::var("HOME").unwrap_or_default(), "~"), font(12.0), w - 100.0);
        let fr = Rect::from_min_size(pos2(x, y), vec2(w - 84.0, 30.0));
        fill(ui, fr, 7, BG);
        border(ui, fr, 7, LINE);
        label(ui, pos2(fr.left() + 10.0, fr.center().y), Align2::LEFT_CENTER, &shown, font(12.0), LABEL);
        let cr = Rect::from_min_size(pos2(fr.right() + 6.0, y), vec2(78.0, 30.0));
        if pill(ui, Id::new("exp_dir"), cr, "Change…", false, true, true).clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                let v = p.to_string_lossy().into_owned();
                self.ed.as_mut().unwrap().commit(|pr| pr.export.dir = v);
            }
        }
        y += 48.0;

        if st.running {
            let bar = Rect::from_min_size(pos2(x, y), vec2(w, 8.0));
            fill(ui, bar, 4, LINE2);
            fill(ui, Rect::from_min_size(bar.min, vec2(bar.width() * (st.pct / 100.0).clamp(0.0, 1.0), 8.0)), 4, ACCENT);
            label(ui, pos2(x, y + 24.0), Align2::LEFT_CENTER, &format!("Rendering… {}%", st.pct.round() as i32), font(12.5), LABEL);
            let cw = text_w(ui, "Cancel", font(13.0)) + 28.0;
            let cr = Rect::from_min_size(pos2(x + w - cw, y + 12.0), vec2(cw, 28.0));
            if pill(ui, Id::new("exp_cancel"), cr, "Cancel", false, true, true).clicked() {
                self.cancel_export.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            y += 56.0;
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        } else {
            let b = Rect::from_min_size(pos2(x, y), vec2(w, 40.0));
            if primary(ui, Id::new("exp_go"), b, "Export video  ⌘E", Some(&self.icons), "upload").clicked() {
                self.pending_export = true;
            }
            y += 40.0 + 14.0;
        }
        if let Some(e) = &st.error {
            for l in wrap_lines(ui, &format!("Export failed: {e}"), font(12.0), w, 4) {
                label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, &l, font(12.0), DANGER);
                y += 17.0;
            }
        }
        if let Some(p) = &st.path {
            y += 4.0;
            let name = std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            self.icons.paint(ui, "check", Rect::from_min_size(pos2(x, y + 1.0), vec2(14.0, 14.0)), OK);
            label(ui, pos2(x + 22.0, y + 8.0), Align2::LEFT_CENTER, &ellipsize(ui, &name, font(12.5), w - 30.0), font(12.5), TEXT);
            y += 28.0;
            let rw = text_w(ui, "Show in Finder", font(13.0)) + 28.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(rw, 30.0));
            if pill(ui, Id::new("exp_reveal"), r, "Show in Finder", false, true, true).clicked() {
                let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
            }
            let pw = text_w(ui, "Open", font(13.0)) + 28.0;
            let r2 = Rect::from_min_size(pos2(r.right() + 8.0, y), vec2(pw, 30.0));
            if pill(ui, Id::new("exp_open"), r2, "Open", false, true, true).clicked() {
                let _ = std::process::Command::new("open").arg(p).spawn();
            }
            y += 38.0;
        }
        let _ = Color32::WHITE;
        y
    }
}

/// A label, a value and a slider on one row group. Returns the next y.
#[allow(clippy::too_many_arguments)]
fn slider_row(ui: &mut Ui, name: &str, value: &str, x: f32, y: f32, w: f32, v: &mut f32, min: f32, max: f32, step: f32, id: &str) -> f32 {
    label(ui, pos2(x, y + 8.0), Align2::LEFT_CENTER, name, font(12.5), LABEL);
    label(ui, pos2(x + w, y + 8.0), Align2::RIGHT_CENTER, value, mono(12.0), MUTED);
    let r = Rect::from_min_size(pos2(x - 7.0, y + 20.0), vec2(w + 14.0, 22.0));
    slider(ui, Id::new(id), r, v, min, max, step);
    y + 46.0
}

/// A row of looks and, unless it is a hard cut, a row of lengths. Returns the new bottom and the
/// style picked this frame, if any.
fn transition_picker(ui: &mut Ui, x: f32, mut y: f32, w: f32, id: &str, cur: TransitionStyle, fps: Fps) -> (f32, Option<TransitionStyle>) {
    let names = [
        (TransitionKind::Cut, "Cut"),
        (TransitionKind::Fade, "Dissolve"),
        (TransitionKind::Fadeblack, "Dip to black"),
        (TransitionKind::Fadewhite, "Dip to white"),
        (TransitionKind::Wipeleft, "Wipe left"),
        (TransitionKind::Wiperight, "Wipe right"),
    ];
    let mut picked = None;
    let kind = if cur.is_cut() { TransitionKind::Cut } else { cur.kind };
    let mut cx = x;
    for (k, name) in names {
        let pw = pill_size(ui, name, true).x;
        if cx + pw > x + w && cx > x {
            cx = x;
            y += 32.0;
        }
        let r = Rect::from_min_size(pos2(cx, y), vec2(pw, 26.0));
        if pill(ui, Id::new((id, "kind", k.name())), r, name, kind == k, true, true).clicked() && kind != k {
            let dur = if cur.dur_ms > 0 { cur.dur_ms } else { frames_to_ms(fps, DEFAULT_FRAMES) };
            picked = Some(TransitionStyle { kind: k, dur_ms: if k == TransitionKind::Cut { 0 } else { dur } });
        }
        cx += pw + 6.0;
    }
    y += 32.0;
    if kind != TransitionKind::Cut {
        let now = fps.nearest_frame(cur.dur_ms);
        let mut cx = x;
        for f in PRESET_FRAMES {
            let name = format!("{f} frames");
            let pw = pill_size(ui, &name, true).x;
            let r = Rect::from_min_size(pos2(cx, y), vec2(pw, 26.0));
            if pill(ui, Id::new((id, "len", f)), r, &name, now == f, true, true).clicked() && now != f {
                picked = Some(TransitionStyle { kind, dur_ms: frames_to_ms(fps, f) });
            }
            cx += pw + 6.0;
        }
        y += 32.0;
    }
    (y, picked)
}
