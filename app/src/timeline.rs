//! The timeline: a ruler, the edit (one block per shot, hatched where footage was cut out) and one
//! lane per camera with a filmstrip and waveform. Drag across a lane to use that camera for a
//! stretch, drag a shot's edge to trim it, click to move the playhead.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui};

use crate::app::{removed_gaps, App};
use crate::editor::fmt;
use crate::home::ellipsize;
use crate::state::Drag;
use crate::theme::*;
use stagehand_core::project::{letter, Level, Pick, Project, Seg, MIN_SEG_MS};
use stagehand_core::store::WAVE_STEP_MS;

const GUTTER: f32 = 148.0;
const TOOLBAR: f32 = 40.0;
const RULER: f32 = 26.0;
const PROG_H: f32 = 36.0;
const LANE_H: f32 = 48.0;
const EDGE_HIT: f32 = 6.0;

const CTX_H: f32 = 26.0;

/// What a lane under the edit shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LaneKind {
    /// A camera's footage (filmstrip and sound).
    Cam(usize),
    /// Camera groups, whole song: a group's own cut.
    Group(usize),
}

/// The lanes for the cut being edited: every camera without groups; each group and then the
/// loose cameras on the whole song; a group's cameras inside it.
pub fn lanes(p: &Project, level: Level) -> Vec<LaneKind> {
    match p.level_ok(level) {
        Level::Song if p.grouped() => {
            let mut v: Vec<LaneKind> = (0..p.groups.len()).map(LaneKind::Group).collect();
            v.extend((0..p.angles.len()).filter(|&a| p.group_of(a).is_none()).map(LaneKind::Cam));
            v
        }
        Level::Song => (0..p.angles.len()).map(LaneKind::Cam).collect(),
        Level::Group(g) => p.groups[g].members.iter().map(|&a| LaneKind::Cam(a)).collect(),
    }
}

/// How a pick looks at a level: badge text, colour, name.
pub fn pick_look(p: &Project, level: Level, pick: Pick) -> (String, Color32, String) {
    match pick {
        Pick::Group(g) => (letter(g), group_color(p.groups[g].color), p.groups[g].name.clone()),
        Pick::Angle(a) => match p.level_ok(level) {
            Level::Group(g) => {
                let gr = &p.groups[g];
                let k = gr.members.iter().position(|&m| m == a).unwrap_or(0);
                (format!("{}", k + 1), member_color(group_color(gr.color), k), p.angles[a].name.clone())
            }
            _ => (letter(a), angle_color(a), p.angles[a].name.clone()),
        },
    }
}

/// A tick spacing that keeps labels about 80 px apart.
fn tick_step(pps: f32) -> f64 {
    const STEPS: [f64; 15] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0];
    STEPS.iter().copied().find(|s| *s * pps as f64 >= 80.0).unwrap_or(3600.0)
}

impl App {
    pub fn timeline_ui(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        fill(ui, rect, 0, PANEL);
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, LINE));

        let (kinds, level, grouped) = {
            let ed = self.ed.as_ref().unwrap();
            (lanes(&ed.project, ed.level()), ed.level(), ed.project.grouped())
        };
        let n = kinds.len();
        let lane_left = rect.left() + GUTTER;
        let lane_right = rect.right() - 14.0;
        let lane_w = (lane_right - lane_left).max(50.0);
        if !self.ed.as_ref().unwrap().fitted {
            self.ed.as_mut().unwrap().fit_view(lane_w);
        }

        self.timeline_toolbar(ctx, ui, Rect::from_min_size(rect.min + vec2(0.0, 1.0), vec2(rect.width(), TOOLBAR)));

        let top = rect.top() + TOOLBAR + 1.0;
        let ruler = Rect::from_min_size(pos2(lane_left, top), vec2(lane_w, RULER));
        // music projects: the song's waveform under the ruler, with its sections on top when found
        let has_secs = self.ed.as_ref().unwrap().sections.as_ref().is_some_and(|s| !s.sections.is_empty());
        let has_song_wave = self.ed.as_ref().unwrap().project.has_master() && self.ed.as_ref().unwrap().master_wave.is_some();
        let band = (has_secs || has_song_wave).then(|| Rect::from_min_size(pos2(lane_left, ruler.bottom() + 3.0), vec2(lane_w, crate::sections_ui::BAND_H)));
        let above = band.map_or(ruler.bottom(), |b| b.bottom());
        // inside a group, a thin strip of the whole song's cut sits above the group's own cut
        let ctx_lane = matches!(level, Level::Group(_)).then(|| Rect::from_min_size(pos2(lane_left, above + 4.0), vec2(lane_w, CTX_H)));
        let prog = Rect::from_min_size(pos2(lane_left, ctx_lane.map_or(above, |c| c.bottom()) + 4.0), vec2(lane_w, PROG_H));
        let lane_rects: Vec<Rect> = (0..n).map(|k| Rect::from_min_size(pos2(lane_left, prog.bottom() + 6.0 + k as f32 * (LANE_H + 4.0)), vec2(lane_w, LANE_H))).collect();
        let all = Rect::from_min_max(pos2(lane_left, top), pos2(lane_right, lane_rects.last().map_or(prog.bottom(), |l| l.bottom())));

        // ── input
        let resp = ui.interact(Rect::from_min_max(pos2(lane_left, top), pos2(lane_right, rect.bottom())), Id::new("tl_area"), Sense::click_and_drag());
        self.timeline_input(ctx, &resp, ruler, prog, &lane_rects, &kinds, lane_left, lane_w);

        // ── draw
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(pos2(lane_left - 1.0, top), pos2(lane_right + 1.0, rect.bottom())));
        let (view_t0, pps) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.view_t0, ed.pps)
        };
        let x_of = |t: f64| -> f32 { lane_left + ((t - view_t0) / 1000.0 * pps as f64) as f32 };
        let t_left = view_t0;
        let t_right = view_t0 + lane_w as f64 / pps as f64 * 1000.0;

        // ruler
        {
            let step = tick_step(pps);
            let mut s = (t_left / 1000.0 / step).floor() * step;
            while s * 1000.0 <= t_right {
                let x = x_of(s * 1000.0);
                if x >= lane_left - 1.0 {
                    clip.vline(x, ruler.bottom() - 9.0..=ruler.bottom(), Stroke::new(1.0, LINE2));
                    clip.text(pos2(x + 4.0, ruler.center().y - 2.0), Align2::LEFT_CENTER, fmt(s * 1000.0, step < 1.0), font(10.5), MUTED);
                }
                // minor ticks
                for k in 1..5 {
                    let xm = x_of((s + step * k as f64 / 5.0) * 1000.0);
                    if xm >= lane_left && xm <= lane_right {
                        clip.vline(xm, ruler.bottom() - 4.0..=ruler.bottom(), Stroke::new(1.0, alpha(LINE2, 0.6)));
                    }
                }
                s += step;
            }
            clip.hline(ruler.x_range(), ruler.bottom(), Stroke::new(1.0, LINE));
            // bars & beats view: every beat ticked, downbeats strong and numbered, faint bar lines
            // through the edit and the lanes so cuts can be checked against the grid
            let show_beats = self.ed.as_ref().unwrap().show_beats;
            if let (true, Some(b)) = (show_beats, &self.ed.as_ref().unwrap().beats) {
                let beat_px = b.beats_ms.windows(2).next().map_or(0.0, |w| (w[1] - w[0]) as f32 / 1000.0 * pps);
                let bar_px = b.downbeats_ms.windows(2).next().map_or(beat_px * 4.0, |w| (w[1] - w[0]) as f32 / 1000.0 * pps);
                let grid_bottom = lane_rects.last().map_or(prog.bottom(), |l| l.bottom());
                if beat_px >= 4.0 {
                    for &t in &b.beats_ms {
                        let x = x_of(t as f64);
                        if x >= lane_left && x <= lane_right {
                            clip.vline(x, ruler.bottom() - 7.0..=ruler.bottom(), Stroke::new(1.0, alpha(ACCENT2, 0.55)));
                            clip.vline(x, ruler.bottom()..=grid_bottom, Stroke::new(1.0, alpha(ACCENT2, 0.06)));
                        }
                    }
                }
                let every = if bar_px >= 30.0 { 1 } else if bar_px >= 12.0 { 4 } else { 16 };
                for (k, &d) in b.downbeats_ms.iter().enumerate() {
                    let x = x_of(d as f64);
                    if x < lane_left || x > lane_right {
                        continue;
                    }
                    clip.vline(x, ruler.top() + 1.0..=ruler.bottom(), Stroke::new(2.0, ACCENT2));
                    clip.vline(x, ruler.bottom()..=grid_bottom, Stroke::new(1.0, alpha(ACCENT2, 0.22)));
                    if k % every == 0 {
                        let r = Rect::from_min_size(pos2(x + 2.0, ruler.top() + 1.0), vec2(text_w(ui, &format!("{}", k + 1), bold(9.5)) + 6.0, 12.0));
                        clip.rect_filled(r, r_(3), alpha(PANEL, 0.9));
                        clip.text(pos2(x + 5.0, ruler.top() + 7.0), Align2::LEFT_CENTER, format!("{}", k + 1), bold(9.5), ACCENT2);
                    }
                }
            } else if let Some(b) = &self.ed.as_ref().unwrap().beats {
                let bar_px = b.downbeats_ms.windows(2).next().map_or(0.0, |w| (w[1] - w[0]) as f32 / 1000.0 * pps);
                if bar_px >= 6.0 {
                    for (k, &d) in b.downbeats_ms.iter().enumerate() {
                        let x = x_of(d as f64);
                        if x < lane_left || x > lane_right {
                            continue;
                        }
                        clip.vline(x, ruler.top() + 2.0..=ruler.top() + 8.0, Stroke::new(1.5, alpha(ACCENT2, 0.8)));
                        if bar_px >= 26.0 && k % if bar_px >= 40.0 { 1 } else { 4 } == 0 {
                            clip.text(pos2(x + 3.0, ruler.top() + 5.0), Align2::LEFT_CENTER, format!("{}", k + 1), font(9.0), alpha(ACCENT2, 0.9));
                        }
                    }
                }
            }
        }

        if let Some(band) = band {
            self.sections_band(ui, band, rect.left() + 16.0, lane_left, lane_right, &x_of);
        }

        // snapshot what we draw
        let (segs, gaps, sel, spans, names, playhead, dur, waves_present) = {
            let ed = self.ed.as_ref().unwrap();
            (
                ed.shots(),
                removed_gaps(&ed.project),
                ed.sel,
                ed.project.angles.iter().map(|a| a.span()).collect::<Vec<_>>(),
                ed.project.angles.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
                ed.t,
                ed.duration(),
                ed.waves.iter().map(|w| w.is_some()).collect::<Vec<_>>(),
            )
        };
        let _ = (waves_present, &names);
        let drag = self.ed.as_ref().unwrap().drag.clone();

        // program lane
        fill_clip(&clip, prog, 7, alpha(BG, 0.8));
        // music projects: the song's waveform runs under the edit, since it is the clock and the sound
        if let Some(wave) = &self.ed.as_ref().unwrap().master_wave {
            let lane_clip = ui.painter().with_clip_rect(prog.intersect(clip.clip_rect()));
            let (base, maxh) = (prog.bottom() - 2.0, prog.height() * 0.8);
            let px_ms = 1000.0 / pps as f64;
            let mut x = lane_left.max(prog.left());
            while x < lane_right {
                let t0 = view_t0 + ((x - lane_left) as f64) * px_ms;
                let s0 = (t0 / WAVE_STEP_MS as f64).floor().max(0.0) as usize;
                let s1 = ((t0 + px_ms * 2.0) / WAVE_STEP_MS as f64).ceil().max(0.0) as usize;
                if s0 >= wave.len() {
                    break;
                }
                let m = wave[s0..s1.clamp(s0 + 1, wave.len())].iter().copied().max().unwrap_or(0) as f32 / 255.0;
                lane_clip.vline(x, base - (m * m * maxh).max(0.5)..=base, Stroke::new(1.6, alpha(Color32::WHITE, 0.14)));
                x += 2.0;
            }
        }
        for &(a, b) in &gaps {
            let (xa, xb) = (x_of(a as f64).max(lane_left), x_of(b as f64).min(lane_right));
            if xb > xa {
                let r = Rect::from_min_max(pos2(xa, prog.top()), pos2(xb, prog.bottom()));
                hatch(&clip, r, LINE2);
                if r.width() > 60.0 {
                    clip.text(r.center(), Align2::CENTER_CENTER, "removed", font(10.5), MUTED);
                }
            }
        }
        // inside a group: the whole song's cut, faint except where this group is on screen
        if let (Some(cl), Level::Group(g)) = (ctx_lane, level) {
            let p = &self.ed.as_ref().unwrap().project;
            fill_clip(&clip, cl, 6, alpha(BG, 0.8));
            for sh in p.shots(Level::Song) {
                let (xa, xb) = (x_of(sh.start_ms as f64), x_of(sh.end_ms as f64));
                if xb < lane_left || xa > lane_right {
                    continue;
                }
                let r = Rect::from_min_max(pos2(xa.max(lane_left - 2.0), cl.top() + 2.0), pos2(xb.min(lane_right + 2.0), cl.bottom() - 2.0));
                let (badge, col, name) = pick_look(p, Level::Song, sh.pick);
                let mine = sh.pick == Pick::Group(g);
                clip.rect_filled(r, r_(4), alpha(col, if mine { 0.85 } else { 0.3 }));
                clip.vline(r.left(), r.y_range(), Stroke::new(1.0, alpha(BG, 0.9)));
                if r.width() > 40.0 {
                    let shown = ellipsize(ui, &format!("{badge} {name}"), font(10.5), r.width() - 10.0);
                    clip.text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, shown, font(10.5), if mine { ON_BADGE } else { alpha(TEXT, 0.6) });
                }
            }
        }
        for (i, s) in segs.iter().enumerate() {
            let (xa, xb) = (x_of(s.start_ms as f64), x_of(s.end_ms as f64));
            if xb < lane_left || xa > lane_right {
                continue;
            }
            let r = Rect::from_min_max(pos2(xa.max(lane_left - 2.0), prog.top() + 2.0), pos2(xb.min(lane_right + 2.0), prog.bottom() - 2.0));
            let (badge, col, pname) = pick_look(&self.ed.as_ref().unwrap().project, level, s.pick);
            let is_sel = sel == Some(i);
            // a group's own cut: dim where the group is not on screen
            let on_air = match level {
                Level::Group(g) => self.ed.as_ref().unwrap().project.pick_at(((s.start_ms + s.end_ms) / 2).max(s.start_ms)) == Some(Pick::Group(g)),
                _ => true,
            };
            clip.rect_filled(r, r_(5), alpha(col, if is_sel { 0.95 } else if on_air { 0.78 } else { 0.42 }));
            if r.width() > 22.0 {
                let txt = if r.width() > 90.0 { format!("{badge}  {pname}") } else { badge.clone() };
                let shown = ellipsize(ui, &txt, bold(11.5), r.width() - 12.0);
                clip.text(pos2(r.left() + 7.0, r.center().y), Align2::LEFT_CENTER, shown, bold(11.5), ON_BADGE);
            }
            // thin gap between neighbours so cuts are visible
            clip.vline(r.left(), r.y_range(), Stroke::new(1.0, alpha(BG, 0.9)));
            if is_sel {
                clip.rect_stroke(r, r_(5), Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Inside);
                // grab handles
                for hx in [r.left(), r.right()] {
                    let h = Rect::from_center_size(pos2(hx, r.center().y), vec2(5.0, 18.0));
                    clip.rect_filled(h, r_(2), Color32::WHITE);
                }
            }
        }

        // transitions: a faint band over the overlap where one is drawn, and a diamond on every cut
        // of the picture (music projects with a choice of takes): filled for a cut's own
        // transition, outlined where it follows the project default. Click a diamond to pick it.
        for x in &self.ed.as_ref().unwrap().plan.transitions {
            let (xa, xb) = (x_of((x.t_ms - x.before_ms) as f64), x_of((x.t_ms + x.after_ms) as f64));
            if xb < lane_left || xa > lane_right {
                continue;
            }
            let band = Rect::from_min_max(pos2(xa.max(lane_left), prog.bottom() - 7.0), pos2(xb.min(lane_right), prog.bottom() - 3.0));
            clip.rect_filled(band, r_(2), alpha(Color32::WHITE, 0.55));
        }
        let mut picked_cut: Option<u64> = None;
        if self.ed.as_ref().unwrap().project.has_master() && self.ed.as_ref().unwrap().project.angles.len() > 1 {
            let ed = self.ed.as_ref().unwrap();
            let p = &ed.project;
            let sel_cut = ed.sel_transition_cut();
            for t in p.cuts() {
                let xc = x_of(t as f64);
                if xc < lane_left - 6.0 || xc > lane_right + 6.0 {
                    continue;
                }
                let own = p.transition_at(t);
                let style = p.effective_transition(t);
                if own.is_none() && style.is_cut() && sel_cut != Some(t) {
                    continue; // a plain hard cut: nothing to show
                }
                let c = pos2(xc, prog.top() + 7.0);
                let hit = Rect::from_center_size(c, vec2(14.0, 14.0));
                let resp = ui.interact(hit, Id::new(("tl_cut", t)), Sense::click());
                let s = if resp.hovered() || sel_cut == Some(t) { 6.0 } else { 4.5 };
                let d = vec![pos2(c.x, c.y - s), pos2(c.x + s, c.y), pos2(c.x, c.y + s), pos2(c.x - s, c.y)];
                let col = if sel_cut == Some(t) { ACCENT } else { Color32::WHITE };
                if own.is_some() {
                    clip.add(egui::Shape::convex_polygon(d, col, Stroke::new(1.0, BG)));
                } else {
                    clip.add(egui::Shape::convex_polygon(d, alpha(BG, 0.85), Stroke::new(1.2, col)));
                }
                let name = if style.is_cut() { "hard cut".to_string() } else { format!("{} {} frames", style.kind.name(), stagehand_core::timebase::project_fps(p).nearest_frame(style.dur_ms)) };
                let tip = if own.is_some() { format!("This cut: {name}. Click to change it.") } else { format!("Project default: {name}. Click to give this cut its own.") };
                if resp.on_hover_text(tip).clicked() {
                    picked_cut = Some(t);
                }
            }
        }
        if let Some(t) = picked_cut {
            let ed = self.ed.as_mut().unwrap();
            let lvl = ed.level();
            ed.sel = ed.project.shot_at(lvl, t).or(ed.sel);
            ed.sel_cut = Some(t);
            ed.tab = crate::state::Tab::Edit;
        }

        // camera lanes
        for (li, lane) in lane_rects.iter().enumerate() {
            fill_clip(&clip, *lane, 7, alpha(BG, 0.8));
            let k = match kinds[li] {
                LaneKind::Cam(a) => a,
                LaneKind::Group(g) => {
                    self.group_lane(ui, &clip, *lane, g, &x_of, lane_left, lane_right, &drag, li);
                    continue;
                }
            };
            let (fs, fe) = spans[k];
            let (xa, xb) = (x_of(fs as f64).max(lane_left), x_of(fe as f64).min(lane_right));
            if xb <= xa {
                continue;
            }
            let foot = Rect::from_min_max(pos2(xa, lane.top() + 2.0), pos2(xb, lane.bottom() - 2.0));
            clip.rect_filled(foot, r_(5), RAISE);
            // filmstrip
            let tile_w = (foot.height() * 16.0 / 9.0).max(40.0);
            let mut tx = foot.left() - ((foot.left() - x_of(fs as f64)).rem_euclid(tile_w));
            if tx > foot.left() {
                tx -= tile_w;
            }
            let tile_clip = ui.painter().with_clip_rect(foot);
            let mut guard = 0;
            while tx < foot.right() && guard < 80 {
                let t_mid = view_t0 + ((tx + tile_w / 2.0 - lane_left) as f64 / pps as f64) * 1000.0;
                let tr = Rect::from_min_size(pos2(tx, foot.top()), vec2(tile_w, foot.height()));
                if let Some(id) = self.thumb(ctx, k, t_mid.max(0.0) as u64) {
                    tile_clip.image(id, tr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                tx += tile_w;
                guard += 1;
            }
            // dim what this camera is not showing
            let mut active: Vec<(f64, f64)> = segs.iter().filter(|s| s.pick == Pick::Angle(k)).map(|s| (s.start_ms as f64, s.end_ms as f64)).collect();
            active.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let mut at = fs as f64;
            let dim = alpha(SHADE, 0.74);
            let mut dim_to = |from: f64, to: f64| {
                if to > from {
                    let (a, b) = (x_of(from).max(foot.left()), x_of(to).min(foot.right()));
                    if b > a {
                        tile_clip.rect_filled(Rect::from_min_max(pos2(a, foot.top()), pos2(b, foot.bottom())), 0.0, dim);
                    }
                }
            };
            for (a, b) in &active {
                dim_to(at, *a);
                at = at.max(*b);
            }
            dim_to(at, fe as f64);
            // waveform (the same room sound in every camera, drawn per camera so a bad mic is easy to spot)
            if let Some(Some(wave)) = self.ed.as_ref().unwrap().waves.get(k) {
                let off = self.ed.as_ref().unwrap().project.angles[k].offset_ms;
                let base = foot.bottom() - 2.0;
                let maxh = foot.height() * 0.5;
                let mut x = foot.left();
                let px_ms = 1000.0 / pps as f64;
                while x < foot.right() {
                    let t0 = view_t0 + ((x - lane_left) as f64) * px_ms;
                    let s0 = ((t0 - off as f64) / WAVE_STEP_MS as f64).floor().max(0.0) as usize;
                    let s1 = (((t0 + px_ms * 2.0 - off as f64) / WAVE_STEP_MS as f64).ceil().max(0.0) as usize).max(s0 + 1);
                    if s0 < wave.len() {
                        let m = wave[s0..s1.min(wave.len())].iter().copied().max().unwrap_or(0) as f32 / 255.0;
                        let h = (m * m * maxh).max(0.5);
                        let on = segs.iter().any(|s| s.pick == Pick::Angle(k) && t0 >= s.start_ms as f64 && t0 < s.end_ms as f64);
                        tile_clip.vline(x, base - h..=base, Stroke::new(1.6, if on { alpha(Color32::WHITE, 0.8) } else { alpha(Color32::WHITE, 0.28) }));
                    }
                    x += 2.0;
                }
            }
            // outline the stretches this camera is on air
            let kcol = pick_look(&self.ed.as_ref().unwrap().project, level, Pick::Angle(k)).1;
            for (a, b) in &active {
                let (xa, xb) = (x_of(*a).max(foot.left()), x_of(*b).min(foot.right()));
                if xb > xa {
                    let r = Rect::from_min_max(pos2(xa, foot.top()), pos2(xb, foot.bottom()));
                    tile_clip.rect_stroke(r, r_(4), Stroke::new(2.0, kcol), egui::StrokeKind::Inside);
                    tile_clip.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 3.0)), 0.0, kcol);
                }
            }
            // music projects: a take that is not placed yet is shown faded, with why
            let status = self.ed.as_ref().unwrap().project.angles[k].sync_status;
            if self.ed.as_ref().unwrap().project.has_master() && !status.usable() {
                tile_clip.rect_filled(foot, 0.0, alpha(SHADE, 0.6));
                let why = if status == stagehand_core::project::SyncStatus::Ambiguous { "fits more than one place: pick in Sync" } else { "not synced to the song: place it in Sync" };
                tile_clip.text(foot.center(), Align2::CENTER_CENTER, why, font(11.5), WARN);
            }
            // a paint in progress
            if let Some(Drag::Paint { angle, from, to }) = &drag {
                if *angle == li {
                    let (a, b) = (from.min(*to), from.max(*to));
                    let (pa, pb) = (x_of(a.max(fs as f64)), x_of(b.min(fe as f64)));
                    if pb > pa {
                        let r = Rect::from_min_max(pos2(pa, foot.top()), pos2(pb, foot.bottom()));
                        tile_clip.rect_filled(r, r_(4), alpha(kcol, 0.35));
                        tile_clip.rect_stroke(r, r_(4), Stroke::new(2.0, kcol), egui::StrokeKind::Inside);
                    }
                }
            }
        }

        // gutter labels
        let gx = rect.left() + 14.0;
        if let (Some(cl), true) = (ctx_lane, grouped) {
            clip_text(ui, rect, pos2(gx, cl.center().y), "Groups", font(11.0), MUTED);
        }
        let edit_label = match level {
            Level::Group(g) => {
                let p = &self.ed.as_ref().unwrap().project;
                let (badge, col, name) = pick_look(p, Level::Song, Pick::Group(g));
                let b = Rect::from_min_size(pos2(gx, prog.center().y - 9.0), vec2(20.0, 18.0));
                fill(ui, b, 5, col);
                label(ui, b.center(), Align2::CENTER_CENTER, &badge, bold(11.5), ON_BADGE);
                let nm = ellipsize(ui, &format!("{name} edit"), bold(12.0), GUTTER - 44.0);
                label(ui, pos2(gx + 28.0, prog.center().y), Align2::LEFT_CENTER, &nm, bold(12.0), TEXT);
                ""
            }
            _ if grouped => "Groups",
            _ => "Edit",
        };
        clip_text(ui, rect, pos2(gx, prog.center().y), edit_label, bold(12.0), TEXT);
        let choices = self.ed.as_ref().unwrap().choices();
        let mut open_group: Option<usize> = None;
        for (li, lane) in lane_rects.iter().enumerate() {
            let p = &self.ed.as_ref().unwrap().project;
            let pick = match kinds[li] {
                LaneKind::Cam(a) => Pick::Angle(a),
                LaneKind::Group(g) => Pick::Group(g),
            };
            let look_level = if matches!(kinds[li], LaneKind::Group(_)) { Level::Song } else { level };
            let (badge, col, name) = pick_look(p, look_level, pick);
            let b = Rect::from_min_size(pos2(gx, lane.center().y - 9.0), vec2(20.0, 18.0));
            let nm = ellipsize(ui, &name, font(12.0), GUTTER - 70.0);
            let mut name_col = LABEL;
            if let LaneKind::Group(g) = kinds[li] {
                // the group's badge and name open it, like double-clicking its card
                let hit = Rect::from_min_max(pos2(gx - 4.0, lane.top() + 6.0), pos2(gx + 28.0 + text_w(ui, &nm, font(12.0)) + 6.0, lane.bottom() - 6.0));
                let resp = ui.interact(hit, Id::new(("tl_group_open", g)), Sense::click());
                if resp.hovered() {
                    fill(ui, hit, 6, alpha(Color32::WHITE, 0.07));
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    name_col = Color32::WHITE;
                }
                if resp.on_hover_text(format!("Open {name} to cut its cameras")).clicked() {
                    open_group = Some(g);
                }
            }
            fill(ui, b, 5, col);
            label(ui, b.center(), Align2::CENTER_CENTER, &badge, bold(11.5), ON_BADGE);
            label(ui, pos2(gx + 28.0, lane.center().y), Align2::LEFT_CENTER, &nm, font(12.0), name_col);
            if let Some(key) = choices.iter().position(|&c| c == pick).filter(|&k| k < 9) {
                let kh = Rect::from_center_size(pos2(rect.left() + GUTTER - 16.0, lane.center().y), vec2(16.0, 16.0));
                border(ui, kh, 4, LINE2);
                label(ui, kh.center(), Align2::CENTER_CENTER, &format!("{}", key + 1), font(10.0), MUTED);
            }
        }

        if let Some(g) = open_group {
            self.open_group(g);
        }

        // music projects: dim what the start/end trim cuts off (play and export skip it)
        if let Some(tr) = self.ed.as_ref().unwrap().project.export_trim() {
            let shade = alpha(SHADE, 0.55);
            let (xi, xo) = (x_of(tr.in_ms as f64), x_of(tr.out_ms as f64));
            let (top, bot) = (prog.top(), all.bottom());
            if xi > lane_left {
                clip.rect_filled(Rect::from_min_max(pos2(lane_left, top), pos2(xi.min(lane_right), bot)), 0.0, shade);
            }
            if xo < lane_right {
                clip.rect_filled(Rect::from_min_max(pos2(xo.max(lane_left), top), pos2(lane_right, bot)), 0.0, shade);
            }
        }

        // playhead
        let px = x_of(playhead);
        if px >= lane_left - 1.0 && px <= lane_right + 1.0 {
            clip.vline(px, ruler.top() + 6.0..=all.bottom() + 2.0, Stroke::new(1.5, ACCENT));
            let tri = vec![pos2(px - 6.0, ruler.top() + 2.0), pos2(px + 6.0, ruler.top() + 2.0), pos2(px, ruler.top() + 12.0)];
            clip.add(egui::Shape::convex_polygon(tri, ACCENT, Stroke::NONE));
        }
        // keep the playhead in view while playing
        if self.player.playing() && self.ed.as_ref().unwrap().follow {
            let ed = self.ed.as_mut().unwrap();
            if px > lane_right - 30.0 || px < lane_left {
                ed.view_t0 = (playhead - lane_w as f64 / ed.pps as f64 * 1000.0 * 0.1).max(0.0);
            }
        }
        let _ = dur;
        let _ = (Pos2::ZERO, Seg { start_ms: 0, end_ms: MIN_SEG_MS, angle: 0 });
    }

    /// Camera groups, whole song: a group's own cut, bright where the group is on screen.
    #[allow(clippy::too_many_arguments)]
    fn group_lane(&self, ui: &Ui, clip: &egui::Painter, lane: Rect, g: usize, x_of: &dyn Fn(f64) -> f32, lane_left: f32, lane_right: f32, drag: &Option<Drag>, li: usize) {
        let p = &self.ed.as_ref().unwrap().project;
        let gr = &p.groups[g];
        let gcol = group_color(gr.color);
        let on: Vec<(u64, u64)> = p.top.iter().filter(|t| t.pick == Pick::Group(g)).map(|t| (t.start_ms, t.end_ms)).collect();
        let lc = clip.with_clip_rect(lane.intersect(clip.clip_rect()));
        for s in &gr.segs {
            let (xa, xb) = (x_of(s.start_ms as f64), x_of(s.end_ms as f64));
            if xb < lane_left || xa > lane_right {
                continue;
            }
            let r = Rect::from_min_max(pos2(xa.max(lane_left - 2.0), lane.top() + 4.0), pos2(xb.min(lane_right + 2.0), lane.bottom() - 4.0));
            let k = gr.members.iter().position(|&m| m == s.angle).unwrap_or(0);
            let col = member_color(gcol, k);
            lc.rect_filled(r, r_(4), alpha(col, 0.3));
            // where the group is on screen
            for &(a, b) in &on {
                let (pa, pb) = (x_of(a.max(s.start_ms) as f64), x_of(b.min(s.end_ms) as f64));
                if pb > pa {
                    let rr = Rect::from_min_max(pos2(pa.max(r.left()), r.top()), pos2(pb.min(r.right()), r.bottom()));
                    lc.rect_filled(rr, r_(4), alpha(col, 0.9));
                    lc.rect_filled(Rect::from_min_size(pos2(rr.left(), lane.top()), vec2(rr.width(), 3.0)), 0.0, gcol);
                }
            }
            lc.vline(r.left(), r.y_range(), Stroke::new(2.0, alpha(BG, 0.95)));
            if r.width() > 26.0 {
                let txt = if r.width() > 80.0 { format!("{}  {}", k + 1, p.angles[s.angle].name) } else { format!("{}", k + 1) };
                let shown = ellipsize(ui, &txt, bold(11.0), r.width() - 10.0);
                lc.text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, shown, bold(11.0), ON_BADGE);
            }
        }
        if let Some(Drag::Paint { angle, from, to }) = drag {
            if *angle == li {
                let (a, b) = (from.min(*to), from.max(*to));
                let (pa, pb) = (x_of(a), x_of(b));
                if pb > pa {
                    let r = Rect::from_min_max(pos2(pa, lane.top()), pos2(pb, lane.bottom()));
                    lc.rect_filled(r, r_(4), alpha(gcol, 0.3));
                    lc.rect_stroke(r, r_(4), Stroke::new(2.0, gcol), egui::StrokeKind::Inside);
                }
            }
        }
    }

    fn timeline_toolbar(&mut self, ctx: &egui::Context, ui: &mut Ui, bar: Rect) {
        ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, LINE));
        let inner = Rect::from_min_max(bar.min + vec2(12.0, 0.0), bar.max - vec2(14.0, 0.0));
        let mut row = Row::new(inner, 6.0);
        let (has_sel, can_split) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.sel_shot().is_some(), ed.shot_at_playhead().is_some())
        };
        let w = pill_size(ui, "Split  S", true).x + 26.0;
        let r = row.left(w, 28.0);
        let resp = ui.interact(r, Id::new("tb_split"), if can_split { Sense::click() } else { Sense::hover() });
        pill(ui, Id::new("tb_split_p"), r, "", false, true, can_split);
        label(ui, pos2(r.left() + 31.0, r.center().y), Align2::LEFT_CENTER, "Split  S", font(12.0), if can_split { SOFT } else { MUTED });
        self.icons.paint(ui, "split", Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(14.0, 14.0)), if can_split { SOFT } else { MUTED });
        if resp.clicked() {
            self.split_here();
        }
        let w = pill_size(ui, "Delete  ⌫", true).x + 26.0;
        let r = row.left(w, 28.0);
        let resp = ui.interact(r, Id::new("tb_del"), if has_sel { Sense::click() } else { Sense::hover() });
        pill(ui, Id::new("tb_del_p"), r, "", false, true, has_sel);
        label(ui, pos2(r.left() + 31.0, r.center().y), Align2::LEFT_CENTER, "Delete  ⌫", font(12.0), if has_sel { SOFT } else { MUTED });
        self.icons.paint(ui, "trash", Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(14.0, 14.0)), if has_sel { SOFT } else { MUTED });
        if resp.clicked() {
            self.delete_selected();
        }
        // camera groups: where you are, and the way back out
        let (grouped, level) = {
            let ed = self.ed.as_ref().unwrap();
            (ed.project.grouped(), ed.level())
        };
        if grouped {
            row.left(4.0, 28.0);
            let ww = pill_size(ui, "Whole song", true).x;
            let wr = row.left(ww, 28.0);
            if pill(ui, Id::new("tb_song"), wr, "Whole song", level == Level::Song, true, true).clicked() {
                self.close_group();
            }
            match level {
                Level::Group(g) => {
                    let sep = row.left(14.0, 28.0);
                    label(ui, sep.center(), Align2::CENTER_CENTER, "›", bold(14.0), MUTED);
                    let (badge, col, name) = pick_look(&self.ed.as_ref().unwrap().project, Level::Song, Pick::Group(g));
                    let nw = text_w(ui, &name, bold(12.5)) + 44.0;
                    let gr = row.left(nw, 28.0);
                    fill(ui, gr, 7, RAISE);
                    let b = Rect::from_min_size(pos2(gr.left() + 7.0, gr.center().y - 9.0), vec2(20.0, 18.0));
                    fill(ui, b, 5, col);
                    label(ui, b.center(), Align2::CENTER_CENTER, &badge, bold(11.0), ON_BADGE);
                    label(ui, pos2(b.right() + 8.0, gr.center().y), Align2::LEFT_CENTER, &name, bold(12.5), TEXT);
                    let kr = row.left(28.0, 20.0);
                    let kr = Rect::from_center_size(kr.center(), vec2(26.0, 18.0));
                    border(ui, kr, 4, LINE2);
                    label(ui, kr.center(), Align2::CENTER_CENTER, "Esc", font(10.0), MUTED);
                    let bw = text_w(ui, "back to the song", font(12.0));
                    let br = row.left(bw, 28.0);
                    if ui.interact(br, Id::new("tb_back"), Sense::click()).clicked() {
                        self.close_group();
                    }
                    label(ui, pos2(br.left(), br.center().y), Align2::LEFT_CENTER, "back to the song", font(12.0), MUTED);
                }
                Level::Song => {
                    let bw = text_w(ui, "cutting between groups", font(12.0));
                    let br = row.left(bw, 28.0);
                    label(ui, pos2(br.left(), br.center().y), Align2::LEFT_CENTER, "cutting between groups", font(12.0), MUTED);
                }
            }
        }

        // music projects: bars & beats view, and putting bar 1 on the playhead
        if self.ed.as_ref().unwrap().project.has_master() && self.ed.as_ref().unwrap().beats.is_some() {
            row.left(4.0, 28.0);
            let on = self.ed.as_ref().unwrap().show_beats;
            let bw = pill_size(ui, "Bars & beats", true).x;
            let br = row.left(bw, 28.0);
            if pill(ui, Id::new("tb_beats"), br, "Bars & beats", on, true, true).on_hover_text("Show bar numbers and beat ticks on the ruler; edges snap to beats").clicked() {
                let ed = self.ed.as_mut().unwrap();
                ed.show_beats = !ed.show_beats;
            }
            if on {
                let hw = pill_size(ui, "Bar 1 at playhead", true).x;
                let hr = row.left(hw, 28.0);
                if pill(ui, Id::new("tb_bar1"), hr, "Bar 1 at playhead", false, true, true).on_hover_text("Make the playhead the first downbeat (keeps the tempo). ⌘Z undoes.").clicked() {
                    let ed = self.ed.as_mut().unwrap();
                    let mut t = ed.project.tempo.unwrap_or_else(|| stagehand_core::beats::Tempo::from_detected(ed.detected_beats.as_ref()));
                    t.downbeat_ms = ed.t.max(0.0).round() as u64;
                    ed.set_tempo(Some(t));
                }
            }
        }

        // zoom on the right
        let fit = row.right(30.0, 28.0);
        let lane_w = (bar.right() - 14.0 - (bar.left() + GUTTER)).max(50.0);
        if icon_button(ui, &self.icons, Id::new("tb_fit"), fit, "fit", false, "Fit the whole timeline (⌘0)").clicked() {
            self.ed.as_mut().unwrap().fit_view(lane_w);
        }
        let zin = row.right(30.0, 28.0);
        if icon_button(ui, &self.icons, Id::new("tb_zin"), zin, "zoom_in", false, "Zoom in (⌘+ or ⌘-scroll)").clicked() {
            let ed = self.ed.as_mut().unwrap();
            let t = ed.t;
            ed.zoom_at(1.5, t, lane_w);
        }
        let zout = row.right(30.0, 28.0);
        if icon_button(ui, &self.icons, Id::new("tb_zout"), zout, "zoom_out", false, "Zoom out (⌘-)").clicked() {
            let ed = self.ed.as_mut().unwrap();
            let t = ed.t;
            ed.zoom_at(1.0 / 1.5, t, lane_w);
        }
        // shot info
        let info = {
            let ed = self.ed.as_ref().unwrap();
            let shots = ed.shots();
            if ed.project.grouped() {
                let what = if ed.level() == Level::Song { "Group shot" } else { "Shot" };
                match ed.sel_shot() {
                    Some(s) => {
                        let (badge, _, name) = pick_look(&ed.project, ed.level(), s.pick);
                        format!("{what} {} of {} · {badge} {name} · {}–{} ({:.1}s)", ed.sel.unwrap() + 1, shots.len(), fmt(s.start_ms as f64, true), fmt(s.end_ms as f64, true), s.len() as f64 / 1000.0)
                    }
                    None => format!("{} shots", shots.len()),
                }
            } else {
            match ed.sel_seg() {
                Some(s) => format!("Shot {} of {} · {} {} · {}–{} ({:.1}s)", ed.sel.unwrap() + 1, ed.project.segs.len(), letter(s.angle), ed.project.angles[s.angle].name, fmt(s.start_ms as f64, true), fmt(s.end_ms as f64, true), s.len() as f64 / 1000.0),
                None => format!("{} shots", ed.project.segs.len()),
            }
            }
        };
        let avail = (row.right - row.x).max(0.0);
        let shown = ellipsize(ui, &info, font(12.0), avail - 10.0);
        label(ui, pos2(row.right - 6.0, bar.center().y), Align2::RIGHT_CENTER, &shown, font(12.0), MUTED);
        let _ = ctx;
    }

    #[allow(clippy::too_many_arguments)]
    fn timeline_input(&mut self, ctx: &egui::Context, resp: &egui::Response, ruler: Rect, prog: Rect, lanes: &[Rect], kinds: &[LaneKind], lane_left: f32, lane_w: f32) {
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
        let (cmd, alt) = ctx.input(|i| (i.modifiers.command, i.modifiers.alt));

        // zoom and pan with the wheel / trackpad
        if resp.hovered() {
            let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let ed = self.ed.as_mut().unwrap();
            let anchor = pointer.map_or(ed.t, |p| ed.t_of(p.x, lane_left));
            if pinch != 1.0 {
                ed.zoom_at(pinch, anchor, lane_w);
            } else if cmd && scroll.y != 0.0 {
                ed.zoom_at((scroll.y * 0.01).exp(), anchor, lane_w);
            } else if scroll.x != 0.0 || scroll.y != 0.0 {
                let dx = if scroll.x.abs() > 0.0 { scroll.x } else { scroll.y };
                ed.view_t0 -= dx as f64 / ed.pps as f64 * 1000.0;
            }
            ed.clamp_view(lane_w);
        }
        let key_zoom = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, egui::Key::Equals), i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus), i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0)));
        if key_zoom.0 || key_zoom.1 || key_zoom.2 {
            let ed = self.ed.as_mut().unwrap();
            let t = ed.t;
            if key_zoom.0 {
                ed.zoom_at(1.5, t, lane_w);
            }
            if key_zoom.1 {
                ed.zoom_at(1.0 / 1.5, t, lane_w);
            }
            if key_zoom.2 {
                ed.fit_view(lane_w);
            }
        }

        let Some(p) = pointer else { return };
        let t_at = |ed: &crate::state::Editor, x: f32| ed.t_of(x, lane_left).clamp(0.0, ed.duration());
        let lane_of = |y: f32| lanes.iter().position(|l| y >= l.top() - 2.0 && y <= l.bottom() + 2.0);

        // cursor hints
        if resp.hovered() && self.ed.as_ref().unwrap().drag.is_none() {
            let ed = self.ed.as_ref().unwrap();
            if p.y >= prog.top() && p.y <= prog.bottom() && edge_at(ed, p.x, lane_left).is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            } else if lane_of(p.y).is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }

        if resp.drag_started() {
            let origin = ctx.input(|i| i.pointer.press_origin()).unwrap_or(p);
            let ed = self.ed.as_mut().unwrap();
            if origin.y <= ruler.bottom() + 2.0 {
                ed.drag = Some(Drag::Scrub);
            } else if origin.y >= prog.top() && origin.y <= prog.bottom() {
                if let Some((i, start)) = edge_at(ed, origin.x, lane_left) {
                    ed.sel = Some(i);
                    ed.begin_gesture();
                    ed.drag = Some(Drag::Edge { i, start });
                } else {
                    ed.drag = Some(Drag::Pan);
                }
            } else if let Some(k) = lane_of(origin.y) {
                let t = t_at(ed, origin.x);
                ed.drag = Some(Drag::Paint { angle: k, from: t, to: t });
            } else {
                ed.drag = Some(Drag::Pan);
            }
        }

        if resp.dragged() {
            let drag = self.ed.as_ref().unwrap().drag.clone();
            match drag {
                Some(Drag::Scrub) => {
                    let t = t_at(self.ed.as_ref().unwrap(), p.x);
                    let ed = self.ed.as_mut().unwrap();
                    self.player.seek(ed, t);
                }
                Some(Drag::Edge { i, start }) => {
                    let ed = self.ed.as_mut().unwrap();
                    let mut t = ed.t_of(p.x, lane_left).max(0.0);
                    if !alt {
                        t = snap(ed, t, i, lane_left);
                    }
                    let t = t as u64;
                    if ed.project.grouped() {
                        // shots at a level always touch, so an edge is the cut after shot i
                        let level = ed.level();
                        let i = if start { i.saturating_sub(1) } else { i };
                        ed.live(|pr| pr.move_cut(level, i, t));
                    } else {
                        ed.live(|pr| if start { pr.move_start(i, t) } else { pr.move_end(i, t) });
                    }
                }
                Some(Drag::Paint { angle, from, .. }) => {
                    let ed = self.ed.as_mut().unwrap();
                    let mut t = ed.t_of(p.x, lane_left).clamp(0.0, ed.duration());
                    if !alt {
                        t = snap(ed, t, usize::MAX, lane_left);
                    }
                    ed.drag = Some(Drag::Paint { angle, from, to: t });
                }
                Some(Drag::Pan) => {
                    let dx = ctx.input(|i| i.pointer.delta().x);
                    let ed = self.ed.as_mut().unwrap();
                    ed.view_t0 -= dx as f64 / ed.pps as f64 * 1000.0;
                    ed.clamp_view(lane_w);
                }
                None => {}
            }
            // drag near the edge scrolls
            if matches!(self.ed.as_ref().unwrap().drag, Some(Drag::Paint { .. }) | Some(Drag::Edge { .. })) {
                let ed = self.ed.as_mut().unwrap();
                if p.x > lane_left + lane_w - 24.0 {
                    ed.view_t0 += 600.0 / ed.pps as f64 * 4.0;
                } else if p.x < lane_left + 24.0 {
                    ed.view_t0 -= 600.0 / ed.pps as f64 * 4.0;
                }
                ed.clamp_view(lane_w);
                ctx.request_repaint();
            }
        }

        if resp.drag_stopped() {
            let drag = self.ed.as_mut().unwrap().drag.take();
            match drag {
                Some(Drag::Edge { .. }) => self.ed.as_mut().unwrap().end_gesture(),
                Some(Drag::Paint { angle: li, from, to }) => {
                    let ed = self.ed.as_mut().unwrap();
                    let (a, b) = (from.min(to), from.max(to));
                    let level = ed.level();
                    let grouped = ed.project.grouped();
                    let (pick, (fs, fe)) = match kinds.get(li).copied() {
                        Some(LaneKind::Group(g)) => (Pick::Group(g), (0, ed.project.timeline_len())),
                        Some(LaneKind::Cam(x)) => (Pick::Angle(x), ed.project.angles[x].span()),
                        None => (Pick::Angle(0), (0, 0)),
                    };
                    let (a, b) = ((a as u64).max(fs), (b as u64).min(fe));
                    if b > a + 150 {
                        match pick {
                            Pick::Angle(x) if !grouped => ed.commit(|pr| pr.assign(a, b, x)),
                            p => ed.commit(|pr| pr.set_shot(level, a, b, p)),
                        }
                        ed.sel = if grouped { ed.project.shot_at(level, a) } else { ed.project.seg_at(a) };
                    } else {
                        let ed = self.ed.as_mut().unwrap();
                        self.player.seek(ed, from);
                    }
                }
                _ => {}
            }
        } else if resp.clicked() {
            let ed = self.ed.as_mut().unwrap();
            let t = t_at(ed, p.x);
            let at = ed.project.shot_at(ed.level(), t as u64);
            if p.y >= prog.top() && p.y <= prog.bottom() {
                ed.sel = at;
            } else if lane_of(p.y).is_some() {
                if let Some(i) = at {
                    ed.sel = Some(i);
                }
            }
            self.player.seek(ed, t);
        }
    }
}

/// Which shot edge is under `x`, if any: `(shot index, is its left edge)`.
fn edge_at(ed: &crate::state::Editor, x: f32, lane_left: f32) -> Option<(usize, bool)> {
    let segs: Vec<Seg> = ed.shots().iter().map(|s| Seg { start_ms: s.start_ms, end_ms: s.end_ms, angle: 0 }).collect();
    let mut best: Option<(f32, usize, bool)> = None;
    for (i, s) in segs.iter().enumerate() {
        let contiguous_prev = i > 0 && segs[i - 1].end_ms == s.start_ms;
        let d_end = (ed.x_of(s.end_ms as f64, lane_left) - x).abs();
        if d_end <= EDGE_HIT && best.map_or(true, |b| d_end < b.0) {
            best = Some((d_end, i, false));
        }
        if !contiguous_prev {
            let d_start = (ed.x_of(s.start_ms as f64, lane_left) - x).abs();
            if d_start <= EDGE_HIT && best.map_or(true, |b| d_start < b.0) {
                best = Some((d_start, i, true));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Snap `t` to the playhead, sentence starts and other shot edges when within 8 px.
fn snap(ed: &crate::state::Editor, t: f64, skip_seg: usize, lane_left: f32) -> f64 {
    let tol = 8.0 / ed.pps as f64 * 1000.0;
    let _ = lane_left;
    let mut best = (tol, t);
    let mut consider = |c: f64| {
        let d = (c - t).abs();
        if d < best.0 {
            best = (d, c);
        }
    };
    consider(ed.t);
    if let Some(b) = &ed.beats {
        for &d in &b.downbeats_ms {
            consider(d as f64);
        }
        if ed.show_beats {
            for &x in &b.beats_ms {
                consider(x as f64);
            }
        }
    }
    for s in &ed.sents {
        consider(s.t0 as f64);
    }
    for (i, s) in ed.shots().iter().enumerate() {
        if i != skip_seg {
            consider(s.start_ms as f64);
            consider(s.end_ms as f64);
        }
    }
    best.1
}

fn r_(n: u8) -> egui::CornerRadius {
    egui::CornerRadius::same(n)
}

fn fill_clip(p: &egui::Painter, rect: Rect, rad: u8, color: Color32) {
    p.rect_filled(rect, r_(rad), color);
}

fn clip_text(ui: &Ui, _rect: Rect, pos: Pos2, text: &str, f: egui::FontId, color: Color32) {
    if !text.is_empty() {
        ui.painter().text(pos, Align2::LEFT_CENTER, text, f, color);
    }
}

/// Diagonal stripes for a removed stretch.
fn hatch(p: &egui::Painter, r: Rect, color: Color32) {
    let p = p.with_clip_rect(r);
    p.rect_filled(r, 0.0, alpha(SHADE, 0.9));
    let h = r.height();
    let mut x = r.left() - h;
    while x < r.right() {
        p.line_segment([pos2(x, r.bottom()), pos2(x + h, r.top())], Stroke::new(1.0, alpha(color, 0.7)));
        x += 8.0;
    }
}
