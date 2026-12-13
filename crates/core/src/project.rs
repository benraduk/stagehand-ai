//! The project model: camera angles lined up on one timeline, and the shots (the edit) cut from them.
//!
//! Everything is expressed in *timeline time*: milliseconds on the shared clock the cameras were
//! lined up on. An angle's file starts at `offset_ms` on that clock. A [`Seg`] says "from `start_ms`
//! to `end_ms` show this angle"; the edit is the list of segments played back to back, so a gap
//! between two segments is a section that was cut out (a ripple delete).
//!
//! Stagehand adds a **master track**: a separate mastered audio file (the song). When a project
//! has one, the shared clock *is* the master: timeline 0 is the first sample of the song, the
//! timeline is exactly as long as the song, every angle's `offset_ms` says where its first frame
//! sits on the song, and the sound of the edit is always the master, never a camera microphone.

pub use crate::groups::{Group, Level, Pick, Shot, TopSeg};
pub use crate::transitions::{PlanTransition, Transition, TransitionKind, TransitionStyle};
use serde::{Deserialize, Serialize};

pub const MIN_SEG_MS: u64 = 120;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn new_id(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(now_ms());
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    format!("{prefix}{:010x}", h.finish() & 0xff_ffff_ffff)
}

/// A file-system safe slug for folder and file names.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let t = out.trim_matches('-').to_string();
    let t: String = t.chars().take(60).collect();
    if t.is_empty() { "edit".into() } else { t }
}

/// `A`, `B`, ... `Z`, `AA`.
pub fn letter(i: usize) -> String {
    let mut n = i;
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}

/// The mastered song every take is synced to. Audio only; never trimmed, moved or replaced.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Master {
    pub path: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u16,
}

/// How an angle's place on the master was decided.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    /// Not synced yet (or the project has no master and uses EditAI's camera-to-camera sync).
    #[default]
    Unsynced,
    /// One clear match; safe to use.
    Confident,
    /// Two or more equally good places on the song (a take of a repeated chorus): needs a choice.
    Ambiguous,
    /// No usable match (no sound, wrong song, too quiet).
    Failed,
    /// Set by hand; re-syncing leaves it alone.
    Manual,
}

impl SyncStatus {
    /// Can the angle be shown? Ambiguous and failed takes are never placed automatically.
    pub fn usable(self) -> bool {
        matches!(self, SyncStatus::Confident | SyncStatus::Manual | SyncStatus::Unsynced)
    }
}

/// One possible place for a take on the master, for the user (or an agent) to choose between.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct SyncCandidate {
    pub offset_ms: i64,
    /// Peak height relative to the best candidate (1.0 = the best).
    pub peak: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Angle {
    pub id: String,
    pub name: String,
    pub path: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
    /// Where this file's first frame sits on the shared timeline.
    pub offset_ms: i64,
    /// How sure the audio match was (0 = not synced, higher = surer; ~9+ is a clear match).
    pub sync_score: f32,
    /// The offset was set by hand, so re-syncing leaves it alone.
    pub sync_manual: bool,
    /// What this angle shows ("wide", "host close-up"): shown to Claude.
    #[serde(default)]
    pub note: String,
    /// Sync against the master (master projects only).
    #[serde(default)]
    pub sync_status: SyncStatus,
    /// Camera clock error against the master, parts per million (positive: the camera runs fast).
    #[serde(default)]
    pub drift_ppm: f64,
    /// Ranges of the master (ms) where this take's sound agrees with the song.
    #[serde(default)]
    pub coverage: Vec<(u64, u64)>,
    /// Other places this take could belong when the match is ambiguous, best first.
    #[serde(default)]
    pub candidates: Vec<SyncCandidate>,
}

impl Angle {
    /// Timeline range this file covers.
    pub fn span(&self) -> (u64, u64) {
        let s = self.offset_ms.max(0) as u64;
        (s, (self.offset_ms + self.duration_ms as i64).max(0) as u64)
    }
    pub fn covers(&self, t: u64) -> bool {
        let (s, e) = self.span();
        t >= s && t < e
    }
    /// Time inside the file for a timeline time.
    pub fn src_ms(&self, t: u64) -> u64 {
        (t as i64 - self.offset_ms).max(0) as u64
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub start_ms: u64,
    pub end_ms: u64,
    pub angle: usize,
}

impl Seg {
    pub fn len(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExportSettings {
    pub dir: String,
    /// "source", "2160", "1080" or "720" (height in pixels)
    pub size: String,
    /// "h264" or "hevc"
    pub codec: String,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self { dir: String::new(), size: "1080".into(), codec: "h264".into() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub created_ms: u64,
    /// The song. When set, it is the clock and the only sound of the edit (see the module docs).
    #[serde(default)]
    pub master: Option<Master>,
    pub angles: Vec<Angle>,
    /// Which angle's microphone is the sound of the edit (projects without a master).
    pub audio: usize,
    pub segs: Vec<Seg>,
    pub transcribed: bool,
    pub model: String,
    pub export: ExportSettings,
    /// Last Claude edit (`suggestions.json` rev) that was applied, so each is applied once.
    pub applied_rev: u32,
    /// Camera groups (music projects). When there are any, `segs` is the flattened picture of
    /// `top` resolved through each group's own cut; see [`crate::groups`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    /// The top cut between groups and loose cameras (empty without groups).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top: Vec<TopSeg>,
    /// Per-cut transition overrides, keyed by timeline ms of a cut in `segs` (music projects);
    /// see [`crate::transitions`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<Transition>,
    /// What every cut without an override does (None: a hard cut).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_transition: Option<TransitionStyle>,
    /// The song's tempo grid as the user set it (music projects). None: the detected bar lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<crate::beats::Tempo>,
    /// Music projects: the stretch of the song that is exported (start and end trim). The edit, the
    /// timeline and the master audio never move; export just starts and stops here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<Trim>,
}

/// An export in/out range on the timeline (= song time in a music project), ms.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trim {
    pub in_ms: u64,
    pub out_ms: u64,
}

/// The shortest export a trim may leave.
pub const MIN_TRIM_MS: u64 = 1000;

impl Trim {
    /// The range inside `[0, len)`, at least [`MIN_TRIM_MS`] long (or all of a shorter song).
    pub fn clamped(self, len: u64) -> Trim {
        let out_ms = self.out_ms.min(len);
        let in_ms = self.in_ms.min(out_ms.saturating_sub(MIN_TRIM_MS.min(len)));
        Trim { in_ms, out_ms: out_ms.max(in_ms + MIN_TRIM_MS.min(len)).min(len) }
    }

    /// True when it covers the whole of a timeline `len` long (no trim at all).
    pub fn is_whole(&self, len: u64) -> bool {
        self.in_ms == 0 && self.out_ms >= len
    }
}

/// The stretch of the output the preview plays (output ms): the trim when one is set, else all
/// of it. Scrubbing may go outside; play always starts inside and stops (or loops) at `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayRange {
    pub start: u64,
    pub end: u64,
}

impl PlayRange {
    /// Where play begins with the playhead at `at`: right there when it is inside the range and
    /// more than `end_slack` before its end, otherwise back at the start.
    pub fn play_from(&self, at: u64, end_slack: u64) -> u64 {
        if at < self.start || at + end_slack >= self.end {
            self.start
        } else {
            at
        }
    }

    /// Playback at `now` has reached the end (within `end_slack`).
    pub fn ended(&self, now: u64, end_slack: u64) -> bool {
        now + end_slack >= self.end
    }

    /// While playing, a playhead more than `slack` before the start is pulled back to it.
    pub fn before_start(&self, now: u64, slack: u64) -> bool {
        now + slack < self.start
    }
}

/// `PlanSeg::angle` of an audio piece that comes from the master track rather than a camera.
pub const MASTER: usize = usize::MAX;

/// One piece of the final video or audio: play `len_ms` of angle `angle` starting at `src_ms` in its
/// file, at `out_ms` in the output. `t_ms` is the same moment on the timeline. For audio pieces
/// `angle` may be [`MASTER`].
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct PlanSeg {
    pub out_ms: u64,
    pub t_ms: u64,
    pub src_ms: u64,
    pub len_ms: u64,
    pub angle: usize,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Plan {
    pub video: Vec<PlanSeg>,
    pub audio: Vec<PlanSeg>,
    pub out_len: u64,
    /// Transitions to draw, in output order (music projects; empty means every cut is hard).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<PlanTransition>,
}

impl Plan {
    /// Timeline time at an output time.
    pub fn out_to_t(&self, out: u64) -> u64 {
        for s in self.video.iter().rev() {
            if out >= s.out_ms {
                return s.t_ms + (out - s.out_ms).min(s.len_ms);
            }
        }
        self.video.first().map_or(0, |s| s.t_ms)
    }
    /// Output time at a timeline time. Inside a removed gap this is where playback resumes.
    pub fn t_to_out(&self, t: u64) -> u64 {
        for s in &self.video {
            if t < s.t_ms {
                return s.out_ms;
            }
            if t < s.t_ms + s.len_ms {
                return s.out_ms + (t - s.t_ms);
            }
        }
        self.out_len
    }
}

impl Project {
    /// Length of the timeline: the song when there is a master, else the end of the last angle.
    pub fn timeline_len(&self) -> u64 {
        match &self.master {
            Some(m) => m.duration_ms,
            None => self.angles.iter().map(|a| a.span().1).max().unwrap_or(0),
        }
    }

    pub fn has_master(&self) -> bool {
        self.master.is_some()
    }

    /// Angles that may be shown: everything without a master; with one, only takes whose sync is
    /// usable (ambiguous and failed takes wait for a decision).
    pub fn usable(&self, i: usize) -> bool {
        self.angles.get(i).map_or(false, |a| !self.has_master() || a.sync_status.usable())
    }

    pub fn out_len(&self) -> u64 {
        self.segs.iter().map(Seg::len).sum()
    }

    /// Everything some usable angle covers, as sorted, merged ranges (clipped to the song when
    /// there is a master).
    pub fn union_coverage(&self) -> Vec<(u64, u64)> {
        let end = if self.has_master() { self.timeline_len() } else { u64::MAX };
        let mut r: Vec<(u64, u64)> = (0..self.angles.len())
            .filter(|&i| self.usable(i))
            .map(|i| self.angles[i].span())
            .map(|(s, e)| (s.min(end), e.min(end)))
            .filter(|s| s.1 > s.0)
            .collect();
        r.sort();
        let mut out: Vec<(u64, u64)> = Vec::new();
        for (s, e) in r {
            match out.last_mut() {
                Some(l) if s <= l.1 => l.1 = l.1.max(e),
                _ => out.push((s, e)),
            }
        }
        out
    }

    /// Make the edit valid: sorted, non-overlapping, inside what the cameras recorded, no slivers,
    /// angle indices in range.
    pub fn normalize(&mut self) {
        let n = self.angles.len();
        if self.audio >= n {
            self.audio = 0;
        }
        if self.has_master() {
            return self.normalize_music();
        }
        let cover = self.union_coverage();
        let mut segs = std::mem::take(&mut self.segs);
        segs.retain(|s| s.angle < n);
        segs.sort_by_key(|s| (s.start_ms, s.end_ms));
        let mut out: Vec<Seg> = Vec::new();
        for s in segs {
            for &(cs, ce) in &cover {
                let (a, b) = (s.start_ms.max(cs), s.end_ms.min(ce));
                let a = out.last().map_or(a, |l| a.max(l.end_ms));
                if b > a && b - a >= MIN_SEG_MS {
                    out.push(Seg { start_ms: a, end_ms: b, angle: s.angle });
                }
            }
        }
        self.segs = out;
        self.prune_transitions();
    }

    /// One shot over the whole timeline on angle `angle`.
    /// Music projects: the edit is always exactly the song, start to end, with no gaps. A stretch no
    /// usable take covers stays in the edit and plays the song over black.
    fn normalize_music(&mut self) {
        let len = self.timeline_len();
        let n = self.angles.len();
        let mut segs = std::mem::take(&mut self.segs);
        segs.retain(|s| s.angle < n && s.start_ms < len && s.end_ms > s.start_ms);
        segs.sort_by_key(|s| (s.start_ms, s.end_ms));
        let mut out: Vec<Seg> = Vec::new();
        for s in segs {
            let a = out.last().map_or(0, |l| l.end_ms).max(s.start_ms.min(len));
            let b = s.end_ms.min(len);
            if b <= a {
                continue;
            }
            match out.last_mut() {
                // a gap before this shot goes to the shot before it
                Some(l) => l.end_ms = a,
                None => {}
            }
            let a = if out.is_empty() { 0 } else { a };
            out.push(Seg { start_ms: a, end_ms: b, angle: s.angle });
        }
        if out.is_empty() && len > 0 {
            let first = (0..n).find(|&i| self.usable(i)).unwrap_or(0);
            out.push(Seg { start_ms: 0, end_ms: len, angle: first });
        }
        if let Some(l) = out.last_mut() {
            l.end_ms = len;
        }
        // fold shots too short to see into their neighbour
        let mut i = 0;
        while out.len() > 1 && i < out.len() {
            if out[i].end_ms - out[i].start_ms < MIN_SEG_MS {
                if i > 0 {
                    out[i - 1].end_ms = out[i].end_ms;
                } else {
                    out[1].start_ms = out[0].start_ms;
                }
                out.remove(i);
            } else {
                i += 1;
            }
        }
        self.segs = out;
        self.merge_adjacent();
        self.normalize_groups();
        self.prune_transitions();
    }

    pub fn reset_edit(&mut self, angle: usize) {
        if self.has_master() {
            let len = self.timeline_len();
            self.segs = if len > 0 { vec![Seg { start_ms: 0, end_ms: len, angle }] } else { Vec::new() };
            return self.normalize();
        }
        self.segs = self.union_coverage().into_iter().map(|(s, e)| Seg { start_ms: s, end_ms: e, angle }).collect();
        self.normalize();
    }

    /// Shift every angle so the earliest one starts at 0. Returns how far the timeline moved
    /// (things stored in timeline time, like the transcript, must move by the same amount).
    pub fn rebase(&mut self) -> i64 {
        // with a master the song is the clock: takes may start before it (negative offsets)
        if self.has_master() {
            return 0;
        }
        let min = self.angles.iter().map(|a| a.offset_ms).min().unwrap_or(0);
        if min != 0 {
            for a in &mut self.angles {
                a.offset_ms -= min;
            }
            for s in &mut self.segs {
                s.start_ms = (s.start_ms as i64 - min).max(0) as u64;
                s.end_ms = (s.end_ms as i64 - min).max(0) as u64;
            }
        }
        -min
    }

    /// Index of the segment containing timeline time `t`.
    pub fn seg_at(&self, t: u64) -> Option<usize> {
        self.segs.iter().position(|s| t >= s.start_ms && t < s.end_ms)
    }

    /// Which angle is on screen at `t` (the one before it, when `t` is in a gap).
    pub fn angle_at(&self, t: u64) -> Option<usize> {
        self.seg_at(t).map(|i| self.segs[i].angle).or_else(|| self.segs.iter().rev().find(|s| s.end_ms <= t).map(|s| s.angle))
    }

    // ───────── editing

    /// Cut the shot containing `t` in two. Returns the index of the right half.
    pub fn split_at(&mut self, t: u64) -> Option<usize> {
        let i = self.seg_at(t)?;
        let s = self.segs[i];
        if t < s.start_ms + MIN_SEG_MS || t + MIN_SEG_MS > s.end_ms {
            return None;
        }
        self.segs[i].end_ms = t;
        self.segs.insert(i + 1, Seg { start_ms: t, end_ms: s.end_ms, angle: s.angle });
        Some(i + 1)
    }

    /// Show `angle` for `[a, b)`: splits at both ends and re-labels the shots inside. Gaps stay gaps.
    pub fn assign(&mut self, a: u64, b: u64, angle: usize) {
        // a take that is not placed on the song yet can never go on screen
        if b <= a || !self.usable(angle) {
            return;
        }
        self.split_at(a);
        self.split_at(b);
        for s in &mut self.segs {
            if s.start_ms >= a && s.end_ms <= b {
                s.angle = angle;
            }
        }
        self.merge_adjacent();
    }

    /// Music projects: remove a shot without removing time. Its stretch goes to the shot before it
    /// (or after it, for the first shot), so the cut disappears.
    pub fn heal(&mut self, i: usize) {
        if i >= self.segs.len() || self.segs.len() < 2 {
            return;
        }
        let j = if i == 0 { 1 } else { i - 1 };
        let touching = if j < i { self.segs[j].end_ms == self.segs[i].start_ms } else { self.segs[i].end_ms == self.segs[j].start_ms };
        if touching {
            self.segs[i].angle = self.segs[j].angle;
            self.merge_adjacent();
        }
    }

    /// Put every cut between two touching shots on a frame start, dropping shots that collapse.
    pub fn snap_to_frames(&mut self, fps: crate::timebase::Fps) {
        // every cut moves to `fps.snap` of itself: its transition goes with it
        for x in &mut self.transitions {
            x.at_ms = fps.snap(x.at_ms);
        }
        if self.grouped() {
            self.snap_groups(fps);
            return self.prune_transitions();
        }
        for i in 1..self.segs.len() {
            if self.segs[i - 1].end_ms == self.segs[i].start_ms {
                let t = fps.snap(self.segs[i].start_ms);
                self.segs[i - 1].end_ms = t;
                self.segs[i].start_ms = t;
            }
        }
        self.segs.retain(|s| s.end_ms > s.start_ms);
        self.merge_adjacent();
        self.prune_transitions();
    }

    /// Ripple-delete `[a, b)`: the footage is removed and everything after plays earlier.
    /// Never in a music project: the song is the clock, and a ripple would break sync.
    pub fn delete_range(&mut self, a: u64, b: u64) {
        if b <= a || self.has_master() {
            return;
        }
        self.split_at(a);
        self.split_at(b);
        self.segs.retain(|s| !(s.start_ms >= a && s.end_ms <= b));
        self.normalize();
    }

    /// Join neighbours that are contiguous and show the same angle.
    pub fn merge_adjacent(&mut self) {
        let mut out: Vec<Seg> = Vec::with_capacity(self.segs.len());
        for s in self.segs.drain(..) {
            match out.last_mut() {
                Some(l) if l.end_ms == s.start_ms && l.angle == s.angle => l.end_ms = s.end_ms,
                _ => out.push(s),
            }
        }
        self.segs = out;
    }

    /// Move the edge between shot `i` and `i + 1` (or, with no neighbour, shot `i`'s own end) to `t`.
    pub fn move_end(&mut self, i: usize, t: u64) {
        if i >= self.segs.len() {
            return;
        }
        let lo = self.segs[i].start_ms + MIN_SEG_MS;
        let next = self.segs.get(i + 1).copied();
        match next {
            Some(n) if n.start_ms == self.segs[i].end_ms => {
                let t = t.clamp(lo, n.end_ms.saturating_sub(MIN_SEG_MS));
                // a transition on this cut moves with it
                self.rekey_transition(self.segs[i].end_ms, t);
                self.segs[i].end_ms = t;
                self.segs[i + 1].start_ms = t;
            }
            _ => {
                let hi = next.map_or(self.timeline_len(), |n| n.start_ms);
                self.segs[i].end_ms = t.clamp(lo, hi.max(lo));
            }
        }
    }

    /// Move the start of shot `i` (the edge with the previous shot is moved together when contiguous).
    pub fn move_start(&mut self, i: usize, t: u64) {
        if i >= self.segs.len() {
            return;
        }
        if i > 0 && self.segs[i - 1].end_ms == self.segs[i].start_ms {
            self.move_end(i - 1, t);
        } else {
            let lo = if i > 0 { self.segs[i - 1].end_ms } else { 0 };
            let hi = self.segs[i].end_ms.saturating_sub(MIN_SEG_MS);
            self.segs[i].start_ms = t.clamp(lo, hi.max(lo));
        }
    }

    /// Replace the whole edit with "from this time on show this angle" switch points, minus any
    /// removed ranges. Coverage is respected by [`Project::normalize`].
    pub fn from_switches(&mut self, switches: &[(u64, usize)], removes: &[(u64, u64)]) {
        let mut sw: Vec<(u64, usize)> = switches.iter().copied().filter(|s| s.1 < self.angles.len()).collect();
        sw.sort_by_key(|s| s.0);
        let end = self.timeline_len();
        let mut segs = Vec::new();
        for (i, &(t, a)) in sw.iter().enumerate() {
            let e = sw.get(i + 1).map_or(end, |n| n.0);
            if e > t {
                segs.push(Seg { start_ms: t, end_ms: e, angle: a });
            }
        }
        // anything before the first switch shows the first switch's angle
        if let Some(&(t0, a0)) = sw.first() {
            if t0 > 0 {
                segs.insert(0, Seg { start_ms: 0, end_ms: t0, angle: a0 });
            }
        }
        self.segs = segs;
        for &(a, b) in removes {
            self.delete_range_inner(a, b);
        }
        self.normalize();
        self.merge_adjacent();
    }

    fn delete_range_inner(&mut self, a: u64, b: u64) {
        if b <= a {
            return;
        }
        let mut out = Vec::with_capacity(self.segs.len() + 1);
        for s in self.segs.drain(..) {
            if s.end_ms <= a || s.start_ms >= b {
                out.push(s);
                continue;
            }
            if s.start_ms < a {
                out.push(Seg { end_ms: a, ..s });
            }
            if s.end_ms > b {
                out.push(Seg { start_ms: b, ..s });
            }
        }
        self.segs = out;
    }

    /// Remove angle `i` and re-point shots that used it at `fallback`.
    pub fn remove_angle(&mut self, i: usize) {
        if i >= self.angles.len() || self.angles.len() < 2 {
            return;
        }
        let grouped = self.grouped();
        self.angles.remove(i);
        let fb = if i == 0 { 0 } else { i - 1 };
        if grouped {
            self.groups_remove_angle(i, fb);
        } else {
            for s in &mut self.segs {
                if s.angle == i {
                    s.angle = fb;
                } else if s.angle > i {
                    s.angle -= 1;
                }
            }
        }
        if self.audio == i {
            self.audio = 0;
        } else if self.audio > i {
            self.audio -= 1;
        }
        self.rebase();
        self.normalize();
        self.merge_adjacent();
    }

    // ───────── playback / export plan

    /// Pieces of `[s, e)` that angle `a` can actually show; time it doesn't cover is filled from
    /// whichever other angle does.
    fn cover(&self, a: usize, s: u64, e: u64) -> Vec<(u64, u64, usize)> {
        let mut out = Vec::new();
        let mut p = s;
        while p < e {
            if self.usable(a) && self.angles[a].covers(p) {
                let end = self.angles[a].span().1.min(e);
                out.push((p, end, a));
                p = end;
                continue;
            }
            // not covered by the chosen angle: borrow the angle that covers `p` the longest (or, if
            // the chosen angle starts later, only until it does)
            let own_start = self.angles[a].span().0;
            let limit = if own_start > p { own_start.min(e) } else { e };
            let best = (0..self.angles.len())
                .filter(|&b| b != a && self.usable(b) && self.angles[b].covers(p))
                .max_by_key(|&b| (self.angles[b].span().1, std::cmp::Reverse(b)));
            match best {
                Some(b) => {
                    let end = self.angles[b].span().1.min(limit);
                    out.push((p, end, b));
                    p = end;
                }
                // nobody has footage here: skip to where the chosen angle or any usable one starts
                None => {
                    let next = (0..self.angles.len())
                        .filter(|&b| self.usable(b))
                        .map(|b| self.angles[b].span().0)
                        .filter(|&st| st > p)
                        .min()
                        .unwrap_or(e);
                    p = next.min(limit).max(p + 1);
                }
            }
        }
        out
    }

    pub fn plan(&self) -> Plan {
        let mut plan = Plan::default();
        let mut out = 0u64;
        for s in &self.segs {
            if s.angle >= self.angles.len() || s.end_ms <= s.start_ms {
                continue;
            }
            for (a, b, ang) in self.cover(s.angle, s.start_ms, s.end_ms) {
                plan.video.push(PlanSeg { out_ms: out + (a - s.start_ms), t_ms: a, src_ms: self.angles[ang].src_ms(a), len_ms: b - a, angle: ang });
            }
            if self.has_master() {
                // the song plays straight through under every shot: timeline time is master time,
                // so it is one unbroken piece of audio (no edit points that could click)
                match plan.audio.last_mut() {
                    Some(a) if a.out_ms + a.len_ms == out && a.src_ms + a.len_ms == s.start_ms => a.len_ms += s.len(),
                    _ => plan.audio.push(PlanSeg { out_ms: out, t_ms: s.start_ms, src_ms: s.start_ms, len_ms: s.len(), angle: MASTER }),
                }
            } else if self.audio < self.angles.len() {
                for (a, b, ang) in self.cover(self.audio, s.start_ms, s.end_ms) {
                    if self.angles[ang].has_audio {
                        plan.audio.push(PlanSeg { out_ms: out + (a - s.start_ms), t_ms: a, src_ms: self.angles[ang].src_ms(a), len_ms: b - a, angle: ang });
                    }
                }
            }
            out += s.len();
        }
        plan.out_len = out;
        plan.transitions = self.plan_transitions(&plan.video, crate::timebase::project_fps(self));
        plan
    }

    /// The trim in force (music projects), clamped to the song; None when it covers everything.
    pub fn export_trim(&self) -> Option<Trim> {
        if !self.has_master() {
            return None;
        }
        let len = self.timeline_len();
        self.trim.map(|t| t.clamped(len)).filter(|t| !t.is_whole(len))
    }

    /// Set the trim; one covering the whole song is stored as none.
    pub fn set_trim(&mut self, trim: Option<Trim>) {
        let len = self.timeline_len();
        self.trim = trim.map(|t| t.clamped(len)).filter(|t| !t.is_whole(len));
    }

    /// What the preview plays of an output `out_len` long: the trim, else everything. Same output
    /// ms as export cuts at, so the preview starts and stops exactly where the export will.
    pub fn preview_range(&self, out_len: u64) -> PlayRange {
        match self.export_trim() {
            Some(t) if t.in_ms < out_len => PlayRange { start: t.in_ms, end: t.out_ms.min(out_len) },
            _ => PlayRange { start: 0, end: out_len },
        }
    }

    /// What export renders: [`Project::plan`] cut to the trim. Picture and song are cut at the
    /// same output ms, so sync is exactly the untrimmed plan's, shifted to start at 0.
    pub fn export_plan(&self) -> Plan {
        let plan = self.plan();
        match self.export_trim() {
            Some(t) => plan.trimmed(t.in_ms, t.out_ms),
            None => plan,
        }
    }
}

impl Plan {
    /// The part of the output in `[a, b)` (output ms), moved to start at 0. A transition that
    /// would cross either edge is dropped (that cut plays hard).
    pub fn trimmed(&self, a: u64, b: u64) -> Plan {
        let b = b.min(self.out_len);
        if b <= a {
            return Plan::default();
        }
        let cut = |v: &[PlanSeg]| -> Vec<PlanSeg> {
            v.iter()
                .filter_map(|s| {
                    let (s0, s1) = (s.out_ms.max(a), (s.out_ms + s.len_ms).min(b));
                    (s1 > s0).then(|| {
                        let skip = s0 - s.out_ms;
                        PlanSeg { out_ms: s0 - a, t_ms: s.t_ms + skip, src_ms: s.src_ms + skip, len_ms: s1 - s0, angle: s.angle }
                    })
                })
                .collect()
        };
        let transitions = self
            .transitions
            .iter()
            .filter(|x| x.out_ms >= a + x.before_ms && x.out_ms + x.after_ms <= b)
            .map(|x| PlanTransition { out_ms: x.out_ms - a, ..*x })
            .collect();
        Plan { video: cut(&self.video), audio: cut(&self.audio), out_len: b - a, transitions }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn angle(offset: i64, dur: u64) -> Angle {
        Angle { id: new_id("a"), name: "x".into(), duration_ms: dur, offset_ms: offset, has_audio: true, ..Default::default() }
    }
    fn proj() -> Project {
        let mut p = Project { angles: vec![angle(0, 60_000), angle(2_000, 60_000), angle(5_000, 40_000)], ..Default::default() };
        p.reset_edit(0);
        p
    }

    #[test]
    fn letters() {
        assert_eq!(letter(0), "A");
        assert_eq!(letter(25), "Z");
        assert_eq!(letter(26), "AA");
    }

    #[test]
    fn starts_as_one_shot_over_everything() {
        let p = proj();
        assert_eq!(p.segs, vec![Seg { start_ms: 0, end_ms: 62_000, angle: 0 }]);
        assert_eq!(p.timeline_len(), 62_000);
    }

    #[test]
    fn assign_splits_and_merges() {
        let mut p = proj();
        p.assign(10_000, 20_000, 1);
        assert_eq!(p.segs.len(), 3);
        assert_eq!(p.segs[1], Seg { start_ms: 10_000, end_ms: 20_000, angle: 1 });
        p.assign(10_000, 20_000, 0);
        assert_eq!(p.segs.len(), 1, "painting it back merges");
    }

    #[test]
    fn delete_ripples_in_the_plan() {
        let mut p = proj();
        p.delete_range(10_000, 20_000);
        assert_eq!(p.out_len(), 52_000);
        let plan = p.plan();
        assert_eq!(plan.out_len, 52_000);
        assert_eq!(plan.t_to_out(25_000), 15_000);
        assert_eq!(plan.out_to_t(15_000), 25_000);
        assert_eq!(plan.t_to_out(15_000), 10_000, "inside a gap resumes after it");
    }

    #[test]
    fn plan_borrows_another_angle_where_one_is_missing() {
        let mut p = proj();
        // angle 2 only exists from 5s to 45s; ask for it over 0..20s
        p.assign(0, 20_000, 2);
        let plan = p.plan();
        let first = plan.video[0];
        assert_ne!(first.angle, 2, "0-5s is not covered by angle 2");
        assert!(plan.video.iter().any(|s| s.angle == 2 && s.t_ms == 5_000));
        let total: u64 = plan.video.iter().map(|s| s.len_ms).sum();
        assert_eq!(total, plan.out_len);
        // video pieces tile the output with no holes
        let mut at = 0;
        for s in &plan.video {
            assert_eq!(s.out_ms, at);
            at += s.len_ms;
        }
        // source times account for each file's offset
        let b = plan.video.iter().find(|s| s.angle == 2).unwrap();
        assert_eq!(b.src_ms, 0);
    }

    #[test]
    fn boundaries_move_together() {
        let mut p = proj();
        p.assign(10_000, 20_000, 1);
        p.move_end(1, 25_000);
        assert_eq!(p.segs[1].end_ms, 25_000);
        assert_eq!(p.segs[2].start_ms, 25_000);
        p.move_start(1, 8_000);
        assert_eq!(p.segs[0].end_ms, 8_000);
        assert_eq!(p.segs[1].start_ms, 8_000);
    }

    #[test]
    fn switch_points_build_an_edit() {
        let mut p = proj();
        p.from_switches(&[(0, 0), (8_000, 1), (15_000, 0)], &[(40_000, 45_000)]);
        assert_eq!(p.segs.len(), 4);
        assert_eq!(p.segs[1], Seg { start_ms: 8_000, end_ms: 15_000, angle: 1 });
        assert_eq!(p.out_len(), 57_000);
    }

    #[test]
    fn removing_an_angle_repoints_shots() {
        let mut p = proj();
        p.assign(0, 5_000, 1);
        p.assign(5_000, 9_000, 2);
        p.remove_angle(1);
        assert_eq!(p.angles.len(), 2);
        assert!(p.segs.iter().all(|s| s.angle < 2));
        assert_eq!(p.angles[0].offset_ms, 0);
    }

    #[test]
    fn rebase_shifts_the_edit() {
        let mut p = proj();
        p.angles[0].offset_ms = 3_000;
        p.rebase();
        assert_eq!(p.angles.iter().map(|a| a.offset_ms).min(), Some(0));
    }

    // ───────── master track

    fn master_proj() -> Project {
        // a 4-minute song; take 0 starts 2 s before the song, take 1 covers 30 s..150 s, take 2 is
        // a chorus-only take that matched two choruses equally
        let mut a0 = angle(-2_000, 245_000);
        a0.sync_status = SyncStatus::Confident;
        let mut a1 = angle(30_000, 120_000);
        a1.sync_status = SyncStatus::Confident;
        let mut a2 = angle(60_000, 20_000);
        a2.sync_status = SyncStatus::Ambiguous;
        a2.candidates = vec![SyncCandidate { offset_ms: 60_000, peak: 1.0 }, SyncCandidate { offset_ms: 150_000, peak: 0.98 }];
        let mut p = Project {
            master: Some(Master { path: "/song.wav".into(), duration_ms: 240_000, sample_rate: 48_000, channels: 2 }),
            angles: vec![a0, a1, a2],
            ..Default::default()
        };
        p.reset_edit(0);
        p
    }

    #[test]
    fn master_is_the_clock() {
        let mut p = master_proj();
        assert_eq!(p.timeline_len(), 240_000, "the timeline is the song, not the longest take");
        assert_eq!(p.segs, vec![Seg { start_ms: 0, end_ms: 240_000, angle: 0 }], "a take running past the song is clipped to it");
        assert_eq!(p.rebase(), 0, "an early-starting take does not move the song");
        assert_eq!(p.angles[0].offset_ms, -2_000);
        assert_eq!(p.angles[0].src_ms(0), 2_000, "song start is 2 s into the take");
    }

    #[test]
    fn master_is_the_only_sound() {
        let mut p = master_proj();
        p.assign(40_000, 80_000, 1);
        let plan = p.plan();
        assert!(plan.audio.iter().all(|s| s.angle == MASTER), "no camera microphone in the mix");
        let mut at = 0;
        for s in &plan.audio {
            assert_eq!(s.out_ms, at, "audio tiles the output");
            assert_eq!(s.src_ms, s.t_ms, "master time is timeline time");
            at += s.len_ms;
        }
        assert_eq!(at, 240_000);
        assert_eq!(plan.out_len, 240_000);
        assert_eq!(plan.audio.len(), 1, "the song is one unbroken insert, whatever the cuts");
        let b = plan.video.iter().find(|v| v.angle == 1).unwrap();
        assert_eq!((b.t_ms, b.src_ms), (40_000, 10_000));
    }

    #[test]
    fn ambiguous_takes_are_never_shown() {
        let mut p = master_proj();
        assert!(!p.usable(2));
        p.assign(60_000, 80_000, 2);
        let plan = p.plan();
        assert!(plan.video.iter().all(|v| v.angle != 2), "an unresolved take is replaced by a synced one");
        let total: u64 = plan.video.iter().map(|v| v.len_ms).sum();
        assert_eq!(total, plan.out_len, "the borrowed angle fills the gap");
        // choosing a candidate makes it usable
        p.angles[2].offset_ms = p.angles[2].candidates[1].offset_ms;
        p.angles[2].sync_status = SyncStatus::Manual;
        p.assign(150_000, 170_000, 2);
        assert!(p.plan().video.iter().any(|v| v.angle == 2 && v.t_ms == 150_000 && v.src_ms == 0));
    }

    #[test]
    fn an_unplaced_take_cannot_be_put_on_screen() {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 10_000, ..Default::default() }), ..Default::default() };
        for st in [SyncStatus::Confident, SyncStatus::Ambiguous] {
            p.angles.push(Angle { duration_ms: 10_000, sync_status: st, has_audio: true, ..Default::default() });
        }
        p.reset_edit(0);
        p.assign(2_000, 4_000, 1);
        assert!(p.segs.iter().all(|s| s.angle == 0), "{:?}", p.segs);
    }

    #[test]
    fn music_projects_never_ripple() {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 10_000, ..Default::default() }), ..Default::default() };
        for _ in 0..2 {
            p.angles.push(Angle { duration_ms: 10_000, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        }
        p.reset_edit(0);
        p.assign(3_000, 5_000, 1);
        p.delete_range(3_000, 5_000);
        assert_eq!(p.out_len(), 10_000, "no time removed");
        let i = p.seg_at(4_000).unwrap();
        p.heal(i);
        assert_eq!(p.segs.len(), 1);
        assert_eq!((p.segs[0].angle, p.out_len()), (0, 10_000));
    }

    #[test]
    fn cuts_snap_to_frames() {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 10_000, ..Default::default() }), ..Default::default() };
        for _ in 0..2 {
            p.angles.push(Angle { duration_ms: 10_000, fps: 23.976, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        }
        p.reset_edit(0);
        p.assign(1_019, 1_030, 1); // shorter than a frame: collapses
        p.assign(2_010, 4_000, 1);
        p.snap_to_frames(crate::timebase::project_fps(&p));
        let cuts: Vec<u64> = p.segs.iter().skip(1).map(|s| s.start_ms).collect();
        let f = crate::timebase::Fps::nearest(23.976);
        assert!(cuts.iter().all(|&c| f.snap(c) == c), "{cuts:?}");
        assert_eq!(p.segs.first().unwrap().start_ms, 0);
        assert_eq!(p.segs.last().unwrap().end_ms, 10_000);
        assert_eq!(p.out_len(), 10_000);
    }

    #[test]
    fn the_edit_is_always_the_whole_song() {
        // takes cover 5–20 s and 30–50 s of a 60 s song
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 60_000, ..Default::default() }), ..Default::default() };
        p.angles.push(Angle { offset_ms: 5_000, duration_ms: 15_000, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        p.angles.push(Angle { offset_ms: 30_000, duration_ms: 20_000, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        p.reset_edit(0);
        assert_eq!((p.segs[0].start_ms, p.segs.last().unwrap().end_ms), (0, 60_000));
        assert!(p.segs.windows(2).all(|w| w[0].end_ms == w[1].start_ms), "no gaps: {:?}", p.segs);
        let plan = p.plan();
        assert_eq!(plan.out_len, 60_000);
        let sound: u64 = plan.audio.iter().map(|a| a.len_ms).sum();
        assert_eq!(sound, 60_000, "the whole song plays");
        assert!(plan.audio.iter().all(|a| a.out_ms == a.src_ms), "song time is output time");
        // picture only where a take has footage; the rest is black
        let pic: u64 = plan.video.iter().map(|v| v.len_ms).sum();
        assert_eq!(pic, 35_000);
        assert!(plan.video.iter().all(|v| v.out_ms == v.t_ms));
        // a stray shot outside the song or a gap in the edit is repaired
        p.segs = vec![Seg { start_ms: 2_000, end_ms: 10_000, angle: 1 }, Seg { start_ms: 12_000, end_ms: 70_000, angle: 0 }];
        p.normalize();
        assert_eq!(p.segs, vec![Seg { start_ms: 0, end_ms: 12_000, angle: 1 }, Seg { start_ms: 12_000, end_ms: 60_000, angle: 0 }]);
    }

    #[test]
    fn old_projects_still_load() {
        let json = r#"{"id":"p1","title":"t","created_ms":0,"angles":[{"id":"a","name":"A","path":"/a.mp4","duration_ms":1000,"width":1,"height":1,"fps":30.0,"has_audio":true,"offset_ms":0,"sync_score":12.0,"sync_manual":false}],"audio":0,"segs":[],"transcribed":false,"model":"","export":{"dir":"","size":"1080","codec":"h264"},"applied_rev":0}"#;
        let p: Project = serde_json::from_str(json).unwrap();
        assert!(p.master.is_none());
        assert_eq!(p.angles[0].sync_status, SyncStatus::Unsynced);
        assert!(p.usable(0));
    }
}

#[cfg(test)]
mod trim_tests {
    use super::*;

    fn song() -> Project {
        let a = Angle { duration_ms: 20_000, offset_ms: 0, fps: 25.0, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() };
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 20_000, ..Default::default() }), angles: vec![a.clone(), a], ..Default::default() };
        p.reset_edit(0);
        p.assign(10_000, 20_000, 1);
        p.set_default_transition(Some(TransitionStyle { kind: TransitionKind::Fade, dur_ms: 320 }));
        p
    }

    #[test]
    fn trim_cuts_export_and_keeps_sync() {
        let mut p = song();
        let whole = p.plan();
        assert_eq!(p.export_plan().out_len, 20_000, "no trim: everything");
        p.set_trim(Some(Trim { in_ms: 2_000, out_ms: 18_000 }));
        let e = p.export_plan();
        assert_eq!(e.out_len, 16_000);
        // the song and the picture start at the same moment of the song: sync unchanged
        assert_eq!((e.audio[0].out_ms, e.audio[0].src_ms), (0, 2_000));
        assert_eq!((e.video[0].out_ms, e.video[0].t_ms), (0, 2_000));
        assert_eq!(e.video[1].out_ms, 8_000, "the cut at 10 s lands 2 s earlier in the output");
        assert_eq!(e.transitions.len(), 1);
        assert_eq!(e.transitions[0].out_ms, whole.transitions[0].out_ms - 2_000);
        // the edit, the timeline and the preview plan never move
        assert_eq!(p.plan().out_len, 20_000);
        assert_eq!(p.segs, song().segs);
        // a trim across the transition drops it; the cut plays hard
        p.set_trim(Some(Trim { in_ms: 10_000 - 40, out_ms: 20_000 }));
        assert!(p.export_plan().transitions.is_empty());
    }

    #[test]
    fn preview_follows_the_trim() {
        let mut p = song();
        let len = p.plan().out_len;
        // no trim: the whole edit, as before
        let r = p.preview_range(len);
        assert_eq!(r, PlayRange { start: 0, end: 20_000 });
        assert_eq!(r.play_from(5_000, 80), 5_000);
        assert_eq!(r.play_from(19_950, 80), 0, "at the end, play restarts from 0");
        p.set_trim(Some(Trim { in_ms: 2_000, out_ms: 18_000 }));
        let r = p.preview_range(len);
        assert_eq!(r, PlayRange { start: 2_000, end: 18_000 });
        // play starts at the trim's in point from outside the range or at its end, else in place
        assert_eq!(r.play_from(0, 80), 2_000);
        assert_eq!(r.play_from(1_999, 80), 2_000);
        assert_eq!(r.play_from(2_000, 80), 2_000);
        assert_eq!(r.play_from(9_000, 80), 9_000);
        assert_eq!(r.play_from(17_950, 80), 2_000, "at the end trim: restart");
        assert_eq!(r.play_from(19_000, 80), 2_000, "scrubbed past the end: restart");
        // stop (or loop) at the out point, not at the song's end
        assert!(!r.ended(17_900, 40));
        assert!(r.ended(17_960, 40));
        assert!(r.ended(19_000, 40));
        // pulled back to the start only when clearly before it
        assert!(r.before_start(1_000, 100));
        assert!(!r.before_start(1_950, 100));
        assert!(!r.before_start(2_000, 100));
        // the same ms the export cuts at: preview and export start on the same frame of the song
        let e = p.export_plan();
        assert_eq!(r.end - r.start, e.out_len);
        assert_eq!(e.audio[0].src_ms, r.start);
        // a plan shorter than the trim clamps; talk projects never trim
        assert_eq!(p.preview_range(10_000), PlayRange { start: 2_000, end: 10_000 });
        assert_eq!(p.preview_range(1_000), PlayRange { start: 0, end: 1_000 });
        let talk = Project { trim: Some(Trim { in_ms: 1_000, out_ms: 2_000 }), ..Default::default() };
        assert_eq!(talk.preview_range(5_000), PlayRange { start: 0, end: 5_000 });
    }

    #[test]
    fn trim_is_clamped_stored_and_optional() {
        let mut p = song();
        p.set_trim(Some(Trim { in_ms: 0, out_ms: 99_000 }));
        assert_eq!(p.trim, None, "the whole song is no trim");
        p.set_trim(Some(Trim { in_ms: 19_800, out_ms: 19_900 }));
        let t = p.trim.unwrap();
        assert!(t.out_ms - t.in_ms >= MIN_TRIM_MS && t.out_ms <= 20_000, "{t:?}");
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap().trim, p.trim);
        p.set_trim(None);
        assert!(!serde_json::to_string(&p).unwrap().contains("trim"), "old projects write nothing new");
        // talk projects never trim
        let talk = Project { trim: Some(Trim { in_ms: 1_000, out_ms: 2_000 }), ..Default::default() };
        assert_eq!(talk.export_trim(), None);
    }
}
