//! The editor screen: top bar, camera list and the preview stage. The inspector and timeline live in
//! their own modules.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, Ui};

use crate::app::{App, Modal};
use crate::engine;
use crate::home::ellipsize;
use crate::theme::*;
use stagehand_core::project::{letter, now_ms, Level, Pick};
use stagehand_core::store;

pub fn fmt(ms: f64, tenths: bool) -> String {
    let ms = ms.max(0.0);
    let s = ms / 1000.0;
    let h = (s / 3600.0).floor();
    let m = ((s - h * 3600.0) / 60.0).floor();
    let r = s - h * 3600.0 - m * 60.0;
    let base = if h > 0.0 { format!("{}:{:02}:{:02}", h as u64, m as u64, r.floor() as u64) } else { format!("{}:{:02}", m as u64, r.floor() as u64) };
    if tenths {
        format!("{base}.{}", ((r % 1.0) * 10.0).floor() as u64)
    } else {
        base
    }
}

pub fn open_url(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

impl App {
    pub fn editor_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        let n = self.ed.as_ref().map_or(1, |e| e.project.angles.len());
        let tl_h = (40.0 + 26.0 + 36.0 + n as f32 * 48.0 + 24.0).clamp(250.0, full.height() * 0.55);
        let top = Rect::from_min_size(full.min, vec2(full.width(), 48.0));
        let tl = Rect::from_min_max(pos2(full.left(), full.bottom() - tl_h), full.max);
        let main = Rect::from_min_max(pos2(full.left(), top.bottom()), pos2(full.right(), tl.top()));
        let cams = Rect::from_min_size(main.min, vec2(284.0, main.height()));
        let side = Rect::from_min_max(pos2(main.right() - 324.0, main.top()), main.max);
        let stage = Rect::from_min_max(pos2(cams.right(), main.top()), pos2(side.left(), main.bottom()));

        self.stage_ui(ctx, ui, stage);
        self.cameras_ui(ctx, ui, cams);
        self.inspector_ui(ctx, ui, side);
        self.timeline_ui(ctx, ui, tl);
        self.top_ui(ctx, ui, top);
    }

    // ───────── top bar
    fn top_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        fill(ui, rect, 0, PANEL);
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE));
        let drag = ui.interact(rect, Id::new("top_drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let inner = Rect::from_min_max(pos2(rect.left() + 82.0, rect.top()), pos2(rect.right() - 14.0, rect.bottom()));
        let mut row = Row::new(inner, 8.0);

        let r = row.left(32.0, 32.0);
        row.x -= 4.0;
        if icon_button(ui, &self.icons, Id::new("gh_link"), r, "github", false, "Stagehand on GitHub").clicked() {
            open_url("https://github.com/benraduk/stagehand-ai");
        }
        // Projects
        let pw = 6.0 + 16.0 + 4.0 + text_w(ui, "Projects", font(13.0)) + 10.0;
        let pr = row.left(pw, 32.0);
        let resp = ui.interact(pr, Id::new("btn_home"), Sense::click());
        if resp.hovered() {
            fill(ui, pr, 7, RAISE);
        }
        self.icons.paint(ui, "back", Rect::from_min_size(pos2(pr.left() + 6.0, pr.center().y - 8.0), vec2(16.0, 16.0)), if resp.hovered() { Color32::WHITE } else { ICON });
        label(ui, pos2(pr.left() + 26.0, pr.center().y), Align2::LEFT_CENTER, "Projects", font(13.0), if resp.hovered() { Color32::WHITE } else { LABEL });
        if resp.clicked() {
            self.pending_home = true;
        }
        // title
        let (title, editing) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.project.title.clone(), ed.editing_title.clone())
        };
        row.x -= 4.0;
        if let Some(mut buf) = editing {
            let tr = row.left(320.0, 28.0);
            let te = egui::TextEdit::singleline(&mut buf);
            fill(ui, tr, 6, BG);
            border(ui, tr, 6, ACCENT2);
            let out = field(ui, tr, te, font(13.5), 8.0);
            let ed = self.ed.as_mut().unwrap();
            if (!out.has_focus() && !out.gained_focus() && out.lost_focus()) || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let v = buf.trim().to_string();
                if !v.is_empty() && v != ed.project.title {
                    ed.commit(|p| p.title = v);
                }
                ed.editing_title = None;
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                ed.editing_title = None;
            } else {
                ed.editing_title = Some(buf);
                out.request_focus();
            }
        } else {
            let tw = (text_w(ui, &title, bold(13.5)) + 18.0).min(inner.width() * 0.34);
            let tr = row.left(tw, 30.0);
            ui.painter().vline(tr.left(), tr.y_range(), Stroke::new(1.0, LINE2));
            let resp = ui.interact(tr, Id::new("title"), Sense::click());
            if resp.hovered() {
                fill(ui, tr, 6, alpha(Color32::WHITE, 0.06));
                ctx.set_cursor_icon(egui::CursorIcon::Text);
            }
            let shown = ellipsize(ui, &title, bold(13.5), tw - 18.0);
            label(ui, pos2(tr.left() + 9.0, tr.center().y), Align2::LEFT_CENTER, &shown, bold(13.5), TEXT);
            if resp.clicked() {
                self.ed.as_mut().unwrap().editing_title = Some(title);
            }
        }
        // background job chips
        let chips: Vec<String> = {
            let ed = self.ed.as_ref().unwrap();
            let mut c = Vec::new();
            if let Some(p) = ed.syncing {
                c.push(format!("Lining up cameras {}%", p.round() as i32));
            }
            if let Some(p) = ed.previews {
                c.push(format!("Building previews {}%", p.round() as i32));
            }
            if let Some(p) = ed.proxies {
                c.push(format!("Making 720p proxies {}%", p.round() as i32));
            }
            if let Some((what, p)) = &ed.transcribing {
                c.push(format!("{what} {}%", p.round() as i32));
            }
            c
        };
        for t in chips {
            let w = text_w(ui, &t, font(11.5)) + 18.0;
            row.x += 4.0;
            let cr = row.left(w, 22.0);
            border(ui, cr, 11, alpha(ACCENT2, 0.45));
            label(ui, cr.center(), Align2::CENTER_CENTER, &t, font(11.5), ACCENT2);
        }
        if self.ed.as_ref().unwrap().project.has_master() {
            row.x += 6.0;
            self.tempo_ui(ui, &mut row);
        }

        // right side, from the edge inwards: Export, redo, undo, Claude
        let running = self.ed.as_ref().unwrap().export.running;
        let ex_label = if running { "Exporting…".to_string() } else { "Export".to_string() };
        let ew = text_w(ui, &ex_label, bold(13.0)) + 30.0 + 25.0;
        let er = row.right(ew, 34.0);
        if primary(ui, Id::new("btn_export"), er, &ex_label, Some(&self.icons), "upload").clicked() {
            self.ed.as_mut().unwrap().tab = crate::state::Tab::Export;
            if !running {
                self.pending_export = true;
            }
        }
        let rr = row.right(32.0, 32.0);
        if icon_button(ui, &self.icons, Id::new("btn_redo"), rr, "redo", false, "Redo (⇧⌘Z)").clicked() {
            self.ed.as_mut().unwrap().redo();
        }
        let ur = row.right(32.0, 32.0);
        if icon_button(ui, &self.icons, Id::new("btn_undo"), ur, "undo", false, "Undo (⌘Z)").clicked() {
            self.ed.as_mut().unwrap().undo();
        }
        let live = self.claude_seen.map_or(false, |t| now_ms().saturating_sub(t) < 10 * 60 * 1000);
        let lab = if live { "Claude connected" } else { "Connect Claude" };
        let cw = text_w(ui, lab, font(13.0)) + 11.0 * 2.0 + 8.0 + 7.0 + 2.0;
        let cr = row.right(cw, pill_size(ui, lab, false).y);
        let resp = pill(ui, Id::new("btn_claude"), cr, "", false, false, true);
        let dot = pos2(cr.left() + 11.0 + 4.0, cr.center().y);
        if live {
            ui.painter().circle_filled(dot, 7.0, alpha(OK, 0.18));
            ui.painter().circle_filled(dot, 4.0, OK);
        } else {
            ui.painter().circle_filled(dot, 4.0, DOT);
        }
        label(ui, pos2(cr.left() + 11.0 + 8.0 + 7.0, cr.center().y), Align2::LEFT_CENTER, lab, font(13.0), SOFT);
        let tip = match (live, self.claude_seen) {
            (true, Some(t)) => format!("Claude (stagehand-mcp) last called the app {} ago", ago(now_ms().saturating_sub(t))),
            (false, Some(t)) => format!("Claude has not called the app for {}. Let Claude edit with you (MCP)", ago(now_ms().saturating_sub(t))),
            _ => "Claude has not connected yet. Let Claude edit with you (MCP)".to_string(),
        };
        if resp.on_hover_text(tip).clicked() {
            self.modal = Modal::Connect { result: None, mcp_path: App::mcp_path(), mcp_exists: std::path::Path::new(&App::mcp_path()).exists() };
        }
    }

    /// Music projects: the song's tempo and time signature, editable in place. A change is one undo
    /// step on the project, so the ruler, snapping, auto-cut, the AI cut and MCP all follow it.
    fn tempo_ui(&mut self, ui: &mut Ui, row: &mut Row) {
        use stagehand_core::beats::Tempo;
        let (bpm, bpb, user_set, editing, detected) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.beats.as_ref().map(|b| b.bpm), ed.project.beats_per_bar(), ed.project.tempo.is_some(), ed.editing_bpm.clone(), ed.detected_beats.clone())
        };
        let base = {
            let ed = self.ed.as_ref().unwrap();
            ed.project.tempo.unwrap_or_else(|| Tempo::from_detected(ed.detected_beats.as_ref()))
        };
        // BPM
        if let Some(mut buf) = editing {
            let tr = row.left(92.0, 26.0);
            fill(ui, tr, 6, BG);
            border(ui, tr, 6, ACCENT2);
            let out = field(ui, tr, egui::TextEdit::singleline(&mut buf), font(12.5), 8.0);
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.ed.as_mut().unwrap().editing_bpm = None;
            } else if enter || (out.lost_focus() && !out.gained_focus()) {
                let mut t = base;
                let ed = self.ed.as_mut().unwrap();
                ed.editing_bpm = None;
                match buf.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace()).parse::<f64>() {
                    Ok(v) if v.is_finite() && v > 0.0 => {
                        t.bpm = v;
                        ed.set_tempo(Some(t));
                    }
                    _ => {}
                }
            } else {
                self.ed.as_mut().unwrap().editing_bpm = Some(buf);
                out.request_focus();
            }
        } else {
            let txt = match bpm {
                Some(b) => format!("{b:.1} BPM"),
                None => "— BPM".to_string(),
            };
            let w = text_w(ui, &txt, font(12.5)) + 22.0;
            let r = row.left(w, 26.0);
            let resp = pill(ui, Id::new("tb_bpm"), r, &txt, user_set, true, true);
            let tip = if user_set { "Tempo you set. Click to change it; ⌘Z undoes." } else { "Tempo found in the song. Click to correct it." };
            if resp.on_hover_text(tip).clicked() {
                self.ed.as_mut().unwrap().editing_bpm = Some(bpm.map(|b| format!("{b:.1}")).unwrap_or_else(|| "120".into()));
            }
        }
        // time signature: click to step through 2/4 .. 7/4
        row.x += 2.0;
        let ts = format!("{bpb}/4");
        let w = text_w(ui, &ts, font(12.5)) + 22.0;
        let r = row.left(w, 26.0);
        if pill(ui, Id::new("tb_meter"), r, &ts, user_set, true, true).on_hover_text("Beats in a bar. Click to change it.").clicked() {
            let mut t = base;
            t.beats_per_bar = if t.beats_per_bar >= 7 { 2 } else { t.beats_per_bar + 1 };
            self.ed.as_mut().unwrap().set_tempo(Some(t));
        }
        // back to what was found in the song
        if user_set && detected.is_some() {
            row.x += 2.0;
            let r = row.left(26.0, 26.0);
            if pill(ui, Id::new("tb_tempo_reset"), r, "↺", false, true, true).on_hover_text("Use the tempo found in the song").clicked() {
                self.ed.as_mut().unwrap().set_tempo(None);
            }
        }
    }

    // ───────── camera list
    fn cameras_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        if self.ed.as_ref().unwrap().project.grouped() {
            return self.groups_ui(ctx, ui, rect);
        }
        fill(ui, rect, 0, PANEL);
        ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, LINE));
        let head = Rect::from_min_size(rect.min, vec2(rect.width() - 1.0, 52.0));
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, LINE));
        let count = self.ed.as_ref().unwrap().project.angles.len();
        label(ui, pos2(head.left() + 16.0, head.center().y), Align2::LEFT_CENTER, &format!("{count} camera{}", if count == 1 { "" } else { "s" }), bold(13.5), TEXT);
        let plus = Rect::from_center_size(pos2(head.right() - 12.0 - 16.0, head.center().y), vec2(32.0, 32.0));
        if icon_button(ui, &self.icons, Id::new("add_cam"), plus, "plus", false, "Add cameras").clicked() {
            if let Some(ps) = rfd::FileDialog::new().add_filter("Video", &["mp4", "mov", "m4v"]).pick_files() {
                let paths = ps.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
                self.add_cameras(ctx, paths);
            }
        }
        // music projects with several takes: group them (one group per player, say)
        if self.ed.as_ref().unwrap().project.has_master() && count > 2 {
            let gw = pill_size(ui, "Group", true).x;
            let gr = Rect::from_min_size(pos2(plus.left() - 6.0 - gw, head.center().y - 14.0), vec2(gw, 28.0));
            if pill(ui, Id::new("group_cams"), gr, "Group", false, true, true).on_hover_text("Group cameras, e.g. one group per band member, and cut inside and between groups").clicked() {
                self.open_group_setup();
            }
        }

        let list = Rect::from_min_max(pos2(rect.left(), head.bottom()), pos2(rect.right() - 1.0, rect.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("cam_list").max_rect(list));
        let mut cut: Option<usize> = None;
        let mut audio: Option<usize> = None;
        let mut remove: Option<usize> = None;
        let mut start_rename: Option<usize> = None;
        let mut commit_rename: Option<(usize, String)> = None;
        egui::ScrollArea::vertical().id_salt("cam_list_scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let top0 = ui.cursor().min.y;
            let mut y = top0 + 12.0;
            let (t, shown, selected_angle) = {
                let ed = self.ed.as_ref().unwrap();
                (ed.t as u64, ed.project.angle_at(ed.t as u64), ed.sel_seg().map(|s| s.angle))
            };
            let _ = selected_angle;
            let n = self.ed.as_ref().unwrap().project.angles.len();
            for i in 0..n {
                let (name, w, h, fps, off, score, manual, is_audio, covers, note, has_audio) = {
                    let a = &self.ed.as_ref().unwrap().project.angles[i];
                    (a.name.clone(), a.width, a.height, a.fps, a.offset_ms, a.sync_score, a.sync_manual, self.ed.as_ref().unwrap().project.audio == i, a.covers(t), a.note.clone(), a.has_audio)
                };
                let card = Rect::from_min_size(pos2(list.left() + 12.0, y), vec2(list.width() - 24.0, 92.0));
                let live = shown == Some(i);
                let resp = ui.interact(card, Id::new(("cam", i)), Sense::click());
                fill(ui, card, 12, if resp.hovered() { PANEL2 } else { alpha(PANEL2, 0.6) });
                border(ui, card, 12, if live { ACCENT } else if resp.hovered() { LINE2 } else { LINE });
                if live {
                    border(ui, card.shrink(1.0), 11, alpha(ACCENT, 0.35));
                }
                // still of this camera at the playhead
                let th = Rect::from_min_size(card.min + vec2(10.0, 10.0), vec2(104.0, 58.0));
                fill(ui, th, 7, BG);
                let tex = self.thumb(ctx, i, t);
                if let Some(id) = tex.filter(|_| covers) {
                    ui.painter().image(id, th, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                } else {
                    label(ui, th.center(), Align2::CENTER_CENTER, if covers { "…" } else { "no footage" }, font(11.0), MUTED);
                }
                border(ui, th, 7, alpha(Color32::BLACK, 0.5));
                // letter badge on the still
                let badge = Rect::from_min_size(th.min + vec2(5.0, 5.0), vec2(20.0, 18.0));
                fill(ui, badge, 5, angle_color(i));
                label(ui, badge.center(), Align2::CENTER_CENTER, &letter(i), bold(11.5), ON_BADGE);

                let tx = th.right() + 12.0;
                let tw = card.right() - tx - 36.0;
                let renaming = self.ed.as_ref().unwrap().rename.as_ref().filter(|r| r.0 == i).map(|r| r.1.clone());
                if let Some(mut buf) = renaming {
                    let nr = Rect::from_min_size(pos2(tx - 4.0, card.top() + 8.0), vec2(tw + 6.0, 24.0));
                    fill(ui, nr, 5, BG);
                    border(ui, nr, 5, ACCENT2);
                    let te = egui::TextEdit::singleline(&mut buf);
                    let out = field(ui, nr, te, font(13.0), 6.0);
                    out.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) || out.lost_focus() {
                        commit_rename = Some((i, buf.clone()));
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        commit_rename = Some((i, name.clone()));
                    } else if let Some(r) = self.ed.as_mut().unwrap().rename.as_mut() {
                        r.1 = buf;
                    }
                } else {
                    let nm = ellipsize(ui, &name, bold(13.0), tw);
                    label(ui, pos2(tx, card.top() + 20.0), Align2::LEFT_CENTER, &nm, bold(13.0), TEXT);
                    let name_hit = Rect::from_min_size(pos2(tx - 2.0, card.top() + 8.0), vec2(tw, 24.0));
                    if ui.interact(name_hit, Id::new(("camname", i)), Sense::click()).double_clicked() {
                        start_rename = Some(i);
                    }
                }
                label(ui, pos2(tx, card.top() + 40.0), Align2::LEFT_CENTER, &format!("{w}×{h} · {:.0}fps", fps), font(11.5), MUTED);
                // sync status
                let music = self.ed.as_ref().unwrap().project.has_master();
                let status = self.ed.as_ref().unwrap().project.angles[i].sync_status;
                let (stxt, scol) = if music {
                    use stagehand_core::project::SyncStatus as S;
                    match status {
                        S::Confident => (format!("{} · synced to song", stagehand_core::master_project::clock(off)), OK),
                        S::Manual => (format!("{} · set by hand", stagehand_core::master_project::clock(off)), MUTED),
                        S::Ambiguous => ("Pick its place in Sync".to_string(), WARN),
                        S::Failed => ("Not synced · place it in Sync".to_string(), WARN),
                        S::Unsynced => ("Not synced yet".to_string(), MUTED),
                    }
                } else if i == 0 && off == 0 && score == 0.0 {
                    ("Reference".to_string(), MUTED)
                } else if !has_audio {
                    ("No audio · not synced".to_string(), WARN)
                } else if manual {
                    (format!("{:+.2}s · set by hand", off as f64 / 1000.0), MUTED)
                } else if score >= stagehand_core::sync::GOOD_SCORE {
                    (format!("{:+.2}s · synced", off as f64 / 1000.0), OK)
                } else if score > 0.0 {
                    (format!("{:+.2}s · check sync", off as f64 / 1000.0), WARN)
                } else {
                    ("Reference".to_string(), MUTED)
                };
                label(ui, pos2(tx, card.top() + 58.0), Align2::LEFT_CENTER, &stxt, font(11.5), scol);
                // key hint
                if i < 9 {
                    let kh = Rect::from_min_size(pos2(card.right() - 10.0 - 18.0, card.top() + 10.0), vec2(18.0, 18.0));
                    border(ui, kh, 5, LINE2);
                    label(ui, kh.center(), Align2::CENTER_CENTER, &format!("{}", i + 1), font(11.0), MUTED);
                }
                // bottom row: audio source and note
                let ar = Rect::from_min_size(pos2(card.left() + 10.0, card.bottom() - 22.0), vec2(card.width() - 20.0, 16.0));
                let abtn = Rect::from_min_size(ar.min, vec2(if music { 0.0 } else { 80.0 }, 16.0));
                if !music {
                    let aresp = ui.interact(abtn.expand(3.0), Id::new(("cam_audio", i)), Sense::click());
                    self.icons.paint(ui, "speaker", Rect::from_min_size(abtn.min + vec2(0.0, 1.0), vec2(14.0, 14.0)), if is_audio { ACCENT2 } else if aresp.hovered() { LABEL } else { HINT });
                    label(ui, pos2(abtn.left() + 18.0, abtn.center().y), Align2::LEFT_CENTER, if is_audio { "Sound" } else { "Use sound" }, font(11.0), if is_audio { ACCENT2 } else if aresp.hovered() { LABEL } else { HINT });
                    if aresp.clicked() && has_audio {
                        audio = Some(i);
                    }
                }
                if !note.is_empty() {
                    let nt = ellipsize(ui, &note, font(11.0), ar.width() - 92.0);
                    label(ui, pos2(abtn.right() + 8.0, abtn.center().y), Align2::LEFT_CENTER, &nt, font(11.0), MUTED);
                }
                // remove
                if resp.hovered() && n > 1 {
                    let x = Rect::from_min_size(pos2(card.right() - 28.0, card.bottom() - 28.0), vec2(22.0, 22.0));
                    let xr = ui.interact(x, Id::new(("cam_x", i)), Sense::click());
                    self.icons.paint(ui, "trash", Rect::from_center_size(x.center(), vec2(14.0, 14.0)), if xr.hovered() { DANGER_HOVER } else { MUTED });
                    if xr.clicked() {
                        remove = Some(i);
                    }
                }
                if resp.clicked() && ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| p.y < card.bottom() - 26.0) {
                    cut = Some(i);
                }
                y += 92.0 + 10.0;
            }
            // hint
            y += 6.0;
            let hint = "Click a camera (or press its number) to cut to it at the playhead. Drag across a camera's lane in the timeline to use it for that stretch.";
            for l in wrap_lines(ui, hint, font(11.5), list.width() - 36.0, 6) {
                label(ui, pos2(list.left() + 18.0, y + 8.0), Align2::LEFT_CENTER, &l, font(11.5), HINT);
                y += 16.0;
            }
            ui.allocate_rect(Rect::from_min_max(pos2(list.left(), top0), pos2(list.right(), y + 20.0)), Sense::hover());
        });
        if let Some(i) = cut {
            self.cut_to(i);
        }
        if let Some(i) = audio {
            let ed = self.ed.as_mut().unwrap();
            if ed.project.audio != i {
                ed.commit(|p| p.audio = i);
            }
        }
        if let Some(i) = remove {
            let name = self.ed.as_ref().unwrap().project.angles[i].name.clone();
            self.modal = Modal::ConfirmRemoveAngle { idx: i, name };
        }
        if let Some(i) = start_rename {
            let ed = self.ed.as_mut().unwrap();
            ed.rename = Some((i, ed.project.angles[i].name.clone()));
        }
        if let Some((i, v)) = commit_rename {
            let ed = self.ed.as_mut().unwrap();
            ed.rename = None;
            let v = v.trim().to_string();
            if !v.is_empty() && v != ed.project.angles[i].name {
                ed.commit(|p| p.angles[i].name = v);
            }
        }
    }


    // ───────── camera groups panel
    fn groups_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        let _ = ctx;
        fill(ui, rect, 0, PANEL);
        ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, LINE));
        let head = Rect::from_min_size(rect.min, vec2(rect.width() - 1.0, 52.0));
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, LINE));
        let (ng, nc) = {
            let p = &self.ed.as_ref().unwrap().project;
            (p.groups.len(), p.angles.len())
        };
        let title = format!("{ng} group{} · {nc} cam{}", if ng == 1 { "" } else { "s" }, if nc == 1 { "" } else { "s" });
        label(ui, pos2(head.left() + 16.0, head.center().y), Align2::LEFT_CENTER, &title, bold(13.5), TEXT);
        let ew = pill_size(ui, "Edit groups", true).x;
        let er = Rect::from_min_size(pos2(head.right() - 12.0 - ew, head.center().y - 14.0), vec2(ew, 28.0));
        if pill(ui, Id::new("edit_groups"), er, "Edit groups", false, true, true).clicked() {
            self.open_group_setup();
        }

        let list = Rect::from_min_max(pos2(rect.left(), head.bottom()), pos2(rect.right() - 1.0, rect.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("group_list").max_rect(list));
        let mut cut_cam: Option<usize> = None;
        let mut cut_pick: Option<Pick> = None;
        let mut open: Option<usize> = None;
        let mut fold: Option<String> = None;
        egui::ScrollArea::vertical().id_salt("group_list_scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let top0 = ui.cursor().min.y;
            let mut y = top0 + 12.0;
            let ed = self.ed.as_ref().unwrap();
            let p = &ed.project;
            let t = ed.t as u64;
            let level = ed.level();
            let on_screen = p.pick_at(t);
            let w = list.width() - 24.0;
            // one card per group, then the cameras in no group
            let mut cards: Vec<(Option<usize>, String, Color32, Vec<usize>, String)> = p
                .groups
                .iter()
                .enumerate()
                .map(|(g, gr)| (Some(g), gr.name.clone(), group_color(gr.color), gr.members.clone(), gr.id.clone()))
                .collect();
            let loose: Vec<usize> = (0..p.angles.len()).filter(|&a| p.group_of(a).is_none()).collect();
            if !loose.is_empty() {
                cards.push((None, "Not in a group".to_string(), MUTED, loose, "loose".to_string()));
            }
            for (gi, name, col, members, key) in cards {
                let folded = ed.folded.contains(&key);
                let rows = if folded { 0 } else { members.len() };
                let card = Rect::from_min_size(pos2(list.left() + 12.0, y), vec2(w, 40.0 + rows as f32 * 28.0 + if rows > 0 { 8.0 } else { 0.0 }));
                let live_here = gi.map_or(false, |g| on_screen == Some(Pick::Group(g)));
                let inside = gi.map_or(false, |g| level == Level::Group(g));
                fill(ui, card, 12, PANEL2);
                if inside {
                    ui.painter().rect_stroke(card, egui::CornerRadius::same(12), Stroke::new(2.0, col), egui::StrokeKind::Inside);
                } else if live_here {
                    ui.painter().rect_stroke(card, egui::CornerRadius::same(12), Stroke::new(1.5, col), egui::StrokeKind::Inside);
                } else {
                    border(ui, card, 12, LINE);
                }
                // header: badge, name, count, chevron
                let hr = Rect::from_min_size(card.min, vec2(card.width() - 30.0, 40.0));
                let hresp = ui.interact(hr, Id::new(("grp_head", &key)), Sense::click());
                let b = Rect::from_min_size(pos2(card.left() + 12.0, card.top() + 11.0), vec2(20.0, 18.0));
                if let Some(g) = gi {
                    fill(ui, b, 5, col);
                    label(ui, b.center(), Align2::CENTER_CENTER, &letter(g), bold(11.5), ON_BADGE);
                }
                let nx = if gi.is_some() { b.right() + 8.0 } else { card.left() + 12.0 };
                let count = format!("{} cam{}", members.len(), if members.len() == 1 { "" } else { "s" });
                let cw = text_w(ui, &count, font(11.5));
                let nm = ellipsize(ui, &name, bold(13.0), card.right() - 40.0 - cw - nx);
                label(ui, pos2(nx, b.center().y), Align2::LEFT_CENTER, &nm, bold(13.0), if gi.is_some() { TEXT } else { MUTED });
                label(ui, pos2(card.right() - 34.0, b.center().y), Align2::RIGHT_CENTER, &count, font(11.5), MUTED);
                let chev = Rect::from_center_size(pos2(card.right() - 18.0, b.center().y), vec2(20.0, 20.0));
                let cresp = ui.interact(chev, Id::new(("grp_fold", &key)), Sense::click());
                label(ui, chev.center(), Align2::CENTER_CENTER, if folded { "›" } else { "⌄" }, bold(13.0), if cresp.hovered() { TEXT } else { MUTED });
                if cresp.clicked() {
                    fold = Some(key.clone());
                }
                if let Some(g) = gi {
                    if hresp.double_clicked() {
                        open = Some(g);
                    } else if hresp.clicked() {
                        cut_pick = Some(Pick::Group(g));
                    }
                    hresp.on_hover_text("Click to cut to this group. Double-click (or Enter) to cut inside it.");
                }
                // camera rows
                if !folded {
                    let live_cam = gi.and_then(|g| p.inner_at(g, t));
                    for (k, &a) in members.iter().enumerate() {
                        let r = Rect::from_min_size(pos2(card.left() + 8.0, card.top() + 40.0 + k as f32 * 28.0), vec2(card.width() - 16.0, 26.0));
                        let resp = ui.interact(r, Id::new(("grp_cam", a)), Sense::click());
                        let live = if gi.is_some() { live_cam == Some(a) } else { on_screen == Some(Pick::Angle(a)) };
                        if live {
                            fill(ui, r, 6, alpha(RAISE, 0.6));
                        } else if resp.hovered() {
                            fill(ui, r, 6, alpha(RAISE, 0.35));
                        }
                        let (badge, bcol) = if gi.is_some() { (format!("{}", k + 1), member_color(col, k)) } else { (letter(a), angle_color(a)) };
                        let nb = Rect::from_min_size(pos2(r.left() + 6.0, r.center().y - 8.0), vec2(18.0, 16.0));
                        fill(ui, nb, 4, bcol);
                        label(ui, nb.center(), Align2::CENTER_CENTER, &badge, bold(10.5), ON_BADGE);
                        let usable = p.usable(a);
                        let cam = ellipsize(ui, &p.angles[a].name, font(12.5), r.width() - 70.0);
                        label(ui, pos2(nb.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &cam, font(12.5), if usable { LABEL } else { MUTED });
                        if live {
                            label(ui, pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, "live", font(11.0), OK);
                        } else if !usable {
                            label(ui, pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, "not synced", font(11.0), WARN);
                        }
                        if resp.clicked() && usable {
                            cut_cam = Some(a);
                        }
                    }
                }
                y = card.bottom() + 12.0;
            }
            y += 4.0;
            let hint = "Click a group to cut to it, or a camera to cut to it inside its group. Press 1–9 to cut at the level you are on. Enter steps into the group on screen, Esc steps back out.";
            for l in wrap_lines(ui, hint, font(11.5), list.width() - 36.0, 6) {
                label(ui, pos2(list.left() + 18.0, y + 8.0), Align2::LEFT_CENTER, &l, font(11.5), HINT);
                y += 16.0;
            }
            ui.allocate_rect(Rect::from_min_max(pos2(list.left(), top0), pos2(list.right(), y + 20.0)), Sense::hover());
        });
        if let Some(k) = fold {
            let ed = self.ed.as_mut().unwrap();
            if !ed.folded.remove(&k) {
                ed.folded.insert(k);
            }
        }
        if let Some(g) = open {
            self.open_group(g);
        } else if let Some(p) = cut_pick {
            // from the whole song's point of view
            let ed = self.ed.as_mut().unwrap();
            let keep = ed.level;
            ed.level = Level::Song;
            self.cut_to_pick(p);
            let ed = self.ed.as_mut().unwrap();
            ed.level = keep;
            ed.sel = ed.shot_at_playhead();
        } else if let Some(a) = cut_cam {
            self.cut_to(a);
            let ed = self.ed.as_mut().unwrap();
            ed.sel = ed.shot_at_playhead();
        }
    }

    // ───────── stage
    fn stage_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        let bar_h = 56.0;
        let bar = Rect::from_min_size(pos2(rect.left(), rect.bottom() - bar_h), vec2(rect.width(), bar_h));
        let area = Rect::from_min_max(rect.min + vec2(20.0, 18.0), pos2(rect.right() - 20.0, bar.top() - 8.0));
        let (aw, ah) = {
            let ed = self.ed.as_ref().unwrap();
            let (w, h) = engine::frame_size(&ed.project, 720);
            (w as f32, h as f32)
        };
        let scale = (area.width() / aw).min(area.height() / ah).max(0.05);
        let view = Rect::from_center_size(area.center(), vec2(aw * scale, ah * scale));
        let ppp = ctx.pixels_per_point();
        let px = (((view.width() * ppp) as usize).min(1280).max(160) & !1, ((view.height() * ppp) as usize).min(1280).max(90) & !1);
        {
            let ed = self.ed.as_mut().unwrap();
            self.player.tick(ctx, ed, px);
        }
        fill(ui, view, 10, STAGE);
        if let Some(tex) = &self.player.tex {
            ui.painter().image(tex.id(), view, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            let msg = match &self.player.error {
                Some(e) => e.clone(),
                None if self.ed.as_ref().unwrap().project.segs.is_empty() => "The edit is empty. Undo (⌘Z) or drag a camera lane to put footage back.".to_string(),
                None => "Loading the preview…".to_string(),
            };
            for (k, l) in wrap_lines(ui, &msg, font(13.0), view.width() - 48.0, 3).iter().enumerate() {
                label(ui, pos2(view.center().x, view.center().y + k as f32 * 18.0), Align2::CENTER_CENTER, l, font(13.0), MUTED);
            }
        }
        border(ui, view, 10, alpha(Color32::WHITE, 0.08));
        // angle viewer: every take (or, with camera groups, every group) in its cell; the live one
        // outlined; click to cut to it here; double-click a group to cut inside it
        if self.player.grid && self.player.tex.is_some() {
            let (cols, rows, cells, t, level, grouped, live_pick) = {
                let ed = self.ed.as_ref().unwrap();
                let level = ed.level();
                let (c, r, cells) = engine::angle_grid(&ed.project, level);
                let t = ed.t as u64;
                let live = match level {
                    Level::Group(g) => ed.project.inner_at(g, t).map(Pick::Angle),
                    Level::Song if ed.project.grouped() => ed.project.pick_at(t),
                    Level::Song => ed.project.angle_at(t).map(Pick::Angle),
                };
                (c, r, cells, t, level, ed.project.grouped(), live)
            };
            let (cw, ch) = (view.width() / cols as f32, view.height() / rows as f32);
            let mut cut: Option<Pick> = None;
            let mut open: Option<usize> = None;
            for (k, &p) in cells.iter().enumerate() {
                let cell = Rect::from_min_size(view.min + vec2((k % cols) as f32 * cw, (k / cols) as f32 * ch), vec2(cw, ch)).shrink(1.0);
                let resp = ui.interact(cell, Id::new(("angle_cell", k, level == Level::Song)), Sense::click());
                let (badge, col, name, covers, inner) = {
                    let ed = self.ed.as_ref().unwrap();
                    let pr = &ed.project;
                    match p {
                        Pick::Group(g) => {
                            let gr = &pr.groups[g];
                            let live_cam = pr.inner_at(g, t);
                            let covers = live_cam.map_or(false, |a| pr.angles[a].covers(t));
                            let inner = live_cam.map(|a| {
                                let k = gr.members.iter().position(|&m| m == a).unwrap_or(0);
                                (format!("{}", k + 1), member_color(group_color(gr.color), k), pr.angles[a].name.clone())
                            });
                            (letter(g), group_color(gr.color), gr.name.clone(), covers, inner)
                        }
                        Pick::Angle(a) => {
                            let (badge, col) = match level {
                                Level::Group(g) => {
                                    let gr = &pr.groups[g];
                                    let k = gr.members.iter().position(|&m| m == a).unwrap_or(0);
                                    (format!("{}", k + 1), member_color(group_color(gr.color), k))
                                }
                                _ => (letter(a), angle_color(a)),
                            };
                            (badge, col, pr.angles[a].name.clone(), pr.angles[a].covers(t), None)
                        }
                    }
                };
                if live_pick == Some(p) {
                    ui.painter().rect_stroke(cell, egui::CornerRadius::same(4), Stroke::new(3.0, col), egui::StrokeKind::Inside);
                } else if resp.hovered() && covers {
                    ui.painter().rect_stroke(cell, egui::CornerRadius::same(4), Stroke::new(1.5, alpha(Color32::WHITE, 0.6)), egui::StrokeKind::Inside);
                }
                if !covers {
                    label(ui, cell.center(), Align2::CENTER_CENTER, "no footage here", font(11.5), MUTED);
                }
                let b = Rect::from_min_size(cell.min + vec2(6.0, 6.0), vec2(20.0, 18.0));
                fill(ui, b, 5, col);
                label(ui, b.center(), Align2::CENTER_CENTER, &badge, bold(11.5), ON_BADGE);
                let nm = ellipsize(ui, &name, bold(11.5), cell.width() - 40.0);
                label(ui, pos2(b.right() + 6.0, b.center().y), Align2::LEFT_CENTER, &nm, bold(11.5), Color32::WHITE);
                // a group's cell: which of its cameras is live in its own cut, and how to step in
                if let Some((nb, ncol, cam)) = inner {
                    let cam = ellipsize(ui, &cam, font(11.5), (cell.width() - 60.0).max(20.0));
                    let w = text_w(ui, &cam, font(11.5)) + 36.0;
                    let chip = Rect::from_min_size(pos2(cell.left() + 6.0, cell.bottom() - 30.0), vec2(w, 24.0));
                    fill(ui, chip, 6, alpha(Color32::BLACK, 0.62));
                    let cb = Rect::from_min_size(chip.min + vec2(4.0, 4.0), vec2(18.0, 16.0));
                    fill(ui, cb, 4, ncol);
                    label(ui, cb.center(), Align2::CENTER_CENTER, &nb, bold(10.5), ON_BADGE);
                    label(ui, pos2(cb.right() + 6.0, chip.center().y), Align2::LEFT_CENTER, &cam, font(11.5), Color32::WHITE);
                    if resp.hovered() {
                        let hint = "↵ open group";
                        let hw = text_w(ui, hint, font(10.5)) + 14.0;
                        let hr = Rect::from_min_size(pos2(cell.right() - 6.0 - hw, cell.top() + 6.0), vec2(hw, 20.0));
                        fill(ui, hr, 5, alpha(Color32::BLACK, 0.62));
                        label(ui, hr.center(), Align2::CENTER_CENTER, hint, font(10.5), Color32::WHITE);
                    }
                }
                if resp.double_clicked() {
                    if let Pick::Group(g) = p {
                        open = Some(g);
                    }
                } else if resp.clicked() && (covers || matches!(p, Pick::Group(_))) {
                    cut = Some(p);
                }
            }
            if let Some(g) = open {
                self.open_group(g);
            } else if let Some(p) = cut {
                match p {
                    Pick::Angle(a) if !grouped => self.cut_to(a),
                    p => self.cut_to_pick(p),
                }
            }
        }
        // which camera is on air
        if !self.player.grid {
            let ed = self.ed.as_ref().unwrap();
            if let Some(a) = ed.project.angle_at(ed.t as u64) {
                let name = &ed.project.angles[a].name;
                let w = text_w(ui, name, bold(12.0)) + 44.0;
                let tag = Rect::from_min_size(view.min + vec2(12.0, 12.0), vec2(w, 26.0));
                fill(ui, tag, 8, alpha(Color32::BLACK, 0.62));
                let b = Rect::from_min_size(tag.min + vec2(5.0, 4.0), vec2(20.0, 18.0));
                fill(ui, b, 5, angle_color(a));
                label(ui, b.center(), Align2::CENTER_CENTER, &letter(a), bold(11.5), ON_BADGE);
                label(ui, pos2(b.right() + 8.0, tag.center().y), Align2::LEFT_CENTER, name, bold(12.0), Color32::WHITE);
            }
        }

        // transport
        fill(ui, bar, 0, Color32::TRANSPARENT);
        let (playing, t, out_t, out_len, dur, looping) = {
            let ed = self.ed.as_ref().unwrap();
            (self.player.playing(), ed.t, ed.plan.t_to_out(ed.t as u64) as f64, ed.out_len(), ed.duration(), ed.looping)
        };
        let cy = bar.center().y;
        let mid = bar.center().x;
        let prev = Rect::from_center_size(pos2(mid - 44.0, cy), vec2(34.0, 34.0));
        let play = Rect::from_center_size(pos2(mid, cy), vec2(44.0, 44.0));
        let next = Rect::from_center_size(pos2(mid + 44.0, cy), vec2(34.0, 34.0));
        if icon_button(ui, &self.icons, Id::new("tp_prev"), prev, "skip_back", false, "Previous shot (↑)").clicked() {
            self.step_shot(-1);
        }
        let pr = ui.interact(play, Id::new("tp_play"), Sense::click());
        fill(ui, play, 22, if pr.hovered() { ACCENT2 } else { ACCENT });
        self.icons.paint(ui, if playing { "pause" } else { "play" }, Rect::from_center_size(play.center() + if playing { vec2(0.0, 0.0) } else { vec2(1.5, 0.0) }, vec2(20.0, 20.0)), Color32::WHITE);
        if pr.clicked() {
            let ed = self.ed.as_mut().unwrap();
            self.player.toggle(ed);
        }
        if icon_button(ui, &self.icons, Id::new("tp_next"), next, "skip_next", false, "Next shot (↓)").clicked() {
            self.step_shot(1);
        }
        // time
        let tc = format!("{}", fmt(t, true));
        label(ui, pos2(rect.left() + 24.0, cy - 8.0), Align2::LEFT_CENTER, &tc, mono(15.0), TEXT);
        label(ui, pos2(rect.left() + 24.0, cy + 10.0), Align2::LEFT_CENTER, &format!("of {}", fmt(dur, false)), font(11.5), MUTED);
        let right = format!("Edit {}  /  {}", fmt(out_t, false), fmt(out_len, false));
        label(ui, pos2(rect.right() - 24.0, cy - 8.0), Align2::RIGHT_CENTER, &right, mono(12.0), LABEL);
        // loop
        let lw = text_w(ui, "Loop", font(12.0)) + 22.0;
        let lr = Rect::from_min_size(pos2(rect.right() - 24.0 - lw, cy + 3.0), vec2(lw, 22.0));
        if pill(ui, Id::new("tp_loop"), lr, "Loop", looping, true, true).clicked() {
            self.ed.as_mut().unwrap().looping = !looping;
        }
        // angle viewer (music projects)
        if self.ed.as_ref().unwrap().project.has_master() {
            let aw = text_w(ui, "Angles", font(12.0)) + 22.0;
            let ar = Rect::from_min_size(pos2(lr.left() - 6.0 - aw, cy + 3.0), vec2(aw, 22.0));
            let on = self.player.grid;
            if pill(ui, Id::new("tp_angles"), ar, "Angles", on, true, true).on_hover_text("Show every take at once; click one to cut to it (A)").clicked() {
                self.toggle_angles();
            }
        }
        // proxies: play the 720p copies while editing (only shown once there is one)
        let ed = self.ed.as_ref().unwrap();
        if ed.proxy_files.iter().any(Option::is_some) {
            let on = ed.use_proxies;
            let pw = text_w(ui, "Proxy", font(12.0)) + 22.0;
            let ar_w = if ed.project.has_master() { text_w(ui, "Angles", font(12.0)) + 22.0 + 6.0 } else { 0.0 };
            let pr = Rect::from_min_size(pos2(lr.left() - 6.0 - ar_w - pw, cy + 3.0), vec2(pw, 22.0));
            let tip = if on { "Playing 720p proxies while you edit. Export always uses the original files." } else { "Playing the original files. Turn on to play the lighter 720p proxies." };
            if pill(ui, Id::new("tp_proxy"), pr, "Proxy", on, true, true).on_hover_text(tip).clicked() {
                let ed = self.ed.as_mut().unwrap();
                ed.use_proxies = !on;
            }
        }
    }

    pub fn step_shot(&mut self, dir: i32) {
        let Some(ed) = &mut self.ed else { return };
        let shots = ed.shots();
        let n = shots.len() as i32;
        if n == 0 {
            return;
        }
        let cur = (ed.shot_at_playhead().or(ed.sel).unwrap_or(0) as i32).min(n - 1);
        // "previous" first returns to the start of the shot you are in
        let start = shots[cur as usize].start_ms as f64;
        let next = if dir < 0 && ed.t - start > 700.0 { cur } else { (cur + dir).clamp(0, n - 1) };
        ed.sel = Some(next as usize);
        let t = shots[next as usize].start_ms as f64;
        self.player.seek(ed, t);
    }
}

/// "12s", "4 min", "3 h", "2 days".
fn ago(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{} min", s / 60),
        3600..=172_799 => format!("{} h", s / 3600),
        _ => format!("{} days", s / 86_400),
    }
}

pub fn wrap_lines(ui: &Ui, text: &str, f: egui::FontId, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let trial = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if text_w(ui, &trial, f.clone()) > max_w && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        } else {
            cur = trial;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.truncate(max_lines);
    lines
}

#[allow(dead_code)]
fn _unused() -> std::path::PathBuf {
    store::home()
}
