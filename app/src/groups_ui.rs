//! Camera groups: the "Group your cameras" window. One group per player (or part of the stage);
//! each camera sits in one group at most. The edit cuts between groups, and each group keeps its
//! own cut of its cameras.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke};

use crate::app::{App, Modal};
use crate::home::{dashed_rounded, ellipsize};
use crate::modals::ghost_button;
use crate::theme::*;
use stagehand_core::groups::suggest_groups;
use stagehand_core::project::{letter, Level};

pub struct DraftGroup {
    pub name: String,
    pub color: u8,
    pub members: Vec<usize>,
}

pub struct GroupSetup {
    pub groups: Vec<DraftGroup>,
    /// Open popovers: the colour picker or the "add a camera" list of one group.
    pub color_open: Option<usize>,
    pub add_open: Option<usize>,
    pub note: String,
    /// Height the window took last frame (it is laid out top to bottom, then sized).
    pub h: f32,
}

const W: f32 = 640.0;

fn file_name(path: &str, name: &str) -> String {
    std::path::Path::new(path).file_name().and_then(|f| f.to_str()).filter(|f| !f.is_empty()).map_or_else(|| name.to_string(), str::to_string)
}

impl App {
    /// Open the group window with the project's groups, or (with none yet) a guess from file names.
    pub fn open_group_setup(&mut self) {
        let Some(ed) = &self.ed else { return };
        let p = &ed.project;
        let mut setup = GroupSetup { groups: Vec::new(), color_open: None, add_open: None, note: String::new(), h: 520.0 };
        if p.groups.is_empty() {
            let names: Vec<String> = p.angles.iter().map(|a| file_name(&a.path, &a.name)).collect();
            let found = suggest_groups(&names);
            setup.note = suggestion_note(&found);
            setup.groups = found.into_iter().enumerate().map(|(k, (name, members))| DraftGroup { name, color: k as u8 % 8, members }).collect();
        } else {
            setup.groups = p.groups.iter().map(|g| DraftGroup { name: g.name.clone(), color: g.color, members: g.members.clone() }).collect();
        }
        self.modal = Modal::Groups(Box::new(setup));
    }

    pub fn group_setup_ui(&mut self, ctx: &egui::Context) {
        let Some(ed) = &self.ed else {
            self.modal = Modal::None;
            return;
        };
        let names: Vec<String> = ed.project.angles.iter().map(|a| file_name(&a.path, &a.name)).collect();
        let usable: Vec<bool> = (0..names.len()).map(|a| ed.project.usable(a)).collect();
        let Modal::Groups(setup) = &mut self.modal else { return };
        let screen = ctx.content_rect();
        egui::Area::new(Id::new("scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, alpha(SCRIM, 0.68));
        });
        let mut done = false;
        let mut cancel = false;
        let h = setup.h.min(screen.height() - 40.0).max(300.0);
        egui::Area::new(Id::new("group_dialog")).order(egui::Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(W, h), Sense::hover());
            ui.painter().add(egui::epaint::Shadow { offset: [0, 24], blur: 70, spread: 0, color: alpha(Color32::BLACK, 0.55) }.as_shape(rect, r(14)));
            fill(ui, rect, 14, PANEL);
            border(ui, rect, 14, LINE2);
            let x = rect.left() + 24.0;
            let iw = rect.width() - 48.0;
            // buttons pinned to the bottom; the rest scrolls
            let foot_y = rect.bottom() - 24.0 - 34.0;
            let body = Rect::from_min_max(rect.min + vec2(0.0, 16.0), pos2(rect.right(), foot_y - 10.0));
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt("group_dialog_body").max_rect(body));
            let mut content_h = 0.0;
            egui::ScrollArea::vertical().id_salt("group_dialog_body_scroll").auto_shrink([false, false]).show(&mut child, |ui| {
                let top0 = ui.cursor().min.y;
                let mut y = top0 + 8.0;
                label(ui, pos2(x, y + 9.0), Align2::LEFT_CENTER, "Group your cameras", bold(17.0), TEXT);
                y += 30.0;
                for l in crate::editor::wrap_lines(ui, "Make one group per player or part of the stage. Each camera sits in one group at most. The edit cuts between groups, and each group keeps its own edit of its cameras.", font(13.0), iw, 3) {
                    label(ui, pos2(x, y + 9.0), Align2::LEFT_CENTER, &l, font(13.0), BODY);
                    y += 20.0;
                }
                y += 12.0;
                let sw = text_w(ui, "Suggest from file names", bold(13.0)) + 30.0 + 25.0;
                let sb = Rect::from_min_size(pos2(x, y), vec2(sw, 34.0));
                if primary(ui, Id::new("grp_suggest"), sb, "Suggest from file names", Some(&self.icons), "wand").clicked() {
                    let found = suggest_groups(&names);
                    setup.note = suggestion_note(&found);
                    if !found.is_empty() {
                        setup.groups = found.into_iter().enumerate().map(|(k, (name, members))| DraftGroup { name, color: k as u8 % 8, members }).collect();
                    }
                    setup.color_open = None;
                    setup.add_open = None;
                }
                if !setup.note.is_empty() {
                    let nt = ellipsize(ui, &setup.note, font(12.0), iw - sw - 12.0);
                    label(ui, pos2(sb.right() + 12.0, sb.center().y), Align2::LEFT_CENTER, &nt, font(12.0), MUTED);
                }
                y += 34.0 + 16.0;

                // one block per group
                let mut remove: Option<usize> = None;
                let mut add: Option<(usize, usize)> = None;
                let mut drop: Option<(usize, usize)> = None;
                let mut popover: Option<(Rect, usize, bool)> = None;
                for gi in 0..setup.groups.len() {
                    let col = group_color(setup.groups[gi].color);
                    let n = setup.groups[gi].members.len();
                    // chips, wrapped
                    let mut chips: Vec<(usize, String, f32)> = Vec::new();
                    for (k, &a) in setup.groups[gi].members.iter().enumerate() {
                        let nm = ellipsize(ui, &names[a], font(12.0), 220.0);
                        let w = text_w(ui, &nm, font(12.0)) + 30.0 + 22.0;
                        chips.push((k, nm, w));
                    }
                    let add_w = text_w(ui, "Add", font(12.0)) + 34.0;
                    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
                    let mut lx = 0.0;
                    for (i, c) in chips.iter().enumerate() {
                        if lx + c.2 > iw - 24.0 && !lines.last().unwrap().is_empty() {
                            lines.push(Vec::new());
                            lx = 0.0;
                        }
                        lines.last_mut().unwrap().push(i);
                        lx += c.2 + 8.0;
                    }
                    let add_wraps = lx + add_w > iw - 24.0;
                    let rows = lines.len() + if add_wraps { 1 } else { 0 };
                    let block = Rect::from_min_size(pos2(x, y), vec2(iw, 12.0 + 34.0 + 10.0 + rows as f32 * 34.0 + 4.0));
                    fill(ui, block, 10, PANEL2);
                    border(ui, block, 10, LINE);
                    // colour swatch with the group's letter
                    let sw = Rect::from_min_size(pos2(block.left() + 12.0, block.top() + 12.0), vec2(44.0, 32.0));
                    let sresp = ui.interact(sw, Id::new(("grp_sw", gi)), Sense::click());
                    fill(ui, sw, 7, col);
                    label(ui, pos2(sw.left() + 14.0, sw.center().y), Align2::CENTER_CENTER, &letter(gi), bold(13.0), ON_BADGE);
                    label(ui, pos2(sw.right() - 13.0, sw.center().y), Align2::CENTER_CENTER, "⌄", bold(12.0), ON_BADGE);
                    if sresp.clicked() {
                        setup.color_open = if setup.color_open == Some(gi) { None } else { Some(gi) };
                        setup.add_open = None;
                    }
                    // name
                    let nr = Rect::from_min_size(pos2(sw.right() + 8.0, sw.top()), vec2(220.0, 32.0));
                    fill(ui, nr, 7, BG);
                    border(ui, nr, 7, LINE2);
                    let te = egui::TextEdit::singleline(&mut setup.groups[gi].name).font(bold(13.0)).frame(egui::Frame::NONE).margin(vec2(10.0, 7.0)).hint_text("Group name");
                    ui.put(nr, te);
                    // count and trash
                    let tr = Rect::from_center_size(pos2(block.right() - 24.0, sw.center().y), vec2(24.0, 24.0));
                    let tresp = ui.interact(tr, Id::new(("grp_del", gi)), Sense::click());
                    self.icons.paint(ui, "trash", Rect::from_center_size(tr.center(), vec2(14.0, 14.0)), if tresp.hovered() { DANGER_HOVER } else { MUTED });
                    if tresp.clicked() {
                        remove = Some(gi);
                    }
                    label(ui, pos2(tr.left() - 8.0, sw.center().y), Align2::RIGHT_CENTER, &format!("{n} cam{}", if n == 1 { "" } else { "s" }), font(12.0), MUTED);
                    // chips
                    let mut cy = sw.bottom() + 10.0;
                    let mut cx = block.left() + 12.0;
                    for line in &lines {
                        cx = block.left() + 12.0;
                        for &i in line {
                            let (k, nm, w) = &chips[i];
                            let a = setup.groups[gi].members[*k];
                            let c = Rect::from_min_size(pos2(cx, cy), vec2(*w, 28.0));
                            fill(ui, c, 7, RAISE);
                            let b = Rect::from_min_size(pos2(c.left() + 6.0, c.center().y - 8.0), vec2(18.0, 16.0));
                            fill(ui, b, 4, member_color(col, *k));
                            label(ui, b.center(), Align2::CENTER_CENTER, &format!("{}", k + 1), bold(10.5), ON_BADGE);
                            label(ui, pos2(b.right() + 7.0, c.center().y), Align2::LEFT_CENTER, nm, font(12.0), if usable[a] { LABEL } else { MUTED });
                            let xr = Rect::from_center_size(pos2(c.right() - 12.0, c.center().y), vec2(16.0, 16.0));
                            let xresp = ui.interact(xr, Id::new(("grp_x", gi, a)), Sense::click());
                            label(ui, xr.center(), Align2::CENTER_CENTER, "×", bold(13.0), if xresp.hovered() { TEXT } else { MUTED });
                            if xresp.clicked() {
                                drop = Some((gi, a));
                            }
                            cx = c.right() + 8.0;
                        }
                        if !std::ptr::eq(line, lines.last().unwrap()) {
                            cy += 34.0;
                        }
                    }
                    if add_wraps {
                        cy += 34.0;
                        cx = block.left() + 12.0;
                    }
                    let ar = Rect::from_min_size(pos2(cx, cy), vec2(add_w, 28.0));
                    let aresp = ui.interact(ar, Id::new(("grp_add", gi)), Sense::click());
                    fill(ui, ar, 7, if aresp.hovered() { RAISE } else { PANEL2 });
                    dashed_rounded(ui, ar, 7.0, Stroke::new(1.0, LINE2));
                    label(ui, ar.center(), Align2::CENTER_CENTER, "+ Add", font(12.0), SOFT);
                    if aresp.clicked() {
                        setup.add_open = if setup.add_open == Some(gi) { None } else { Some(gi) };
                        setup.color_open = None;
                    }
                    if setup.color_open == Some(gi) {
                        popover = Some((sw, gi, true));
                    }
                    if setup.add_open == Some(gi) {
                        popover = Some((ar, gi, false));
                    }
                    y = block.bottom() + 10.0;
                }

                // cameras in no group
                let loose: Vec<usize> = (0..names.len()).filter(|&a| !setup.groups.iter().any(|g| g.members.contains(&a))).collect();
                let tray_rows = {
                    let mut rows = 1;
                    let mut lx = 0.0;
                    for &a in &loose {
                        let w = text_w(ui, &ellipsize(ui, &names[a], font(12.0), 220.0), font(12.0)) + 34.0;
                        if lx + w > iw - 24.0 && lx > 0.0 {
                            rows += 1;
                            lx = 0.0;
                        }
                        lx += w + 8.0;
                    }
                    if loose.is_empty() { 0 } else { rows }
                };
                let tray = Rect::from_min_size(pos2(x, y), vec2(iw, 38.0 + tray_rows as f32 * 34.0));
                dashed_rounded(ui, tray, 10.0, Stroke::new(1.0, LINE2));
                label(ui, pos2(tray.left() + 12.0, tray.top() + 18.0), Align2::LEFT_CENTER, "NOT IN A GROUP", bold(10.5), MUTED);
                let hint = if loose.is_empty() { "Every camera is in a group." } else { "Use Add on a group to put a camera in it, or leave it here to cut to it on its own." };
                let hx = tray.left() + 12.0 + text_w(ui, "NOT IN A GROUP", bold(10.5)) + 10.0;
                label(ui, pos2(hx, tray.top() + 18.0), Align2::LEFT_CENTER, &ellipsize(ui, hint, font(11.5), tray.right() - hx - 12.0), font(11.5), HINT);
                let (mut cx, mut cy) = (tray.left() + 12.0, tray.top() + 34.0);
                for &a in &loose {
                    let nm = ellipsize(ui, &names[a], font(12.0), 220.0);
                    let w = text_w(ui, &nm, font(12.0)) + 34.0;
                    if cx + w > tray.right() - 12.0 && cx > tray.left() + 12.0 {
                        cx = tray.left() + 12.0;
                        cy += 34.0;
                    }
                    let c = Rect::from_min_size(pos2(cx, cy), vec2(w, 28.0));
                    fill(ui, c, 7, RAISE);
                    let b = Rect::from_min_size(pos2(c.left() + 6.0, c.center().y - 8.0), vec2(18.0, 16.0));
                    fill(ui, b, 4, LINE2);
                    label(ui, b.center(), Align2::CENTER_CENTER, &letter(a), bold(10.5), TEXT);
                    label(ui, pos2(b.right() + 7.0, c.center().y), Align2::LEFT_CENTER, &nm, font(12.0), LABEL);
                    cx = c.right() + 8.0;
                }
                y = tray.bottom() + 12.0;
                // new group
                let nw = text_w(ui, "+ New group", font(13.0)) + 28.0;
                let nb = Rect::from_min_size(pos2(x, y), vec2(nw, 34.0));
                if ghost_button(ui, "grp_new", nb, "+ New group") {
                    let used: Vec<u8> = setup.groups.iter().map(|g| g.color).collect();
                    let color = (0..8u8).find(|c| !used.contains(c)).unwrap_or(setup.groups.len() as u8 % 8);
                    setup.groups.push(DraftGroup { name: format!("Group {}", letter(setup.groups.len())), color, members: Vec::new() });
                    setup.add_open = Some(setup.groups.len() - 1);
                    setup.color_open = None;
                }
                y = nb.bottom() + 8.0;
                content_h = y - top0;
                ui.allocate_rect(Rect::from_min_max(pos2(rect.left(), top0), pos2(rect.right(), y)), Sense::hover());

                // popovers last, so they sit on top
                if let Some((anchor, gi, is_color)) = popover {
                    if is_color {
                        let pr = Rect::from_min_size(pos2(anchor.left(), anchor.bottom() + 6.0), vec2(238.0, 64.0));
                        fill(ui, pr, 10, PANEL);
                        border(ui, pr, 10, LINE2);
                        label(ui, pos2(pr.left() + 12.0, pr.top() + 16.0), Align2::LEFT_CENTER, "Group colour", bold(12.0), TEXT);
                        for c in 0..8u8 {
                            let sr = Rect::from_min_size(pos2(pr.left() + 12.0 + c as f32 * 27.0, pr.top() + 30.0), vec2(22.0, 22.0));
                            let resp = ui.interact(sr, Id::new(("grp_col", gi, c)), Sense::click());
                            fill(ui, sr, 6, group_color(c));
                            if setup.groups[gi].color == c {
                                border(ui, sr.expand(2.0), 7, Color32::WHITE);
                            } else if resp.hovered() {
                                border(ui, sr.expand(1.0), 7, alpha(Color32::WHITE, 0.5));
                            }
                            if resp.clicked() {
                                setup.groups[gi].color = c;
                                setup.color_open = None;
                            }
                        }
                    } else {
                        // every camera not already in this group; picking one moves it here
                        let cands: Vec<usize> = (0..names.len()).filter(|a| !setup.groups[gi].members.contains(a)).collect();
                        let pr = Rect::from_min_size(pos2(anchor.left(), anchor.bottom() + 6.0), vec2(300.0, 14.0 + cands.len().max(1) as f32 * 28.0));
                        fill(ui, pr, 10, PANEL);
                        border(ui, pr, 10, LINE2);
                        if cands.is_empty() {
                            label(ui, pos2(pr.left() + 12.0, pr.top() + 21.0), Align2::LEFT_CENTER, "Every camera is in this group.", font(12.0), MUTED);
                        }
                        for (k, &a) in cands.iter().enumerate() {
                            let rr = Rect::from_min_size(pos2(pr.left() + 6.0, pr.top() + 7.0 + k as f32 * 28.0), vec2(pr.width() - 12.0, 26.0));
                            let resp = ui.interact(rr, Id::new(("grp_pick", gi, a)), Sense::click());
                            if resp.hovered() {
                                fill(ui, rr, 6, RAISE);
                            }
                            let owner = setup.groups.iter().position(|g| g.members.contains(&a));
                            let nm = ellipsize(ui, &names[a], font(12.0), rr.width() - 110.0);
                            label(ui, pos2(rr.left() + 8.0, rr.center().y), Align2::LEFT_CENTER, &nm, font(12.0), LABEL);
                            if let Some(o) = owner {
                                let on = ellipsize(ui, &format!("in {}", setup.groups[o].name), font(11.0), 96.0);
                                label(ui, pos2(rr.right() - 8.0, rr.center().y), Align2::RIGHT_CENTER, &on, font(11.0), MUTED);
                            }
                            if resp.clicked() {
                                add = Some((gi, a));
                            }
                        }
                    }
                }
                if let Some((gi, a)) = add {
                    for g in setup.groups.iter_mut() {
                        g.members.retain(|&m| m != a);
                    }
                    setup.groups[gi].members.push(a);
                    setup.add_open = None;
                }
                if let Some((gi, a)) = drop {
                    setup.groups[gi].members.retain(|&m| m != a);
                }
                if let Some(gi) = remove {
                    setup.groups.remove(gi);
                    setup.color_open = None;
                    setup.add_open = None;
                }
            });
            setup.h = content_h + 16.0 + 10.0 + 34.0 + 24.0 + 8.0;
            // footer
            let ok = Rect::from_min_size(pos2(rect.right() - 24.0 - 82.0, foot_y), vec2(82.0, 34.0));
            let resp = ui.interact(ok, Id::new("grp_done"), Sense::click());
            fill(ui, ok, 7, if resp.hovered() { ACCENT2 } else { ACCENT });
            label(ui, ok.center(), Align2::CENTER_CENTER, "Done", bold(13.0), Color32::WHITE);
            if resp.clicked() {
                done = true;
            }
            let cr = Rect::from_min_size(pos2(ok.left() - 10.0 - 82.0, foot_y), vec2(82.0, 34.0));
            if ghost_button(ui, "grp_cancel", cr, "Cancel") {
                cancel = true;
            }
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if setup.color_open.is_some() || setup.add_open.is_some() {
                setup.color_open = None;
                setup.add_open = None;
            } else {
                cancel = true;
            }
        }
        if cancel {
            self.modal = Modal::None;
        } else if done {
            let Modal::Groups(setup) = std::mem::replace(&mut self.modal, Modal::None) else { return };
            let keep: Vec<DraftGroup> = setup.groups.into_iter().filter(|g| !g.members.is_empty()).collect();
            let spec: Vec<(String, Vec<usize>)> = keep.iter().enumerate().map(|(k, g)| (if g.name.trim().is_empty() { format!("Group {}", letter(k)) } else { g.name.trim().to_string() }, g.members.clone())).collect();
            let colors: Vec<u8> = keep.iter().map(|g| g.color).collect();
            let n = spec.len();
            if let Some(ed) = &mut self.ed {
                ed.commit(|p| {
                    p.set_groups(spec);
                    for (g, c) in p.groups.iter_mut().zip(colors) {
                        g.color = c;
                    }
                });
                ed.level = Level::Song;
                ed.sel = ed.shot_at_playhead();
            }
            self.toast(if n == 0 { "Camera groups removed".to_string() } else { format!("{n} camera group{} · double-click one to cut inside it", if n == 1 { "" } else { "s" }) });
        }
    }
}

fn suggestion_note(found: &[(String, Vec<usize>)]) -> String {
    let names: Vec<&str> = found.iter().map(|g| g.0.as_str()).collect();
    match names.len() {
        0 => "No shared names found in your file names.".to_string(),
        1 => format!("Found {} in your file names", names[0]),
        _ => format!("Found {} and {} in your file names", names[..names.len() - 1].join(", "), names[names.len() - 1]),
    }
}
