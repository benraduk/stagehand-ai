//! Camera groups (nested multicam) for music projects.
//!
//! A band shoot often has several cameras on each player. A [`Group`] bundles one player's cameras
//! and carries its own cut over the whole song (which of *their* cameras is live). That inner cut
//! keeps running while the group is off screen, like a multicam clip inside a multicam clip. The
//! top cut ([`Project::top`]) chooses, for each stretch of the song, a group or a camera that is in
//! no group. A camera is in one group at most.
//!
//! The picture is the top pick resolved through the group's inner cut. That flattened result is
//! always kept in [`Project::segs`], so playback, export and every older edit tool keep working on
//! plain camera shots. An edit made on the flat shots (painting a camera onto a stretch, moving a
//! cut) is taken back into the structure by [`Project::normalize`]: the stretch goes to the
//! camera's group at the top, and to that camera inside the group. Off-screen inner cuts are left
//! alone.

use crate::project::{new_id, Project, Seg, MIN_SEG_MS};
use serde::{Deserialize, Serialize};

/// What the top cut shows: a camera that is in no group, or a group (whose inner cut picks the camera).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    Angle(usize),
    Group(usize),
}

/// One stretch of the top cut.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct TopSeg {
    pub start_ms: u64,
    pub end_ms: u64,
    pub pick: Pick,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Index into the app's palette (8 colours).
    #[serde(default)]
    pub color: u8,
    /// Camera (angle) indices, in the order they were given.
    pub members: Vec<usize>,
    /// The group's own cut over the whole song; every shot shows one of `members`.
    pub segs: Vec<Seg>,
}

// ───────── tiling helpers, shared by the top cut and the inner cuts

type Piece<K> = (u64, u64, K);

/// Make `v` tile `[0, len)`: sorted, clipped, gaps given to the shot before, no slivers, equal
/// neighbours merged. `fill` is used when nothing is left.
fn retile<K: Copy + PartialEq>(v: &mut Vec<Piece<K>>, len: u64, fill: Option<K>) {
    let mut src = std::mem::take(v);
    src.retain(|s| s.0 < len && s.1 > s.0);
    src.sort_by_key(|s| (s.0, s.1));
    let mut out: Vec<Piece<K>> = Vec::new();
    for (s, e, k) in src {
        let a = out.last().map_or(0, |l| l.1).max(s);
        let b = e.min(len);
        if b <= a {
            continue;
        }
        if let Some(l) = out.last_mut() {
            l.1 = a;
        }
        let a = if out.is_empty() { 0 } else { a };
        out.push((a, b, k));
    }
    if out.is_empty() && len > 0 {
        if let Some(k) = fill {
            out.push((0, len, k));
        }
    }
    if let Some(l) = out.last_mut() {
        l.1 = len;
    }
    let mut i = 0;
    while out.len() > 1 && i < out.len() {
        if out[i].1 - out[i].0 < MIN_SEG_MS {
            if i > 0 {
                out[i - 1].1 = out[i].1;
            } else {
                out[1].0 = out[0].0;
            }
            out.remove(i);
        } else {
            i += 1;
        }
    }
    merge(&mut out);
    *v = out;
}

fn merge<K: Copy + PartialEq>(v: &mut Vec<Piece<K>>) {
    let mut out: Vec<Piece<K>> = Vec::with_capacity(v.len());
    for s in v.drain(..) {
        match out.last_mut() {
            Some(l) if l.1 == s.0 && l.2 == s.2 => l.1 = s.1,
            _ => out.push(s),
        }
    }
    *v = out;
}

/// Show `k` over `[a, b)`, cutting whatever was there.
fn paint<K: Copy + PartialEq>(v: &mut Vec<Piece<K>>, a: u64, b: u64, k: K) {
    if b <= a {
        return;
    }
    let mut out = Vec::with_capacity(v.len() + 2);
    for &(s, e, x) in v.iter() {
        if e <= a || s >= b {
            out.push((s, e, x));
            continue;
        }
        if s < a {
            out.push((s, a, x));
        }
        if e > b {
            out.push((b, e, x));
        }
    }
    out.push((a, b, k));
    out.sort_by_key(|s| s.0);
    merge(&mut out);
    *v = out;
}

/// "From this time on, show this" switch points as pieces over `[0, len)`.
fn from_switches<K: Copy + PartialEq>(sw: &[(u64, K)], len: u64) -> Vec<Piece<K>> {
    let mut sw = sw.to_vec();
    sw.sort_by_key(|s| s.0);
    let mut out = Vec::new();
    for (i, &(t, k)) in sw.iter().enumerate() {
        let e = sw.get(i + 1).map_or(len, |n| n.0);
        let t = if i == 0 { 0 } else { t };
        if e > t {
            out.push((t, e, k));
        }
    }
    out
}

fn snap<K: Copy + PartialEq>(v: &mut Vec<Piece<K>>, fps: crate::timebase::Fps) {
    for i in 1..v.len() {
        if v[i - 1].1 == v[i].0 {
            let t = fps.snap(v[i].0);
            v[i - 1].1 = t;
            v[i].0 = t;
        }
    }
    v.retain(|s| s.1 > s.0);
    merge(v);
}

fn seg_pieces(s: &[Seg]) -> Vec<Piece<usize>> {
    s.iter().map(|s| (s.start_ms, s.end_ms, s.angle)).collect()
}
fn to_segs(v: &[Piece<usize>]) -> Vec<Seg> {
    v.iter().map(|&(start_ms, end_ms, angle)| Seg { start_ms, end_ms, angle }).collect()
}
fn top_pieces(s: &[TopSeg]) -> Vec<Piece<Pick>> {
    s.iter().map(|s| (s.start_ms, s.end_ms, s.pick)).collect()
}
fn to_top(v: &[Piece<Pick>]) -> Vec<TopSeg> {
    v.iter().map(|&(start_ms, end_ms, pick)| TopSeg { start_ms, end_ms, pick }).collect()
}

impl Project {
    /// Camera groups are in use (music projects only).
    pub fn grouped(&self) -> bool {
        self.has_master() && !self.groups.is_empty()
    }

    /// The group camera `angle` belongs to.
    pub fn group_of(&self, angle: usize) -> Option<usize> {
        self.groups.iter().position(|g| g.members.contains(&angle))
    }

    /// What the top cut shows when camera `angle` is on screen.
    pub fn pick_of(&self, angle: usize) -> Pick {
        self.group_of(angle).map_or(Pick::Angle(angle), Pick::Group)
    }

    /// The top pick at `t`.
    pub fn pick_at(&self, t: u64) -> Option<Pick> {
        self.top.iter().find(|s| t >= s.start_ms && t < s.end_ms).map(|s| s.pick)
    }

    /// The camera group `g`'s own cut shows at `t` (on screen or not).
    pub fn inner_at(&self, g: usize, t: u64) -> Option<usize> {
        self.groups.get(g)?.segs.iter().find(|s| t >= s.start_ms && t < s.end_ms).map(|s| s.angle)
    }

    /// The first member of group `g` that can be shown, else its first member.
    fn group_fill(&self, g: usize) -> Option<usize> {
        let m = &self.groups[g].members;
        m.iter().copied().find(|&a| self.usable(a)).or_else(|| m.first().copied())
    }

    /// The flat picture: the top cut resolved through each group's inner cut.
    pub fn flatten(&self) -> Vec<Seg> {
        let mut out: Vec<Piece<usize>> = Vec::new();
        for t in &self.top {
            match t.pick {
                Pick::Angle(a) => out.push((t.start_ms, t.end_ms, a)),
                Pick::Group(g) => {
                    let Some(gr) = self.groups.get(g) else { continue };
                    for s in &gr.segs {
                        let (a, b) = (s.start_ms.max(t.start_ms), s.end_ms.min(t.end_ms));
                        if b > a {
                            out.push((a, b, s.angle));
                        }
                    }
                }
            }
        }
        merge(&mut out);
        to_segs(&out)
    }

    /// Replace the groups. Each entry is a name and its cameras; a camera already used by an
    /// earlier entry is dropped from later ones, and an empty group is dropped. The picture stays
    /// as it is: the current shots decide the first top cut and inner cuts. A group with the same
    /// cameras as before keeps its inner cut. An empty list removes all groups.
    pub fn set_groups(&mut self, groups: Vec<(String, Vec<usize>)>) {
        if self.grouped() {
            self.absorb();
            self.segs = self.flatten();
        }
        let old = std::mem::take(&mut self.groups);
        self.top.clear();
        let n = self.angles.len();
        let mut used = vec![false; n];
        for (name, members) in groups {
            let mut m = Vec::new();
            for a in members {
                if a < n && !used[a] {
                    used[a] = true;
                    m.push(a);
                }
            }
            if m.is_empty() {
                continue;
            }
            let keep = old.iter().find(|o| {
                let (mut x, mut y) = (o.members.clone(), m.clone());
                x.sort();
                y.sort();
                x == y
            });
            let id = keep.map_or_else(|| new_id("g"), |o| o.id.clone());
            let segs = keep.map(|o| o.segs.clone()).unwrap_or_default();
            // a new group gets the first colour no other group uses
            let color = keep.map(|o| o.color).unwrap_or_else(|| (0..8u8).find(|c| !self.groups.iter().any(|g| g.color == *c)).unwrap_or(self.groups.len() as u8 % 8));
            self.groups.push(Group { id, name, color, members: m, segs });
        }
        self.normalize();
    }

    /// Show `pick` on the top cut over `[a, b)`.
    pub fn assign_top(&mut self, a: u64, b: u64, pick: Pick) {
        if !self.grouped() || !self.pick_ok(pick) {
            return;
        }
        let mut v = top_pieces(&self.top);
        paint(&mut v, a, b, pick);
        self.top = to_top(&v);
        self.segs = self.flatten();
        self.normalize();
    }

    /// Inside group `g`, show camera `angle` over `[a, b)` (whether or not the group is on screen).
    pub fn assign_inner(&mut self, g: usize, a: u64, b: u64, angle: usize) {
        if !self.grouped() || g >= self.groups.len() || !self.groups[g].members.contains(&angle) || !self.usable(angle) {
            return;
        }
        let mut v = seg_pieces(&self.groups[g].segs);
        paint(&mut v, a, b, angle);
        self.groups[g].segs = to_segs(&v);
        self.segs = self.flatten();
        self.normalize();
    }

    /// Replace the top cut with switch points.
    pub fn top_switches(&mut self, sw: &[(u64, Pick)]) {
        if !self.grouped() {
            return;
        }
        let sw: Vec<(u64, Pick)> = sw.iter().copied().filter(|s| self.pick_ok(s.1)).collect();
        if sw.is_empty() {
            return;
        }
        self.top = to_top(&from_switches(&sw, self.timeline_len()));
        self.segs = self.flatten();
        self.normalize();
    }

    /// Replace group `g`'s inner cut with switch points.
    pub fn inner_switches(&mut self, g: usize, sw: &[(u64, usize)]) {
        if !self.grouped() || g >= self.groups.len() {
            return;
        }
        let sw: Vec<(u64, usize)> = sw.iter().copied().filter(|s| self.groups[g].members.contains(&s.1) && self.usable(s.1)).collect();
        if sw.is_empty() {
            return;
        }
        self.groups[g].segs = to_segs(&from_switches(&sw, self.timeline_len()));
        self.segs = self.flatten();
        self.normalize();
    }

    fn pick_ok(&self, p: Pick) -> bool {
        match p {
            Pick::Angle(a) => self.usable(a) && self.group_of(a).is_none(),
            Pick::Group(g) => g < self.groups.len(),
        }
    }

    /// Take the flat shots back into the structure: each shot's stretch goes to its camera's group
    /// on the top cut, and to that camera inside the group. Nothing changes where they agree.
    fn absorb(&mut self) {
        let flat = self.segs.clone();
        if flat == self.flatten() {
            return;
        }
        let mut top = top_pieces(&self.top);
        let mut inner: Vec<Vec<Piece<usize>>> = self.groups.iter().map(|g| seg_pieces(&g.segs)).collect();
        for s in &flat {
            let p = self.pick_of(s.angle);
            paint(&mut top, s.start_ms, s.end_ms, p);
            if let Pick::Group(g) = p {
                paint(&mut inner[g], s.start_ms, s.end_ms, s.angle);
            }
        }
        self.top = to_top(&top);
        for (g, v) in inner.into_iter().enumerate() {
            self.groups[g].segs = to_segs(&v);
        }
    }

    /// Called by [`Project::normalize`] for music projects, after the flat shots are valid.
    pub(crate) fn normalize_groups(&mut self) {
        if !self.has_master() {
            return;
        }
        if self.groups.is_empty() {
            self.top.clear();
            return;
        }
        let n = self.angles.len();
        // one group per camera, cameras that exist, no empty groups
        let mut used = vec![false; n];
        let mut remap: Vec<Option<usize>> = Vec::with_capacity(self.groups.len());
        let mut kept = Vec::new();
        for mut g in std::mem::take(&mut self.groups) {
            g.members.retain(|&a| a < n && !std::mem::replace(&mut used[a], true));
            if g.members.is_empty() {
                remap.push(None);
            } else {
                remap.push(Some(kept.len()));
                kept.push(g);
            }
        }
        self.groups = kept;
        for t in &mut self.top {
            if let Pick::Group(g) = t.pick {
                // a vanished group: the flat shots below decide what goes here
                t.pick = remap.get(g).copied().flatten().map_or(Pick::Angle(usize::MAX), Pick::Group);
            }
        }
        if self.groups.is_empty() {
            self.top.clear();
            return;
        }
        let len = self.timeline_len();
        if self.top.is_empty() {
            // just grouped: the top cut follows the current shots
            self.top = self.segs.iter().map(|s| TopSeg { start_ms: s.start_ms, end_ms: s.end_ms, pick: self.pick_of(s.angle) }).collect();
            for g in 0..self.groups.len() {
                if self.groups[g].segs.is_empty() {
                    let m = self.groups[g].members.clone();
                    let mut v: Vec<Piece<usize>> = self.segs.iter().filter(|s| m.contains(&s.angle)).map(|s| (s.start_ms, s.end_ms, s.angle)).collect();
                    retile(&mut v, len, self.group_fill(g));
                    self.groups[g].segs = to_segs(&v);
                }
            }
        }
        self.absorb();
        // drop what can no longer be shown, then tile again
        for g in 0..self.groups.len() {
            let m = self.groups[g].members.clone();
            let mut v = seg_pieces(&self.groups[g].segs);
            v.retain(|s| m.contains(&s.2));
            retile(&mut v, len, self.group_fill(g));
            self.groups[g].segs = to_segs(&v);
        }
        let mut top = top_pieces(&self.top);
        let ok: Vec<bool> = top.iter().map(|s| self.pick_ok(s.2)).collect();
        let mut i = 0;
        top.retain(|_| {
            i += 1;
            ok[i - 1]
        });
        retile(&mut top, len, Some(Pick::Group(0)));
        self.top = to_top(&top);
        self.segs = self.flatten();
    }

    /// Snap the top cut and every inner cut to frame starts (see [`Project::snap_to_frames`]).
    pub(crate) fn snap_groups(&mut self, fps: crate::timebase::Fps) {
        self.absorb();
        let mut top = top_pieces(&self.top);
        snap(&mut top, fps);
        self.top = to_top(&top);
        for g in &mut self.groups {
            let mut v = seg_pieces(&g.segs);
            snap(&mut v, fps);
            g.segs = to_segs(&v);
        }
        self.segs = self.flatten();
    }

    /// Fix the groups after camera `i` was removed from `angles` (`fb` stands in for it on the
    /// top cut).
    pub(crate) fn groups_remove_angle(&mut self, i: usize, fb: usize) {
        let fix = |a: usize| if a > i { a - 1 } else { a };
        for g in &mut self.groups {
            g.members.retain(|&a| a != i);
            g.members.iter_mut().for_each(|a| *a = fix(*a));
            g.segs.retain(|s| s.angle != i);
            g.segs.iter_mut().for_each(|s| s.angle = fix(s.angle));
        }
        for t in &mut self.top {
            if let Pick::Angle(a) = t.pick {
                t.pick = Pick::Angle(if a == i { fb } else { fix(a) });
            }
        }
        // empty groups go; what they showed falls back to `fb`
        let mut k = 0;
        let mut remap = Vec::new();
        for g in &self.groups {
            remap.push(if g.members.is_empty() { None } else { k += 1; Some(k - 1) });
        }
        self.groups.retain(|g| !g.members.is_empty());
        for t in &mut self.top {
            if let Pick::Group(g) = t.pick {
                t.pick = remap[g].map_or(Pick::Angle(fb), Pick::Group);
            }
        }
        if !self.groups.is_empty() {
            let fb_pick = self.pick_of(fb);
            for t in &mut self.top {
                if t.pick == Pick::Angle(fb) {
                    t.pick = fb_pick;
                }
            }
            for g in 0..self.groups.len() {
                let mut v = seg_pieces(&self.groups[g].segs);
                retile(&mut v, self.timeline_len(), self.group_fill(g));
                self.groups[g].segs = to_segs(&v);
            }
        }
        self.segs = self.flatten();
        if self.groups.is_empty() {
            self.top.clear();
        }
    }
}

/// Which cut is being edited: the whole song (the main cut between groups and loose cameras, or the
/// plain shots when there are no groups), or the own cut of one group.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    #[default]
    Song,
    Group(usize),
}

/// One shot of the cut at some [`Level`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shot {
    pub start_ms: u64,
    pub end_ms: u64,
    pub pick: Pick,
}

impl Shot {
    pub fn len(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

impl Project {
    /// `level`, or the whole song when it names a group that no longer exists.
    pub fn level_ok(&self, level: Level) -> Level {
        match level {
            Level::Group(g) if self.grouped() && g < self.groups.len() => level,
            _ => Level::Song,
        }
    }

    /// The shots of the cut at `level`.
    pub fn shots(&self, level: Level) -> Vec<Shot> {
        match self.level_ok(level) {
            Level::Song if self.grouped() => self.top.iter().map(|t| Shot { start_ms: t.start_ms, end_ms: t.end_ms, pick: t.pick }).collect(),
            Level::Song => self.segs.iter().map(|s| Shot { start_ms: s.start_ms, end_ms: s.end_ms, pick: Pick::Angle(s.angle) }).collect(),
            Level::Group(g) => self.groups[g].segs.iter().map(|s| Shot { start_ms: s.start_ms, end_ms: s.end_ms, pick: Pick::Angle(s.angle) }).collect(),
        }
    }

    pub fn shot_at(&self, level: Level, t: u64) -> Option<usize> {
        self.shots(level).iter().position(|s| t >= s.start_ms && t < s.end_ms)
    }

    /// What can go on screen at `level`, in the order number keys 1–9 pick them: groups then
    /// loose cameras for the whole song, or a group's cameras inside it.
    pub fn choices(&self, level: Level) -> Vec<Pick> {
        match self.level_ok(level) {
            Level::Song if self.grouped() => {
                let mut v: Vec<Pick> = (0..self.groups.len()).map(Pick::Group).collect();
                v.extend((0..self.angles.len()).filter(|&a| self.group_of(a).is_none()).map(Pick::Angle));
                v
            }
            Level::Song => (0..self.angles.len()).map(Pick::Angle).collect(),
            Level::Group(g) => self.groups[g].members.iter().copied().map(Pick::Angle).collect(),
        }
    }

    /// Show `pick` over `[a, b)` at `level`.
    pub fn set_shot(&mut self, level: Level, a: u64, b: u64, pick: Pick) {
        match (self.level_ok(level), pick) {
            (Level::Song, p) if self.grouped() => self.assign_top(a, b, p),
            (Level::Song, Pick::Angle(x)) => self.assign(a, b, x),
            (Level::Group(g), Pick::Angle(x)) => self.assign_inner(g, a, b, x),
            _ => {}
        }
    }

    /// Move the cut between shot `i` and `i + 1` at `level` to `t` (kept a sliver away from both
    /// neighbours' far ends).
    pub fn move_cut(&mut self, level: Level, i: usize, t: u64) {
        let level = self.level_ok(level);
        if level == Level::Song && !self.grouped() {
            return self.move_end(i, t);
        }
        let mut v: Vec<Piece<Pick>> = self.shots(level).iter().map(|s| (s.start_ms, s.end_ms, s.pick)).collect();
        if i + 1 >= v.len() {
            return;
        }
        let t = t.clamp(v[i].0 + MIN_SEG_MS, v[i + 1].1.saturating_sub(MIN_SEG_MS).max(v[i].0 + MIN_SEG_MS));
        // a transition on this cut (when it is on screen) moves with it; normalize drops it if
        // the cut is no longer on screen
        self.rekey_transition(v[i].1, t);
        v[i].1 = t;
        v[i + 1].0 = t;
        match level {
            Level::Song => self.top = to_top(&v),
            Level::Group(g) => {
                self.groups[g].segs = v.iter().filter_map(|&(a, b, p)| if let Pick::Angle(x) = p { Some(Seg { start_ms: a, end_ms: b, angle: x }) } else { None }).collect()
            }
        }
        self.segs = self.flatten();
        self.normalize();
    }

    /// Remove shot `i` at `level` without removing time: the shot before it (or after it, for the
    /// first) takes its place.
    pub fn heal_shot(&mut self, level: Level, i: usize) {
        let level = self.level_ok(level);
        if level == Level::Song && !self.grouped() {
            return self.heal(i);
        }
        let v = self.shots(level);
        if v.len() < 2 || i >= v.len() {
            return;
        }
        let j = if i == 0 { 1 } else { i - 1 };
        let s = v[i];
        self.set_shot(level, s.start_ms, s.end_ms, v[j].pick);
    }

    /// Auto-cut on the bar lines at `level`: between groups and loose cameras for the whole song,
    /// between a group's cameras inside it. Returns false when nothing could be cut.
    pub fn bar_cut(&mut self, level: Level, beats: &crate::beats::Beats, bars: usize, sections: &[crate::sections::Section]) -> bool {
        let level = self.level_ok(level);
        let len = self.timeline_len();
        // transitions on cuts that survive the re-cut (once snapped to frames) are kept
        let kept = self.transitions.clone();
        let span_of = |p: &Project, m: &[usize]| -> Option<(u64, u64)> {
            let u: Vec<(u64, u64)> = m.iter().filter(|&&a| p.usable(a)).map(|&a| p.angles[a].span()).collect();
            Some((u.iter().map(|s| s.0).min()?, u.iter().map(|s| s.1).max()?))
        };
        match level {
            Level::Song if !self.grouped() => {
                let sw = crate::beats::first_cut(self, beats, bars, sections);
                if sw.is_empty() {
                    return false;
                }
                self.from_switches(&sw, &[]);
            }
            Level::Song => {
                let mut choices: Vec<(Pick, (u64, u64))> = Vec::new();
                for p in self.choices(Level::Song) {
                    let sp = match p {
                        Pick::Group(g) => span_of(self, &self.groups[g].members),
                        Pick::Angle(a) => Some(self.angles[a].span()).filter(|_| self.usable(a)),
                    };
                    if let Some(sp) = sp {
                        choices.push((p, sp));
                    }
                }
                let spans: Vec<(u64, u64)> = choices.iter().map(|c| c.1).collect();
                let sw: Vec<(u64, Pick)> = crate::beats::cut_on_bars(len, beats, bars, sections, &spans).into_iter().map(|(t, k)| (t, choices[k].0)).collect();
                if sw.is_empty() {
                    return false;
                }
                self.top_switches(&sw);
            }
            Level::Group(g) => {
                let m: Vec<usize> = self.groups[g].members.iter().copied().filter(|&a| self.usable(a)).collect();
                let spans: Vec<(u64, u64)> = m.iter().map(|&a| self.angles[a].span()).collect();
                let sw: Vec<(u64, usize)> = crate::beats::cut_on_bars(len, beats, bars, sections, &spans).into_iter().map(|(t, k)| (t, m[k])).collect();
                if sw.is_empty() {
                    return false;
                }
                self.inner_switches(g, &sw);
            }
        }
        self.snap_to_frames(crate::timebase::project_fps(self));
        self.keep_transitions_from(&kept);
        true
    }
}

/// Words in file names that describe the shot, not who is in it.
const SHOT_WORDS: &[&str] = &[
    "wide", "ws", "closeup", "close", "up", "cu", "ecu", "mcu", "mid", "medium", "ms", "mws", "tight", "long", "shot", "cam", "camera", "angle",
    "direct", "front", "side", "left", "right", "top", "low", "high", "overhead", "back", "rear", "pov", "a", "b", "c", "take", "tk", "clip", "main",
    "master", "iso", "the", "and", "of", "on", "gopro", "iphone", "phone", "zoom", "pan", "static", "handheld", "gimbal", "drone", "mov", "mp4",
];

/// Group cameras by who is in them, from their file names: "Closeup - Jezza Direct" and
/// "Wide - Jezza" both go to "Jezza". Only names shared by two or more cameras make a group;
/// everything else stays loose. Returns (name, camera indices), in camera order.
pub fn suggest_groups(names: &[String]) -> Vec<(String, Vec<usize>)> {
    let mut out: Vec<(String, String, Vec<usize>)> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let stem = n.rsplit_once('.').filter(|(_, e)| e.len() <= 4 && !e.contains(' ')).map_or(n.as_str(), |(s, _)| s);
        let words: Vec<&str> = stem
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
            .filter(|w| !SHOT_WORDS.contains(&w.to_lowercase().as_str()))
            .collect();
        let Some(who) = words.first() else { continue };
        let key = who.to_lowercase();
        match out.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.2.push(i),
            None => out.push((key, who.to_string(), vec![i])),
        }
    }
    out.into_iter().filter(|g| g.2.len() >= 2).map(|g| (g.1, g.2)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Angle, Master, SyncStatus};

    /// A 60 s song, 5 cameras covering all of it: Jez on 0 and 1, Ben on 2 and 3, a wide on 4.
    fn band() -> Project {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 60_000, ..Default::default() }), ..Default::default() };
        for n in ["Closeup - Jezza Direct", "Wide - Jezza", "Closeup - Ben Bass", "Side - Ben", "Wide stage"] {
            p.angles.push(Angle { name: n.into(), duration_ms: 60_000, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        }
        p.reset_edit(4);
        p
    }

    fn tiles(v: &[Seg], len: u64) {
        assert_eq!(v.first().unwrap().start_ms, 0);
        assert_eq!(v.last().unwrap().end_ms, len);
        assert!(v.windows(2).all(|w| w[0].end_ms == w[1].start_ms), "{v:?}");
    }

    #[test]
    fn groups_come_from_file_names() {
        let names: Vec<String> = ["Closeup - Jezza Direct.mov", "Wide - Jezza.mp4", "Closeup - Ben Bass.mov", "Side_Ben_02.mov", "Wide stage.mov", "Crowd.mov"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let g = suggest_groups(&names);
        assert_eq!(g, vec![("Jezza".to_string(), vec![0, 1]), ("Ben".to_string(), vec![2, 3])]);
    }

    #[test]
    fn grouping_keeps_the_picture() {
        let mut p = band();
        p.assign(10_000, 20_000, 0);
        p.assign(20_000, 30_000, 2);
        let before = p.segs.clone();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        assert!(p.grouped());
        assert_eq!(p.segs, before);
        assert_eq!(p.top.iter().map(|t| t.pick).collect::<Vec<_>>(), vec![Pick::Angle(4), Pick::Group(0), Pick::Group(1), Pick::Angle(4)]);
        for g in &p.groups {
            tiles(&g.segs, 60_000);
        }
        // ungrouping leaves the picture too
        p.set_groups(vec![]);
        assert!(!p.grouped() && p.top.is_empty());
        assert_eq!(p.segs, before);
    }

    #[test]
    fn inner_cuts_keep_running_off_screen() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        // Jez's own cut: cam 0 until 25 s, then cam 1
        p.inner_switches(0, &[(0, 0), (25_000, 1)]);
        assert_eq!(p.segs.len(), 1, "Jez is off screen, the picture is unchanged");
        // the top cut goes to Jez from 20 s to 30 s: the inner cut at 25 s shows up
        p.assign_top(20_000, 30_000, Pick::Group(0));
        let flat: Vec<(u64, u64, usize)> = p.segs.iter().map(|s| (s.start_ms, s.end_ms, s.angle)).collect();
        assert_eq!(flat, vec![(0, 20_000, 4), (20_000, 25_000, 0), (25_000, 30_000, 1), (30_000, 60_000, 4)]);
        // export and preview follow the flat shots
        let plan = p.plan();
        assert!(plan.video.iter().any(|v| v.angle == 1 && v.t_ms == 25_000));
        assert_eq!(plan.out_len, 60_000);
        // Ben's group is untouched and still tiles the song
        tiles(&p.groups[1].segs, 60_000);
    }

    #[test]
    fn flat_edits_go_back_into_the_groups() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        p.inner_switches(0, &[(0, 0), (40_000, 1)]);
        // painting cam 1 straight onto the flat timeline (what the app does today)
        p.assign(10_000, 20_000, 1);
        p.normalize();
        assert_eq!(p.pick_at(15_000), Some(Pick::Group(0)));
        assert_eq!(p.inner_at(0, 15_000), Some(1), "the camera went into the group's cut");
        assert_eq!(p.inner_at(0, 30_000), Some(0), "off screen, the old inner cut stays");
        assert_eq!(p.inner_at(0, 45_000), Some(1));
        // moving a cut on the flat timeline moves it in the structure
        let i = p.seg_at(15_000).unwrap();
        p.move_end(i, 22_000);
        p.normalize();
        assert_eq!(p.pick_at(21_000), Some(Pick::Group(0)));
        assert_eq!(p.segs, p.flatten());
        tiles(&p.segs, 60_000);
    }

    #[test]
    fn a_camera_is_in_one_group_only() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Also".into(), vec![1, 2]), ("Empty".into(), vec![0])]);
        assert_eq!(p.groups.iter().map(|g| g.members.clone()).collect::<Vec<_>>(), vec![vec![0, 1], vec![2]]);
        // a loose camera cannot be painted inside a group, and a grouped one cannot sit loose on top
        p.assign_inner(0, 0, 10_000, 2);
        assert!(p.groups[0].segs.iter().all(|s| s.angle != 2));
        p.assign_top(0, 10_000, Pick::Angle(0));
        assert_ne!(p.pick_at(5_000), Some(Pick::Angle(0)));
    }

    #[test]
    fn removing_a_camera_fixes_the_groups() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        p.assign_top(0, 30_000, Pick::Group(1));
        p.inner_switches(1, &[(0, 2), (10_000, 3)]);
        p.remove_angle(3);
        assert_eq!(p.groups[1].members, vec![2]);
        assert!(p.groups[1].segs.iter().all(|s| s.angle == 2));
        tiles(&p.groups[1].segs, 60_000);
        assert!(p.segs.iter().all(|s| s.angle < 4));
        // the wide shot moved from 4 to 3
        assert_eq!(p.pick_at(40_000), Some(Pick::Angle(3)));
        assert_eq!(p.segs, p.flatten());
        // removing a whole group's cameras drops the group
        p.remove_angle(2);
        assert_eq!(p.groups.len(), 1);
        assert_eq!(p.segs, p.flatten());
        tiles(&p.segs, 60_000);
    }

    #[test]
    fn cuts_on_every_level_snap_to_frames() {
        let mut p = band();
        for a in &mut p.angles {
            a.fps = 25.0;
        }
        p.set_groups(vec![("Jez".into(), vec![0, 1])]);
        p.inner_switches(0, &[(0, 0), (12_345, 1)]);
        p.top_switches(&[(0, Pick::Angle(4)), (10_011, Pick::Group(0))]);
        p.snap_to_frames(crate::timebase::project_fps(&p));
        assert_eq!(p.top[1].start_ms, 10_000);
        assert_eq!(p.groups[0].segs[1].start_ms, 12_360);
        assert_eq!(p.segs, p.flatten());
    }


    #[test]
    fn editing_at_each_level() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        assert_eq!(p.choices(Level::Song), vec![Pick::Group(0), Pick::Group(1), Pick::Angle(4)]);
        assert_eq!(p.choices(Level::Group(1)), vec![Pick::Angle(2), Pick::Angle(3)]);
        assert_eq!(p.level_ok(Level::Group(7)), Level::Song);
        p.set_shot(Level::Song, 10_000, 30_000, Pick::Group(1));
        p.set_shot(Level::Group(1), 20_000, 60_000, Pick::Angle(3));
        assert_eq!(p.shots(Level::Song).len(), 3);
        assert_eq!(p.shots(Level::Group(1)).len(), 2);
        // move the main cut at 30 s to 35 s: Ben's own cut shows through further
        p.move_cut(Level::Song, 1, 35_000);
        assert_eq!(p.angle_at(33_000), Some(3));
        // move Ben's own cut at 20 s to 25 s
        p.move_cut(Level::Group(1), 0, 25_000);
        assert_eq!(p.angle_at(22_000), Some(2));
        assert_eq!(p.angle_at(26_000), Some(3));
        // delete Ben's shot on the main cut: the wide takes it back
        let i = p.shot_at(Level::Song, 15_000).unwrap();
        p.heal_shot(Level::Song, i);
        assert!(p.segs.iter().all(|s| s.angle == 4));
        assert_eq!(p.inner_at(1, 30_000), Some(3), "Ben's own cut is kept");
        // colours: each group its own
        assert_ne!(p.groups[0].color, p.groups[1].color);
    }

    #[test]
    fn auto_cut_at_each_level() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1]), ("Ben".into(), vec![2, 3])]);
        let d: Vec<u64> = (0..30).map(|i| i * 2_000).collect();
        let b = crate::beats::Beats { bpm: 120.0, beats_ms: d.clone(), downbeats_ms: d, confidence: 1.0 };
        assert!(p.bar_cut(Level::Song, &b, 1, &[]));
        let picks: std::collections::HashSet<_> = p.top.iter().map(|t| t.pick).collect();
        assert_eq!(picks.len(), 3, "both groups and the loose wide: {:?}", p.top);
        assert!(p.bar_cut(Level::Group(0), &b, 2, &[]));
        assert!(p.groups[0].segs.len() > 5);
        assert_eq!(p.segs, p.flatten());
    }

    #[test]
    fn groups_survive_a_save() {
        let mut p = band();
        p.set_groups(vec![("Jez".into(), vec![0, 1])]);
        p.assign_top(0, 10_000, Pick::Group(0));
        let j = serde_json::to_string(&p).unwrap();
        assert!(j.contains("\"group\":0"));
        let q: Project = serde_json::from_str(&j).unwrap();
        assert_eq!(q.groups, p.groups);
        assert_eq!(q.top, p.top);
    }
}
