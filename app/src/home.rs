//! The home screen: drop the camera files, pick a transcription model, reopen a project.

use eframe::egui::{self, epaint, pos2, vec2, Align2, Color32, Id, Pos2, Rect, Sense, Shape, Stroke, Ui};

use crate::app::{App, Modal};
use crate::theme::*;
use stagehand_core::project::letter;

pub fn rounded_path(rect: Rect, rad: f32) -> Vec<Pos2> {
    let mut pts = Vec::new();
    let corners = [
        (pos2(rect.right() - rad, rect.top() + rad), -90.0f32),
        (pos2(rect.right() - rad, rect.bottom() - rad), 0.0),
        (pos2(rect.left() + rad, rect.bottom() - rad), 90.0),
        (pos2(rect.left() + rad, rect.top() + rad), 180.0),
    ];
    for (c, start) in corners {
        for i in 0..=8 {
            let a = (start + i as f32 * 90.0 / 8.0).to_radians();
            pts.push(pos2(c.x + a.cos() * rad, c.y + a.sin() * rad));
        }
    }
    pts.push(pts[0]);
    pts
}

pub fn dashed_rounded(ui: &Ui, rect: Rect, rad: f32, stroke: Stroke) {
    let pts = rounded_path(rect, rad);
    for s in Shape::dashed_line(&pts, stroke, 6.0, 5.0) {
        ui.painter().add(s);
    }
}

pub fn ellipsize(ui: &Ui, s: &str, f: egui::FontId, max_w: f32) -> String {
    if text_w(ui, s, f.clone()) <= max_w {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && text_w(ui, &format!("{out}…"), f.clone()) > max_w {
        out.pop();
    }
    format!("{out}…")
}

pub fn fmt_long(ms: f64) -> String {
    let s = (ms / 1000.0).floor() as u64;
    let h = s / 3600;
    if h > 0 {
        format!("{h}:{:02}:{:02}", (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

impl App {
    pub fn home_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        // soft glow at the top
        let glow = GLOW;
        let mut mesh = epaint::Mesh::default();
        let h = full.height() * 0.55;
        let r = Rect::from_min_size(full.min, vec2(full.width(), h));
        mesh.colored_vertex(r.left_top(), glow);
        mesh.colored_vertex(r.right_top(), glow);
        mesh.colored_vertex(r.right_bottom(), BG);
        mesh.colored_vertex(r.left_bottom(), BG);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(Shape::mesh(mesh));

        // the whole top strip drags the window
        let drag = ui.interact(Rect::from_min_size(full.min, vec2(full.width(), 40.0)), Id::new("home_drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        let wrap_w = (full.width() - 64.0).min(860.0);
        let left = full.center().x - wrap_w / 2.0;
        let scroll_rect = Rect::from_min_max(pos2(full.left(), full.top() + 40.0), full.max);
        let mut open: Option<std::path::PathBuf> = None;
        let mut delete: Option<(String, String)> = None;
        let mut picked: Vec<String> = Vec::new();
        let mut start = false;
        let mut unstage: Option<usize> = None;
        let mut open_other = false;
        let mut change_dir = false;
        let mut reset_dir = false;
        let mut offline_click: Option<String> = None;

        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("home_list").max_rect(scroll_rect));
        egui::ScrollArea::vertical().id_salt("home_list_scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let top0 = ui.cursor().min.y;
            let mut y = top0 + 24.0;

            // brand
            let icon = Rect::from_min_size(pos2(left, y), vec2(64.0, 64.0));
            self.icons_app_icon(ui, icon);
            label(ui, pos2(left + 80.0, y + 22.0), Align2::LEFT_CENTER, "Stagehand", bold(26.0), TEXT);
            label(ui, pos2(left + 80.0, y + 48.0), Align2::LEFT_CENTER, "Every camera in, one cut out. Edit with Claude.", font(14.0), MUTED);
            y += 64.0 + 30.0;

            // drop zone
            let staged = self.home.staged.clone();
            let zone_h = if staged.is_empty() { 196.0 } else { 120.0 };
            let zone = Rect::from_min_size(pos2(left, y), vec2(wrap_w, zone_h));
            let over = self.home.drag_over;
            fill(ui, zone, 16, if over { alpha(ACCENT, 0.12) } else { alpha(PANEL, 0.6) });
            dashed_rounded(ui, zone, 16.0, Stroke::new(1.5, if over { ACCENT2 } else { LINE2 }));
            let cx = zone.center().x;
            let ty = if staged.is_empty() { zone.top() + 44.0 } else { zone.top() + 28.0 };
            self.icons.paint(ui, "film", Rect::from_center_size(pos2(cx, ty), vec2(32.0, 32.0)), TEXT);
            let title = if staged.is_empty() { "Drop your song and camera files here" } else { "Drop more files" };
            label(ui, pos2(cx, ty + 38.0), Align2::CENTER_CENTER, title, bold(16.0), TEXT);
            if staged.is_empty() {
                label(ui, pos2(cx, ty + 62.0), Align2::CENTER_CENTER, "MP4 or MOV per camera take. Add the mastered song (WAV, AIFF, FLAC…) to sync every take to it.", font(13.0), MUTED);
            }
            let btn_w = text_w(ui, "Choose files…", bold(13.0)) + 30.0;
            let btn = Rect::from_center_size(pos2(cx, zone.bottom() - if staged.is_empty() { 48.0 } else { 26.0 }), vec2(btn_w, 34.0));
            if primary(ui, Id::new("choose"), btn, "Choose files…", None, "").clicked() {
                if let Some(ps) = rfd::FileDialog::new().add_filter("Video and song", &["mp4", "mov", "m4v", "wav", "aif", "aiff", "flac", "mp3", "m4a"]).pick_files() {
                    picked = ps.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
                }
            }
            y += zone_h + 14.0;

            // the cameras chosen so far
            if !staged.is_empty() {
                let mut cam = 0usize;
                for (i, f) in staged.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(left, y), vec2(wrap_w, 40.0));
                    fill(ui, row, 10, PANEL);
                    border(ui, row, 10, LINE);
                    let badge = Rect::from_center_size(pos2(row.left() + 24.0, row.center().y), vec2(24.0, 24.0));
                    if crate::engine::is_audio_file(f) {
                        // the song: the clock every take is synced to
                        fill(ui, badge, 7, alpha(TEXT, 0.12));
                        border(ui, badge, 7, TEXT);
                        label(ui, badge.center(), Align2::CENTER_CENTER, "S", bold(12.0), TEXT);
                    } else {
                        fill(ui, badge, 7, alpha(angle_color(cam), 0.22));
                        border(ui, badge, 7, angle_color(cam));
                        label(ui, badge.center(), Align2::CENTER_CENTER, &letter(cam), bold(12.0), angle_color(cam));
                        cam += 1;
                    }
                    let name = ellipsize(ui, &file_name(f), font(13.0), wrap_w - 120.0);
                    label(ui, pos2(row.left() + 48.0, row.center().y), Align2::LEFT_CENTER, &name, font(13.0), TEXT);
                    let x = Rect::from_center_size(pos2(row.right() - 22.0, row.center().y), vec2(26.0, 26.0));
                    let xr = ui.interact(x, Id::new(("unstage", i)), Sense::click());
                    if xr.hovered() {
                        fill(ui, x, 6, RAISE);
                    }
                    self.icons.paint(ui, "x", Rect::from_center_size(x.center(), vec2(16.0, 16.0)), if xr.hovered() { TEXT } else { MUTED });
                    if xr.clicked() {
                        unstage = Some(i);
                    }
                    y += 46.0;
                }
                y += 4.0;
                let songs = staged.iter().filter(|f| crate::engine::is_audio_file(f)).count();
                let n = staged.len() - songs;
                let label_txt = if songs > 0 {
                    format!("Sync {n} take{} to the song", if n == 1 { "" } else { "s" })
                } else if n == 1 {
                    "Start with 1 camera".to_string()
                } else {
                    format!("Line up {n} cameras")
                };
                let bw = text_w(ui, &label_txt, bold(13.0)) + 44.0;
                let b = Rect::from_min_size(pos2(left, y), vec2(bw, 38.0));
                if primary(ui, Id::new("start"), b, &label_txt, Some(&self.icons), "sync").clicked() {
                    start = true;
                }
                y += 38.0 + 18.0;
            }

            // transcription
            label(ui, pos2(left + 2.0, y + 14.0), Align2::LEFT_CENTER, "Transcript", font(13.0), MUTED);
            let lw = text_w(ui, "Transcript", font(13.0)) + 12.0;
            if toggle(ui, Id::new("tr_toggle"), pos2(left + 2.0 + lw, y + 4.0), self.home.transcribe) {
                self.home.transcribe = !self.home.transcribe;
            }
            let mx = left + 2.0 + lw + 36.0 + 12.0;
            if self.home.transcribe {
                let m = &self.home.models[self.home.model_idx];
                let txt = format!("{} · {} · {}", m.label, m.id, if m.present { "ready".to_string() } else { format!("{} MB download", m.mb) });
                let sel = Rect::from_min_size(pos2(mx, y), vec2(300.0, 29.0));
                let resp = ui.interact(sel, Id::new("model_sel"), Sense::click());
                fill(ui, sel, 7, PANEL2);
                border(ui, sel, 7, if resp.hovered() { LINE2 } else { LINE });
                label(ui, pos2(sel.left() + 10.0, sel.center().y), Align2::LEFT_CENTER, &txt, font(13.0), TEXT);
                self.icons.paint(ui, "chev_down", Rect::from_center_size(pos2(sel.right() - 14.0, sel.center().y), vec2(11.0, 11.0)), MUTED);
                if resp.clicked() {
                    self.home.model_open = !self.home.model_open;
                }
                let hint = "Lets Claude read the show. Runs on this Mac.";
                label(ui, pos2(sel.right() + 14.0, y + 14.0), Align2::LEFT_CENTER, hint, font(13.0), MUTED);
                if self.home.model_open {
                    let menu = Rect::from_min_size(pos2(sel.left(), sel.bottom() + 4.0), vec2(sel.width(), 6.0 + 30.0 * self.home.models.len() as f32));
                    egui::Area::new(Id::new("model_menu")).order(egui::Order::Foreground).fixed_pos(menu.min).show(ctx, |ui| {
                        let (rect, _) = ui.allocate_exact_size(menu.size(), Sense::hover());
                        fill(ui, rect, 10, RAISE);
                        border(ui, rect, 10, LINE2);
                        for (i, m) in self.home.models.iter().enumerate() {
                            let row = Rect::from_min_size(pos2(rect.left() + 3.0, rect.top() + 3.0 + i as f32 * 30.0), vec2(rect.width() - 6.0, 30.0));
                            let r = ui.interact(row, Id::new(("model_row", i)), Sense::click());
                            if r.hovered() || i == self.home.model_idx {
                                fill(ui, row, 6, if r.hovered() { PANEL2 } else { PANEL });
                            }
                            let t = format!("{} · {} · {}", m.label, m.id, if m.present { "ready".to_string() } else { format!("{} MB download", m.mb) });
                            label(ui, pos2(row.left() + 8.0, row.center().y), Align2::LEFT_CENTER, &t, font(13.0), TEXT);
                            if r.clicked() {
                                self.home.model_idx = i;
                                self.home.model_open = false;
                            }
                        }
                    });
                    if ctx.input(|i| i.pointer.any_click()) && !ctx.input(|i| i.pointer.hover_pos().map_or(false, |p| menu.contains(p) || sel.contains(p))) {
                        self.home.model_open = false;
                    }
                }
            } else {
                label(ui, pos2(mx, y + 14.0), Align2::LEFT_CENTER, "Off: Auto-cut still works, but Claude will have no transcript.", font(13.0), MUTED);
            }
            y += 29.0 + 34.0;

            // projects, and where new ones are saved
            section_title(ui, pos2(left, y), "Projects");
            let ow = text_w(ui, "Open project…", font(12.0)) + 22.0;
            let orect = Rect::from_min_size(pos2(left + wrap_w - ow, y - 6.0), vec2(ow, 24.0));
            if pill(ui, Id::new("open_proj"), orect, "Open project…", false, true, true).on_hover_text("Open a Stagehand project folder from anywhere, an external drive included").clicked() {
                open_other = true;
            }
            y += 14.0 + 10.0;
            let chosen = stagehand_core::store::chosen_save_dir();
            let now = stagehand_core::store::save_dir();
            let shown = now.to_string_lossy().replace(&std::env::var("HOME").unwrap_or_default(), "~");
            let mut where_txt = format!("New projects are saved in {shown}");
            if let Some(c) = &chosen {
                if *c != now {
                    where_txt = format!("{} is not connected, so new projects go to {shown}", c.to_string_lossy());
                }
            }
            let where_txt = ellipsize(ui, &where_txt, font(12.0), wrap_w - 200.0);
            label(ui, pos2(left + 2.0, y + 10.0), Align2::LEFT_CENTER, &where_txt, font(12.0), MUTED);
            let cx0 = left + 2.0 + text_w(ui, &where_txt, font(12.0)) + 10.0;
            let cw0 = text_w(ui, "Change…", font(12.0)) + 22.0;
            if pill(ui, Id::new("save_dir"), Rect::from_min_size(pos2(cx0, y - 1.0), vec2(cw0, 22.0)), "Change…", false, true, true).on_hover_text("Choose where new projects (and their proxies) are saved, e.g. a Thunderbolt drive").clicked() {
                change_dir = true;
            }
            if chosen.is_some() {
                let rw = text_w(ui, "Use default", font(12.0)) + 22.0;
                if pill(ui, Id::new("save_dir_reset"), Rect::from_min_size(pos2(cx0 + cw0 + 6.0, y - 1.0), vec2(rw, 22.0)), "Use default", false, true, true).clicked() {
                    reset_dir = true;
                }
            }
            y += 22.0 + 14.0;
            if self.home.projects.is_empty() {
                label(ui, pos2(left + 2.0, y + 8.0), Align2::LEFT_CENTER, "Nothing yet. Drop your camera files above to start.", font(13.0), MUTED);
                y += 24.0;
            } else {
                let min_w = 260.0;
                let cols = (((wrap_w + 12.0) / (min_w + 12.0)).floor() as usize).max(1);
                let cw = (wrap_w - 12.0 * (cols as f32 - 1.0)) / cols as f32;
                let mut row_h = 0.0;
                for (i, p) in self.home.projects.iter().enumerate() {
                    let (col, row) = (i % cols, i / cols);
                    let extra = (!p.transcribed) as i32 + (p.missing > 0) as i32 + p.offline.is_some() as i32;
                    let h = 14.0 + 20.0 + 18.0 + extra as f32 * 18.0 + 14.0;
                    row_h = f32::max(row_h, h);
                    let rect = Rect::from_min_size(pos2(left + col as f32 * (cw + 12.0), y + row as f32 * (row_h + 12.0)), vec2(cw, h));
                    let resp = ui.interact(rect, Id::new(("proj", i)), Sense::click());
                    fill(ui, rect, 12, if resp.hovered() { PANEL2 } else { PANEL });
                    border(ui, rect, 12, if resp.hovered() { ACCENT } else { LINE });
                    let tw = rect.width() - 50.0;
                    let title = ellipsize(ui, &p.title, bold(14.0), tw);
                    label(ui, pos2(rect.left() + 16.0, rect.top() + 24.0), Align2::LEFT_CENTER, &title, bold(14.0), TEXT);
                    let sub = if p.offline.is_some() {
                        ellipsize(ui, &p.dir, font(12.0), tw)
                    } else {
                        format!("{} camera{} · {} · {} shot{}", p.angles, if p.angles == 1 { "" } else { "s" }, fmt_long(p.duration_ms as f64), p.shots, if p.shots == 1 { "" } else { "s" })
                    };
                    label(ui, pos2(rect.left() + 16.0, rect.top() + 46.0), Align2::LEFT_CENTER, &sub, font(12.0), MUTED);
                    let mut yy = rect.top() + 64.0;
                    if let Some(vol) = &p.offline {
                        label(ui, pos2(rect.left() + 16.0, yy), Align2::LEFT_CENTER, &format!("Drive “{vol}” not connected"), font(12.0), MUTED);
                        yy += 18.0;
                    }
                    if !p.transcribed {
                        label(ui, pos2(rect.left() + 16.0, yy), Align2::LEFT_CENTER, "No transcript", font(12.0), WARN);
                        yy += 18.0;
                    }
                    if p.missing > 0 {
                        label(ui, pos2(rect.left() + 16.0, yy), Align2::LEFT_CENTER, "A camera file moved", font(12.0), WARN);
                    }
                    let over = ui.rect_contains_pointer(rect);
                    let x = Rect::from_min_size(pos2(rect.right() - 32.0, rect.top() + 8.0), vec2(24.0, 24.0));
                    let xr = ui.interact(x, Id::new(("proj_x", i)), Sense::click());
                    if over && xr.hovered() {
                        fill(ui, x, 6, RAISE);
                    }
                    if over {
                        self.icons.paint(ui, "x", Rect::from_center_size(x.center(), vec2(16.0, 16.0)), if xr.hovered() { DANGER_HOVER } else { MUTED });
                    }
                    if xr.clicked() && p.offline.is_none() {
                        delete = Some((p.dir.clone(), p.title.clone()));
                    } else if resp.clicked() {
                        match &p.offline {
                            Some(vol) => offline_click = Some(vol.clone()),
                            None => open = Some(p.dir.clone().into()),
                        }
                    }
                }
                let rows = (self.home.projects.len() + cols - 1) / cols;
                y += rows as f32 * (row_h + 12.0);
            }
            ui.allocate_rect(Rect::from_min_max(pos2(left, top0), pos2(left + wrap_w, y + 60.0)), Sense::hover());
        });

        for p in picked {
            if !self.home.staged.contains(&p) {
                self.home.staged.push(p);
            }
        }
        if let Some(i) = unstage {
            self.home.staged.remove(i);
        }
        if start {
            let files = self.home.staged.clone();
            self.start_import(ctx, files);
        }
        if open_other {
            if let Some(d) = rfd::FileDialog::new().set_title("Open a Stagehand project").pick_folder() {
                // the project folder itself, or a folder holding one project
                let dir = if stagehand_core::store::project_file(&d).exists() {
                    Some(d)
                } else {
                    std::fs::read_dir(&d).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| stagehand_core::store::project_file(p).exists()))
                };
                match dir {
                    Some(dir) => open = Some(dir),
                    None => self.toast("That folder is not a Stagehand project"),
                }
            }
        }
        if change_dir {
            if let Some(d) = rfd::FileDialog::new().set_title("Save new projects in").pick_folder() {
                stagehand_core::store::set_save_dir(Some(&d));
                self.toast(format!("New projects will be saved in {}", d.display()));
            }
        }
        if reset_dir {
            stagehand_core::store::set_save_dir(None);
        }
        if let Some(vol) = offline_click {
            self.toast(format!("Connect the drive “{vol}” to open this project"));
        }
        if let Some(dir) = open {
            self.open_project(ctx, dir);
        }
        if let Some((dir, title)) = delete {
            self.modal = Modal::ConfirmDelete { dir, title };
        }
        if self.home.drag_over {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("drop_overlay")));
            p.rect_stroke(full.shrink(14.0), egui::CornerRadius::same(18), Stroke::new(2.0, ACCENT2), egui::StrokeKind::Inside);
        }
    }

    pub fn icons_app_icon(&self, ui: &Ui, rect: Rect) {
        if let Some(t) = &self.app_icon {
            ui.painter().image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
}
