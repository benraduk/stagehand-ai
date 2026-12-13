//! Transitions between shots (music projects).
//!
//! A transition sits on a **cut**: a timeline time where the flat picture ([`Project::segs`])
//! changes from one angle to another. It is centred on the cut and overlaps the two shots, so the
//! cut time, the output length and the master audio never change: the outgoing take keeps playing
//! for half the duration after the cut while the incoming take starts half the duration before it.
//!
//! Overrides are keyed by timeline ms on the flat picture, so an inner cut of a camera group that
//! is on screen and a switch between groups are handled alike. [`Project::plan`] resolves them into
//! [`PlanTransition`]s with every clamp applied and every edge on a whole output frame; the
//! renderer only draws what the plan says.

use serde::{Deserialize, Serialize};

use crate::project::{PlanSeg, Project};
use crate::timebase::Fps;

/// The look of a transition. Names follow ffmpeg's `xfade` so another renderer can reuse them.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TransitionKind {
    /// A hard cut (what every cut was before transitions).
    #[default]
    Cut,
    /// Cross dissolve.
    Fade,
    /// Dip to black.
    Fadeblack,
    /// Dip to white.
    Fadewhite,
    /// The incoming shot wipes in from the right, moving left.
    Wipeleft,
    /// The incoming shot wipes in from the left, moving right.
    Wiperight,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 6] =
        [TransitionKind::Cut, TransitionKind::Fade, TransitionKind::Fadeblack, TransitionKind::Fadewhite, TransitionKind::Wipeleft, TransitionKind::Wiperight];

    /// The name used in files, the plan and MCP (`"fade"`, `"wipeleft"`, ...).
    pub fn name(self) -> &'static str {
        match self {
            TransitionKind::Cut => "cut",
            TransitionKind::Fade => "fade",
            TransitionKind::Fadeblack => "fadeblack",
            TransitionKind::Fadewhite => "fadewhite",
            TransitionKind::Wipeleft => "wipeleft",
            TransitionKind::Wiperight => "wiperight",
        }
    }

    pub fn parse(s: &str) -> Option<TransitionKind> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(s.trim()))
    }
}

/// Default length of a new transition, in output frames.
pub const DEFAULT_FRAMES: u64 = 8;
/// Length presets offered in the app, in output frames.
pub const PRESET_FRAMES: [u64; 4] = [4, 8, 12, 24];
/// Shortest transition that is drawn; anything shorter is a hard cut.
pub const MIN_FRAMES: u64 = 2;

/// A kind and a length: what a cut should do.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransitionStyle {
    pub kind: TransitionKind,
    /// Wanted length in ms; snapped to whole output frames when planned.
    #[serde(default)]
    pub dur_ms: u64,
}

impl TransitionStyle {
    pub fn is_cut(&self) -> bool {
        self.kind == TransitionKind::Cut || self.dur_ms == 0
    }
}

/// The transition on the cut at `at_ms` (timeline ms of the flat picture).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    pub at_ms: u64,
    pub kind: TransitionKind,
    #[serde(default)]
    pub dur_ms: u64,
}

impl Transition {
    pub fn style(&self) -> TransitionStyle {
        TransitionStyle { kind: self.kind, dur_ms: self.dur_ms }
    }
}

/// A transition as it will be drawn. Over `[out_ms - before_ms, out_ms + after_ms)` of the output
/// both `from` (the outgoing take, running on past the cut) and `to` (the incoming take, starting
/// early) are on screen. `before_ms` and `after_ms` are each half the effective length (equal in
/// frames) and both edges sit on output frame starts.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanTransition {
    pub out_ms: u64,
    pub t_ms: u64,
    pub kind: TransitionKind,
    pub before_ms: u64,
    pub after_ms: u64,
    /// Effective length in output frames (always even: half before the cut, half after).
    pub frames: u64,
    pub from: usize,
    pub to: usize,
}

impl Project {
    /// Every cut of the flat picture: a time where one shot ends and the next, showing a different
    /// angle, starts.
    pub fn cuts(&self) -> Vec<u64> {
        self.segs.windows(2).filter(|w| w[0].end_ms == w[1].start_ms && w[0].angle != w[1].angle).map(|w| w[1].start_ms).collect()
    }

    pub fn is_cut(&self, t: u64) -> bool {
        self.segs.windows(2).any(|w| w[1].start_ms == t && w[0].end_ms == t && w[0].angle != w[1].angle)
    }

    /// The override set on the cut at `t`, if any.
    pub fn transition_at(&self, t: u64) -> Option<Transition> {
        self.transitions.iter().copied().find(|x| x.at_ms == t)
    }

    /// What the cut at `t` does: its override, else the project default, else a hard cut.
    pub fn effective_transition(&self, t: u64) -> TransitionStyle {
        self.transition_at(t).map(|x| x.style()).or(self.default_transition).unwrap_or_default()
    }

    /// Set (or with `None` clear) the override on the cut at `t`. Returns false when there is no
    /// cut at `t`. A `cut` override is kept: it means "hard cut here even with a default".
    pub fn set_transition(&mut self, t: u64, style: Option<TransitionStyle>) -> bool {
        if !self.is_cut(t) {
            return false;
        }
        self.transitions.retain(|x| x.at_ms != t);
        if let Some(s) = style {
            self.transitions.push(Transition { at_ms: t, kind: s.kind, dur_ms: s.dur_ms });
            self.transitions.sort_by_key(|x| x.at_ms);
        }
        true
    }

    /// The project default (applies to every cut without an override). `None` or a cut clears it.
    pub fn set_default_transition(&mut self, style: Option<TransitionStyle>) {
        self.default_transition = style.filter(|s| !s.is_cut());
    }

    /// Drop overrides whose cut no longer exists (called from [`Project::normalize`]).
    pub fn prune_transitions(&mut self) {
        if self.transitions.is_empty() {
            return;
        }
        let cuts = self.cuts();
        self.transitions.retain(|x| cuts.binary_search(&x.at_ms).is_ok());
        self.transitions.sort_by_key(|x| x.at_ms);
        self.transitions.dedup_by_key(|x| x.at_ms);
    }

    /// A cut was dragged from `from` to `to`: its override goes with it (replacing any at `to`).
    pub(crate) fn rekey_transition(&mut self, from: u64, to: u64) {
        if from == to {
            return;
        }
        if let Some(i) = self.transitions.iter().position(|x| x.at_ms == from) {
            self.transitions.retain(|x| x.at_ms != to);
            let i = self.transitions.iter().position(|x| x.at_ms == from).unwrap_or(i);
            self.transitions[i].at_ms = to;
            self.transitions.sort_by_key(|x| x.at_ms);
        }
    }

    /// Keep only the overrides in `old` whose cut still exists at the same ms after a wholesale
    /// rewrite of the edit (set_edit, auto-cut, AI cut).
    pub fn keep_transitions_from(&mut self, old: &[Transition]) {
        self.transitions = old.to_vec();
        self.prune_transitions();
    }

    /// Resolve every cut's transition for `video` (the picture pieces of the plan). Pure: all
    /// clamping and frame snapping happens here.
    pub(crate) fn plan_transitions(&self, video: &[PlanSeg], fps: Fps) -> Vec<PlanTransition> {
        // music projects only: without a master the output is cut from takes with their own sound
        if !self.has_master() || (self.transitions.is_empty() && self.default_transition.is_none()) {
            return Vec::new();
        }
        let len = self.timeline_len();
        // (index of the piece before the cut, wanted half length in frames)
        let mut want: Vec<(usize, u64, u64, TransitionKind)> = Vec::new();
        for t in self.cuts() {
            let style = self.effective_transition(t);
            if style.is_cut() {
                continue;
            }
            // the pieces that meet at the cut; none on one side means black there
            let Some(i) = video.iter().position(|v| v.t_ms + v.len_ms == t) else { continue };
            let Some(next) = video.get(i + 1) else { continue };
            let prev = video[i];
            if next.t_ms != t || prev.out_ms + prev.len_ms != next.out_ms || prev.angle == next.angle {
                continue;
            }
            let (a, b) = (&self.angles[prev.angle], &self.angles[next.angle]);
            if !self.usable(prev.angle) || !self.usable(next.angle) {
                continue;
            }
            // footage the outgoing take has after the cut and the incoming one before it
            // ... and never past the shot on either side, so a transition only ever overlaps the
            // two shots that meet at its cut
            let after_avail = a.span().1.min(len).saturating_sub(t).min(next.len_ms);
            let before_avail = t.saturating_sub(b.span().0).min(prev.len_ms);
            let k = fps.nearest_frame(t);
            let mut h = fps.nearest_frame(style.dur_ms) / 2;
            while h > 0 && (edge_before(fps, t, k, h) > before_avail || edge_after(fps, t, k, h) > after_avail) {
                h -= 1;
            }
            want.push((i, t, h, style.kind));
        }
        // neighbours on one shot never overlap: the incoming half of one plus the outgoing half
        // of the next fit in the piece between them
        for j in 1..want.len() {
            let (pi, _, _, _) = want[j - 1];
            let (ni, t1, _, _) = want[j];
            if ni != pi + 1 {
                continue;
            }
            let piece = video[ni];
            let t0 = want[j - 1].1;
            loop {
                let (h0, h1) = (want[j - 1].2, want[j].2);
                let used = edge_after(fps, t0, fps.nearest_frame(t0), h0) + edge_before(fps, t1, fps.nearest_frame(t1), h1);
                if used <= piece.len_ms || (h0 == 0 && h1 == 0) {
                    break;
                }
                if h0 >= h1 {
                    want[j - 1].2 -= 1;
                } else {
                    want[j].2 -= 1;
                }
            }
        }
        want.into_iter()
            .filter(|&(_, _, h, _)| 2 * h >= MIN_FRAMES)
            .map(|(i, t, h, kind)| {
                let k = fps.nearest_frame(t);
                let (prev, next) = (video[i], video[i + 1]);
                PlanTransition {
                    out_ms: next.out_ms,
                    t_ms: t,
                    kind,
                    before_ms: edge_before(fps, t, k, h),
                    after_ms: edge_after(fps, t, k, h),
                    frames: 2 * h,
                    from: prev.angle,
                    to: next.angle,
                }
            })
            .collect()
    }
}

/// ms from the frame `h` frames before the cut's frame `k` up to the cut `t`.
fn edge_before(fps: Fps, t: u64, k: u64, h: u64) -> u64 {
    if h == 0 {
        return 0;
    }
    t.saturating_sub(fps.frame_start_ms(k.saturating_sub(h)).floor() as u64)
}

/// ms from the cut `t` to the start of the frame `h` frames after the cut's frame `k`.
fn edge_after(fps: Fps, t: u64, k: u64, h: u64) -> u64 {
    if h == 0 {
        return 0;
    }
    (fps.frame_start_ms(k + h).floor() as u64).saturating_sub(t)
}

/// One line per cut that is not a hard cut, as it will be drawn: `0:10.0  fade  8 frames`, plus
/// overrides that fall back to a hard cut and the project default. Empty when every cut is hard.
pub fn summary(p: &Project) -> Vec<String> {
    let fps = crate::timebase::project_fps(p);
    let ts = |ms: u64| format!("{}:{:02}.{}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 100);
    let frames = |ms: u64| fps.nearest_frame(ms);
    let mut out = Vec::new();
    if let Some(d) = p.default_transition {
        out.push(format!("default  {}  {} frames", d.kind.name(), frames(d.dur_ms)));
    }
    let plan = p.plan();
    for t in p.cuts() {
        let style = p.effective_transition(t);
        match plan.transitions.iter().find(|x| x.t_ms == t) {
            Some(x) => {
                let own = if p.transition_at(t).is_some() { "  (own)" } else { "" };
                out.push(format!("{}  {}  {} frames{own}", ts(t), x.kind.name(), x.frames))
            }
            None if !style.is_cut() => out.push(format!("{}  cut (wanted {}: not enough footage either side)", ts(t), style.kind.name())),
            None => {}
        }
    }
    if !p.has_master() && !out.is_empty() {
        out.push("(transitions are drawn in music projects only)".into());
    }
    out
}

/// Wanted length in ms for `frames` output frames.
pub fn frames_to_ms(fps: Fps, frames: u64) -> u64 {
    fps.frame_start_ms(frames).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Angle, Master, Pick, Seg, SyncStatus};

    const F25: Fps = Fps { num: 25, den: 1 };

    fn take(offset: i64, dur: u64) -> Angle {
        Angle { duration_ms: dur, offset_ms: offset, fps: 25.0, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() }
    }

    #[test]
    fn per_cut_override_beats_the_default_persists_and_clears() {
        let mut p = song();
        p.assign(15_000, 20_000, 0); // a second cut at 15 s
        assert_eq!(p.cuts(), vec![10_000, 15_000]);
        let fade = TransitionStyle { kind: TransitionKind::Fade, dur_ms: 320 };
        let wipe = TransitionStyle { kind: TransitionKind::Wipeleft, dur_ms: 480 };
        p.set_default_transition(Some(fade));
        assert!(p.set_transition(15_000, Some(wipe)));
        // changing the default never touches the cut's own transition
        p.set_default_transition(Some(TransitionStyle { kind: TransitionKind::Fadeblack, dur_ms: 160 }));
        assert_eq!(p.effective_transition(15_000), wipe);
        assert_eq!(p.effective_transition(10_000).kind, TransitionKind::Fadeblack);
        let plan = p.plan();
        let kinds: Vec<_> = plan.transitions.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, vec![TransitionKind::Fadeblack, TransitionKind::Wipeleft], "each cut draws its own");
        // saved and loaded with the project
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.transitions, p.transitions);
        assert_eq!(back.default_transition, p.default_transition);
        // clearing goes back to the default, also when there is no default at all
        assert!(p.set_transition(15_000, None));
        assert_eq!(p.effective_transition(15_000).kind, TransitionKind::Fadeblack);
        p.set_default_transition(None);
        assert!(p.set_transition(15_000, Some(wipe)));
        assert!(p.set_transition(15_000, None));
        assert!(p.effective_transition(15_000).is_cut());
        assert!(p.transitions.is_empty());
    }

    /// A 20 s song at 25 fps (40 ms frames), two takes covering all of it, a cut at 10 s.
    fn song() -> Project {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 20_000, ..Default::default() }), ..Default::default() };
        p.angles = vec![take(0, 20_000), take(0, 20_000)];
        p.reset_edit(0);
        p.assign(10_000, 20_000, 1);
        p
    }

    fn style(kind: TransitionKind, frames: u64) -> Option<TransitionStyle> {
        Some(TransitionStyle { kind, dur_ms: frames_to_ms(F25, frames) })
    }

    #[test]
    fn kinds_use_xfade_names() {
        for k in TransitionKind::ALL {
            assert_eq!(TransitionKind::parse(k.name()), Some(k));
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{}\"", k.name()));
        }
        assert_eq!(TransitionKind::parse("whip"), None);
    }

    #[test]
    fn centred_on_the_cut() {
        let mut p = song();
        assert_eq!(p.cuts(), vec![10_000]);
        assert!(p.set_transition(10_000, style(TransitionKind::Fade, 8)));
        let plan = p.plan();
        assert_eq!(plan.transitions.len(), 1);
        let x = plan.transitions[0];
        assert_eq!((x.t_ms, x.out_ms, x.kind, x.from, x.to), (10_000, 10_000, TransitionKind::Fade, 0, 1));
        assert_eq!((x.before_ms, x.after_ms, x.frames), (160, 160, 8));
        assert!(!p.set_transition(5_000, style(TransitionKind::Fade, 8)), "no cut at 5 s");
    }

    #[test]
    fn transitions_never_change_the_timing() {
        let plain = song();
        let mut p = song();
        p.set_transition(10_000, style(TransitionKind::Fadeblack, 24));
        let (a, b) = (plain.plan(), p.plan());
        assert_eq!(a.out_len, b.out_len);
        assert_eq!(a.video, b.video, "out_ms, src_ms and len_ms are untouched");
        assert_eq!(a.audio, b.audio, "the master plays straight through");
        assert_eq!(b.audio.len(), 1);
        assert_eq!(b.transitions.len(), 1);
        // the plan sent to the renderer only gains a field when there is a transition
        let j = serde_json::to_value(&a).unwrap();
        assert!(j.get("transitions").is_none());
    }

    #[test]
    fn halves_shrink_together_to_fit_the_footage() {
        // outgoing take ends 60 ms after the cut: 1 frame of handle after, so 1 frame each side
        let mut p = song();
        p.angles[0].duration_ms = 10_060;
        p.normalize();
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        let x = p.plan().transitions[0];
        assert_eq!((x.before_ms, x.after_ms, x.frames), (40, 40, 2));

        // incoming take starts 100 ms before the cut: 2 frames each side
        let mut p = song();
        p.angles[1].offset_ms = 9_900;
        p.angles[1].duration_ms = 10_100;
        p.normalize();
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        let x = p.plan().transitions[0];
        assert_eq!((x.before_ms, x.after_ms, x.frames), (80, 80, 4));

        // both short: the tighter one wins
        let mut p = song();
        p.angles[0].duration_ms = 10_130;
        p.angles[1].offset_ms = 9_900;
        p.angles[1].duration_ms = 10_100;
        p.normalize();
        p.set_transition(10_000, style(TransitionKind::Wipeleft, 24));
        let x = p.plan().transitions[0];
        assert_eq!((x.before_ms, x.after_ms), (80, 80));
    }

    #[test]
    fn no_footage_on_one_side_is_a_hard_cut() {
        // the incoming take starts exactly at the cut: nothing to dissolve from
        let mut p = song();
        p.angles[1].offset_ms = 10_000;
        p.angles[1].duration_ms = 10_000;
        p.normalize();
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        assert!(p.plan().transitions.is_empty());

        // under 2 frames of handle is a hard cut too
        let mut p = song();
        p.angles[0].duration_ms = 10_030;
        p.normalize();
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        assert!(p.plan().transitions.is_empty());

        // black gap: nobody covers 8–10 s, so there is no picture before the cut
        let mut p = Project { master: Some(Master { path: "s.wav".into(), duration_ms: 20_000, ..Default::default() }), ..Default::default() };
        p.angles = vec![take(0, 8_000), take(10_000, 10_000)];
        p.reset_edit(0);
        p.assign(10_000, 20_000, 1);
        assert_eq!(p.cuts(), vec![10_000]);
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        assert!(p.plan().transitions.is_empty());
    }

    #[test]
    fn neighbours_on_one_shot_never_overlap() {
        // a 200 ms shot (5 frames) between two 24-frame dissolves
        let mut p = song();
        p.assign(10_000, 10_200, 0);
        p.assign(9_000, 10_000, 1);
        p.assign(10_200, 20_000, 1);
        // shots: 0 | 1 (9.0–10.0) | 0 (10.0–10.2) | 1
        assert_eq!(p.cuts(), vec![9_000, 10_000, 10_200]);
        p.set_default_transition(style(TransitionKind::Fade, 24));
        let plan = p.plan();
        let x: Vec<&PlanTransition> = plan.transitions.iter().collect();
        assert!(x.windows(2).all(|w| w[0].out_ms + w[0].after_ms <= w[1].out_ms - w[1].before_ms), "{x:?}");
        let mid: Vec<_> = x.iter().filter(|t| t.t_ms >= 10_000).collect();
        assert!(mid.iter().map(|t| if t.t_ms == 10_000 { t.after_ms } else { t.before_ms }).sum::<u64>() <= 200);
        // the 1 s shot before keeps a long-ish dissolve where it can
        assert_eq!(x[0].t_ms, 9_000);
        assert_eq!(x[0].frames, 24);
    }

    #[test]
    fn a_transition_stays_inside_its_two_shots() {
        // a 120 ms shot (3 frames) with a hard cut before it and a 24-frame dissolve after it
        let mut p = song();
        p.angles.push(take(0, 20_000));
        p.assign(9_880, 10_000, 2);
        assert_eq!(p.cuts(), vec![9_880, 10_000]);
        p.set_transition(10_000, style(TransitionKind::Fade, 24));
        let x = p.plan().transitions[0];
        assert_eq!((x.before_ms, x.after_ms, x.frames), (120, 120, 6), "the whole 3-frame shot, no further");
    }

    #[test]
    fn edges_land_on_frames() {
        let mut p = song();
        for a in &mut p.angles {
            a.fps = 23.976;
        }
        let f = Fps::nearest(23.976);
        p.snap_to_frames(f);
        let cut = p.cuts()[0];
        p.set_transition(cut, Some(TransitionStyle { kind: TransitionKind::Fade, dur_ms: 300 }));
        let x = p.plan().transitions[0];
        // 300 ms at 23.976 is 7.19 frames: 7, rounded down to an even count
        assert_eq!(x.frames, 6);
        let k = f.nearest_frame(cut);
        assert_eq!(cut - x.before_ms, f.frame_start_ms(k - 3).floor() as u64);
        assert_eq!(cut + x.after_ms, f.frame_start_ms(k + 3).floor() as u64);
        assert_eq!(f.snap(cut - x.before_ms), cut - x.before_ms);
        assert_eq!(f.snap(cut + x.after_ms), cut + x.after_ms);
    }

    #[test]
    fn default_and_overrides() {
        let mut p = song();
        p.assign(5_000, 10_000, 1);
        p.assign(5_000, 7_000, 0);
        p.assign(7_000, 10_000, 1);
        // shots: 0 (0–7) | 1 (7–20): add another cut at 15
        p.assign(15_000, 20_000, 0);
        assert_eq!(p.cuts(), vec![7_000, 15_000]);
        p.set_default_transition(style(TransitionKind::Fade, 8));
        p.set_transition(15_000, Some(TransitionStyle { kind: TransitionKind::Cut, dur_ms: 0 }));
        let kinds: Vec<(u64, TransitionKind)> = p.plan().transitions.iter().map(|t| (t.t_ms, t.kind)).collect();
        assert_eq!(kinds, vec![(7_000, TransitionKind::Fade)], "an explicit cut beats the default");
        p.set_default_transition(None);
        assert!(p.plan().transitions.is_empty());
    }

    #[test]
    fn without_a_master_cuts_stay_hard() {
        let mut p = Project { angles: vec![take(0, 20_000), take(0, 20_000)], ..Default::default() };
        p.reset_edit(0);
        p.assign(10_000, 20_000, 1);
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        assert!(p.plan().transitions.is_empty());
    }

    #[test]
    fn overrides_follow_their_cut_and_vanish_with_it() {
        let mut p = song();
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        // drag the cut
        let i = p.seg_at(9_000).unwrap();
        p.move_end(i, 12_000);
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![12_000]);
        p.move_start(1, 11_000);
        assert_eq!(p.transitions[0].at_ms, 11_000);
        assert_eq!(p.plan().transitions[0].t_ms, 11_000);
        // painting over the cut removes it, and its override
        p.assign(0, 20_000, 0);
        p.normalize();
        assert!(p.transitions.is_empty());
        // a wholesale rewrite keeps an override only where its cut survives
        let mut p = song();
        p.assign(15_000, 20_000, 0);
        p.set_transition(10_000, style(TransitionKind::Fade, 8));
        p.set_transition(15_000, style(TransitionKind::Wiperight, 8));
        let old = p.transitions.clone();
        p.from_switches(&[(0, 0), (10_000, 1)], &[]);
        p.keep_transitions_from(&old);
        assert_eq!(p.transitions.iter().map(|x| (x.at_ms, x.kind)).collect::<Vec<_>>(), vec![(10_000, TransitionKind::Fade)]);
    }

    #[test]
    fn snapping_cuts_to_frames_carries_their_transition() {
        // the app snaps every cut to a frame after each edit
        let mut p = song();
        p.segs = vec![Seg { start_ms: 0, end_ms: 10_010, angle: 0 }, Seg { start_ms: 10_010, end_ms: 20_000, angle: 1 }];
        assert_eq!(p.cuts(), vec![10_010]);
        p.set_transition(10_010, style(TransitionKind::Fade, 8));
        p.snap_to_frames(F25);
        assert_eq!(p.cuts(), vec![10_000]);
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![10_000]);
        // grouped projects too
        let mut p = band();
        p.inner_switches(0, &[(0, 0), (25_010, 1)]);
        p.assign_top(20_000, 30_000, Pick::Group(0));
        p.set_transition(25_010, style(TransitionKind::Fade, 8));
        p.snap_to_frames(F25);
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![25_000]);
    }

    #[test]
    fn a_recut_keeps_transitions_on_cuts_that_survive() {
        // bar lines every 2 s from 0.5 s: not on 25 fps frames, so the cuts get snapped
        let mut p = song();
        let beats: Vec<u64> = (0..39).map(|i| 500 + i * 500).collect();
        let b = crate::beats::Beats { bpm: 120.0, downbeats_ms: beats.iter().copied().step_by(4).collect(), beats_ms: beats, confidence: 0.9 };
        assert!(p.bar_cut(crate::groups::Level::Song, &b, 1, &[]));
        let cuts = p.cuts();
        assert!(cuts.len() > 2);
        p.set_transition(cuts[1], style(TransitionKind::Fade, 8));
        p.set_default_transition(style(TransitionKind::Fadeblack, 4));
        assert!(p.bar_cut(crate::groups::Level::Song, &b, 1, &[]));
        assert_eq!(p.cuts(), cuts, "same cut again");
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![cuts[1]]);
        assert!(p.default_transition.is_some(), "auto-cut keeps the project default");
    }

    #[test]
    fn suggestions_carry_transitions() {
        let old = r#"{"rev":3,"segs":[{"start_ms":0,"end_ms":1000,"angle":0}],"note":"x"}"#;
        let s: crate::store::Suggestion = serde_json::from_str(old).unwrap();
        assert!(s.transitions.is_none(), "an older writer leaves the project's transitions alone");
        let s = crate::store::Suggestion { rev: 4, transitions: Some(vec![Transition { at_ms: 500, kind: TransitionKind::Fade, dur_ms: 320 }]), ..Default::default() };
        let back: crate::store::Suggestion = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.transitions, s.transitions);
    }

    fn band() -> Project {
        let mut p = Project { master: Some(Master { path: "song.wav".into(), duration_ms: 60_000, ..Default::default() }), ..Default::default() };
        for _ in 0..3 {
            p.angles.push(take(0, 60_000));
        }
        p.reset_edit(2);
        p.set_groups(vec![("Jez".into(), vec![0, 1])]);
        p
    }

    #[test]
    fn both_group_levels() {
        let mut p = band();
        // Jez's own cut: cam 0 until 25 s, then cam 1; the top cut shows Jez 20–30 s
        p.inner_switches(0, &[(0, 0), (25_000, 1)]);
        p.assign_top(20_000, 30_000, Pick::Group(0));
        assert_eq!(p.cuts(), vec![20_000, 25_000, 30_000]);
        assert!(p.set_transition(20_000, style(TransitionKind::Fadewhite, 8)), "a switch between groups");
        assert!(p.set_transition(25_000, style(TransitionKind::Fade, 8)), "an inner cut on screen");
        let plan = p.plan();
        let got: Vec<(u64, usize, usize)> = plan.transitions.iter().map(|t| (t.t_ms, t.from, t.to)).collect();
        assert_eq!(got, vec![(20_000, 2, 0), (25_000, 0, 1)]);
        // dragging the inner cut carries its override
        let i = p.shot_at(crate::groups::Level::Group(0), 10_000).unwrap();
        p.move_cut(crate::groups::Level::Group(0), i, 27_000);
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![20_000, 27_000]);
        // dragging the top cut too
        let i = p.shot_at(crate::groups::Level::Song, 10_000).unwrap();
        p.move_cut(crate::groups::Level::Song, i, 18_000);
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![18_000, 27_000]);
        // the inner cut moved off screen: its override goes
        p.inner_switches(0, &[(0, 0), (40_000, 1)]);
        p.normalize();
        assert_eq!(p.transitions.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![18_000]);
    }

    #[test]
    fn files_without_transitions_are_unchanged() {
        let json = r#"{"id":"p1","title":"t","created_ms":0,"master":{"path":"/s.wav","duration_ms":1000},"angles":[],"audio":0,"segs":[{"start_ms":0,"end_ms":1000,"angle":0}],"transcribed":false,"model":"","export":{"dir":"","size":"1080","codec":"h264"},"applied_rev":0}"#;
        let p: Project = serde_json::from_str(json).unwrap();
        assert!(p.transitions.is_empty() && p.default_transition.is_none());
        let out = serde_json::to_string(&p).unwrap();
        assert!(!out.contains("transition"), "{out}");
    }

    #[test]
    fn transitions_round_trip() {
        let mut p = song();
        p.set_transition(10_000, style(TransitionKind::Wipeleft, 12));
        p.set_default_transition(style(TransitionKind::Fade, 8));
        let s = serde_json::to_string(&p).unwrap();
        assert!(s.contains(r#""transitions":[{"at_ms":10000,"kind":"wipeleft","dur_ms":480}]"#), "{s}");
        assert!(s.contains(r#""default_transition":{"kind":"fade","dur_ms":320}"#), "{s}");
        let q: Project = serde_json::from_str(&s).unwrap();
        assert_eq!(q.transitions, p.transitions);
        assert_eq!(q.default_transition, p.default_transition);
        assert_eq!(q.plan().transitions, p.plan().transitions);
    }
}
