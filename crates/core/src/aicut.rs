//! The AI cut pass: a language model plans a music video's whole cut, from what Stagehand knows
//! as text (tempo and bars, song sections, which takes cover which bars, notes on each take,
//! camera groups) and an optional direction from the user. No audio or footage is sent.
//!
//! The plan comes back as switches on bar numbers, for the main cut and for each camera group's
//! own cut. Stagehand checks every switch: a take that has no footage at that bar, or a name it
//! does not know, is replaced by the best take that does, so the edit always runs the whole song.

use serde_json::{json, Value};
use std::path::Path;

use crate::beats::Beats;
use crate::project::{letter, Level, Pick, Project};
use crate::sections::Section;

fn ts(ms: u64) -> String {
    format!("{}:{:02}.{}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 100)
}

/// The stretch of the song a choice can show: a take's footage, or any of a group's takes.
fn coverage(p: &Project, pick: Pick) -> Option<(u64, u64)> {
    match pick {
        Pick::Angle(a) => p.usable(a).then(|| p.angles[a].span()),
        Pick::Group(g) => {
            let u: Vec<(u64, u64)> = p.groups.get(g)?.members.iter().filter(|&&a| p.usable(a)).map(|&a| p.angles[a].span()).collect();
            Some((u.iter().map(|s| s.0).min()?, u.iter().map(|s| s.1).max()?))
        }
    }
}

/// Bars `first..=last` a stretch covers (1-based), as text.
fn bars_of(beats: &Beats, (a, b): (u64, u64)) -> String {
    let d = &beats.downbeats_ms;
    let first = d.partition_point(|&x| x < a) + 1;
    let last = d.partition_point(|&x| x < b);
    if first <= last {
        format!("bars {first}–{last}")
    } else {
        "less than a bar".into()
    }
}

fn take_line(p: &Project, beats: &Beats, a: usize) -> String {
    let x = &p.angles[a];
    let note = if x.note.is_empty() { String::new() } else { format!(" · note: {}", x.note) };
    format!("{} \"{}\": {}{note}", letter(a), x.name, bars_of(beats, x.span()))
}

/// The prompt: the song, its sections, the choices at each level, the rules and the direction.
pub fn prompt(p: &Project, beats: &Beats, sections: &[Section], direction: &str) -> String {
    let len = p.timeline_len();
    let n = beats.downbeats_ms.iter().filter(|&&d| d < len).count();
    let mut s = format!(
        "You are the editor of a multi-camera music video. The song is {} long at {:.0} BPM, {n} bars of 4/4. \
         Every camera take is already synced to the song. You decide which take is on screen for every bar of the song; \
         nothing is ever removed and the song always plays from start to end.\n\nBars (number start):\n",
        ts(len),
        beats.bpm
    );
    for (i, d) in beats.downbeats_ms.iter().filter(|&&d| d < len).enumerate() {
        s.push_str(&format!("{} {}{}", i + 1, ts(*d), if (i + 1) % 8 == 0 || i + 1 == n { "\n" } else { "  " }));
    }
    if sections.is_empty() {
        s.push_str("\nThe song's sections are not known; infer a sensible pace from the bars.\n");
    } else {
        s.push_str("\nSong sections:\n");
        for x in sections {
            let bars = bars_of(beats, (x.start_ms, x.end_ms));
            let energy = if x.energy.is_empty() { String::new() } else { format!(", {} energy", x.energy) };
            let notes = if x.notes.is_empty() { String::new() } else { format!(" · {}", x.notes) };
            s.push_str(&format!("{} ({}): {bars}{energy}{notes}\n", x.label, x.kind));
        }
    }
    let usable: Vec<usize> = (0..p.angles.len()).filter(|&a| p.usable(a)).collect();
    if p.grouped() {
        s.push_str("\nThe takes are in camera groups (usually one per band member). The main cut switches between groups and loose takes; \
                    each group also has its own cut between its takes, which keeps running while the group is off screen.\n\nMain cut choices:\n");
        for c in p.choices(Level::Song) {
            match c {
                Pick::Group(g) => {
                    let cov = coverage(p, c).map(|c| bars_of(beats, c)).unwrap_or_else(|| "no footage".into());
                    s.push_str(&format!("group \"{}\": {cov}\n", p.groups[g].name));
                }
                Pick::Angle(a) => s.push_str(&format!("take {}\n", take_line(p, beats, a))),
            }
        }
        for g in &p.groups {
            s.push_str(&format!("\nTakes in group \"{}\":\n", g.name));
            for &a in g.members.iter().filter(|&&a| p.usable(a)) {
                s.push_str(&format!("{}\n", take_line(p, beats, a)));
            }
        }
    } else {
        s.push_str("\nTakes:\n");
        for &a in &usable {
            s.push_str(&format!("{}\n", take_line(p, beats, a)));
        }
    }
    s.push_str(
        "\nRules:\n\
         - Switch only on bar numbers. The first switch is bar 1.\n\
         - Only pick a take (or group) that has footage for the whole stretch until the next switch.\n\
         - Start every song section on a switch. Pace by section: longer shots (4-8 bars) in intros, verses and quiet parts; \
         shorter shots (1-2 bars) in choruses, drops and high-energy parts; build up the pace into big moments.\n\
         - Do not pick the same choice twice in a row, and use every choice over the song.\n\
         - Use the takes' notes: wide shots to open sections and for big moments, close-ups for vocals and solos.\n",
    );
    if p.grouped() {
        s.push_str("- Give the main cut in `cuts` (pick = a group name or a loose take's letter) and every group's own cut in `groups` (take = a letter).\n");
    } else {
        s.push_str("- Give the cut in `cuts` (pick = a take's letter). Leave `groups` empty.\n");
    }
    let d = direction.trim();
    if !d.is_empty() {
        s.push_str(&format!("\nThe director's brief, which wins over the pacing rules above: {d}\n"));
    }
    s.push_str("\nIn `summary`, say in one or two sentences what the cut does.");
    s
}

/// The answer's shape (Gemini's response schema).
pub fn schema() -> Value {
    let cut = |field: &str| {
        json!({"type": "OBJECT", "properties": {
            "bar": {"type": "INTEGER"},
            field: {"type": "STRING"},
            "why": {"type": "STRING"}
        }, "required": ["bar", field]})
    };
    json!({"type": "OBJECT", "properties": {
        "summary": {"type": "STRING"},
        "cuts": {"type": "ARRAY", "items": cut("pick")},
        "groups": {"type": "ARRAY", "items": {"type": "OBJECT", "properties": {
            "group": {"type": "STRING"},
            "cuts": {"type": "ARRAY", "items": cut("take")}
        }, "required": ["group", "cuts"]}}
    }, "required": ["summary", "cuts"]})
}

/// A take by letter (A, B...), number or name; a group by name.
fn resolve(p: &Project, s: &str, groups_too: bool) -> Option<Pick> {
    let t = s.trim().trim_start_matches("take ").trim_start_matches("group ").trim_matches('"').trim();
    let lc = t.to_lowercase();
    if groups_too {
        if let Some(g) = p.groups.iter().position(|g| g.name.to_lowercase() == lc) {
            return Some(Pick::Group(g));
        }
    }
    if let Some(a) = (0..p.angles.len()).find(|&a| letter(a).eq_ignore_ascii_case(t)) {
        return Some(Pick::Angle(a));
    }
    (0..p.angles.len()).find(|&a| p.angles[a].name.to_lowercase() == lc).map(Pick::Angle)
}

/// Turn a list of `{bar, <field>}` into checked switch points over `choices`. Returns the switches
/// and how many picks had to be replaced.
fn checked(p: &Project, beats: &Beats, list: &[Value], field: &str, choices: &[Pick], groups_too: bool) -> (Vec<(u64, Pick)>, usize) {
    let len = p.timeline_len();
    let downs = &beats.downbeats_ms;
    let mut fixed = 0;
    let mut raw: Vec<(u64, Option<Pick>)> = Vec::new();
    for c in list {
        let Some(bar) = c["bar"].as_u64() else { continue };
        if bar as usize > downs.len().max(1) {
            fixed += 1;
            continue;
        }
        let t = if bar <= 1 || downs.is_empty() { 0 } else { downs[bar as usize - 1] };
        if t >= len {
            continue;
        }
        // a name that is not a choice here: drop the switch, the shot before carries on
        match c[field].as_str().and_then(|s| resolve(p, s, groups_too)).filter(|k| choices.contains(k)) {
            Some(k) => raw.push((t, Some(k))),
            None => fixed += 1,
        }
    }
    raw.sort_by_key(|r| r.0);
    // the last word on a bar wins
    let mut uniq: Vec<(u64, Option<Pick>)> = Vec::new();
    for r in raw {
        match uniq.last_mut() {
            Some(l) if l.0 == r.0 => *l = r,
            _ => uniq.push(r),
        }
    }
    if uniq.first().is_none_or(|r| r.0 != 0) {
        uniq.insert(0, (0, None));
    }
    let mut out: Vec<(u64, Pick)> = Vec::new();
    for k in 0..uniq.len() {
        let (a, b) = (uniq[k].0, uniq.get(k + 1).map_or(len, |n| n.0));
        let covered = |c: Pick| coverage(p, c).map_or(0, |(s, e)| e.min(b).saturating_sub(s.max(a)));
        let good = |c: Pick| covered(c) * 10 >= (b - a) * 9;
        let pick = match uniq[k].1 {
            Some(c) if good(c) => Some(c),
            asked => {
                if asked.is_some() {
                    fixed += 1;
                }
                let prev = out.last().map(|x| x.1);
                choices
                    .iter()
                    .enumerate()
                    .filter(|&(_, &c)| covered(c) > 0)
                    .max_by_key(|&(i, &c)| (covered(c) * 10 / (b - a).max(1), Some(c) != prev, std::cmp::Reverse(i)))
                    .map(|(_, &c)| c)
            }
        };
        if let Some(c) = pick {
            if out.last().map(|x| x.1) != Some(c) {
                out.push((a, c));
            }
        }
    }
    (out, fixed)
}

/// Apply a plan to the project: the main cut and each group's own cut. Returns a note for the user.
pub fn apply(p: &mut Project, beats: &Beats, answer: &Value) -> Result<String, String> {
    let empty = Vec::new();
    let cuts = answer["cuts"].as_array().unwrap_or(&empty);
    let kept = p.transitions.clone();
    let mut fixed = 0;
    if p.grouped() {
        // the groups' own cuts first, so the main cut flattens onto them
        for gv in answer["groups"].as_array().unwrap_or(&empty) {
            let name = gv["group"].as_str().unwrap_or("").trim().to_lowercase();
            let Some(g) = p.groups.iter().position(|g| g.name.to_lowercase() == name) else { continue };
            let members: Vec<Pick> = p.groups[g].members.iter().copied().filter(|&a| p.usable(a)).map(Pick::Angle).collect();
            let (sw, f) = checked(p, beats, gv["cuts"].as_array().unwrap_or(&empty), "take", &members, false);
            fixed += f;
            let sw: Vec<(u64, usize)> = sw.into_iter().filter_map(|(t, c)| if let Pick::Angle(a) = c { Some((t, a)) } else { None }).collect();
            p.inner_switches(g, &sw);
        }
        let choices = p.choices(Level::Song);
        let (sw, f) = checked(p, beats, cuts, "pick", &choices, true);
        fixed += f;
        if sw.is_empty() {
            return Err("The AI cut had no usable switches.".into());
        }
        p.top_switches(&sw);
    } else {
        let choices: Vec<Pick> = (0..p.angles.len()).filter(|&a| p.usable(a)).map(Pick::Angle).collect();
        let (sw, f) = checked(p, beats, cuts, "pick", &choices, false);
        fixed += f;
        let sw: Vec<(u64, usize)> = sw.into_iter().filter_map(|(t, c)| if let Pick::Angle(a) = c { Some((t, a)) } else { None }).collect();
        if sw.is_empty() {
            return Err("The AI cut had no usable switches.".into());
        }
        p.from_switches(&sw, &[]);
    }
    p.snap_to_frames(crate::timebase::project_fps(p));
    // transitions on cuts that survive at the same (snapped) time are kept
    p.keep_transitions_from(&kept);
    if p.segs.is_empty() {
        return Err("The AI cut left nothing on screen.".into());
    }
    let mut note = answer["summary"].as_str().unwrap_or("").trim().to_string();
    if note.is_empty() {
        note = "AI cut".into();
    }
    if fixed > 0 {
        note.push_str(&format!(" ({fixed} switch{} fixed or dropped: a take with no footage there, or an unknown name)", if fixed == 1 { "" } else { "es" }));
    }
    Ok(note)
}

/// Plan a cut with the user's Gemini key and apply it to a copy of the project. Returns the new
/// project and a note; the caller shows it as an undoable edit.
pub fn run(dir: &Path, p: &Project, direction: &str) -> Result<(Project, String), String> {
    if !p.has_master() {
        return Err("The AI cut is for music projects (a song plus takes).".into());
    }
    let beats = crate::master_project::load_beats(dir).ok_or("The song's beats are not analysed yet: sync first.")?;
    let sections = crate::sections::load(dir).map(|s| s.sections).unwrap_or_default();
    let cfg = crate::llm::config()?;
    let answer = crate::llm::ask_text(&cfg, &prompt(p, &beats, &sections, direction), &schema())?;
    let mut out = p.clone();
    let note = apply(&mut out, &beats, &answer)?;
    Ok((out, note))
}

/// Offer a new cut to the open app as a suggestion (it shows up as an undoable edit).
pub fn publish(dir: &Path, before: &Project, after: &Project, note: &str) -> Result<(), String> {
    let prev = crate::store::load_suggestion(dir);
    let rev = prev.rev.max(before.applied_rev) + 1;
    crate::store::save_suggestion(dir, &crate::store::Suggestion { rev, segs: after.segs.clone(), note: note.to_string(), groups: Some(after.groups.clone()), top: after.top.clone(), transitions: Some(after.transitions.clone()), default_transition: after.default_transition })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Angle, Group, Master, SyncStatus};

    /// A 40 s song, a bar every 2 s; takes A and B cover it all, C only from 20 s.
    fn song() -> (Project, Beats) {
        let mut p = Project { master: Some(Master { path: "s.wav".into(), duration_ms: 40_000, ..Default::default() }), ..Default::default() };
        for (name, off, dur) in [("Wide", 0, 40_000), ("Singer", 0, 40_000), ("Late", 20_000, 20_000)] {
            p.angles.push(Angle { name: name.into(), offset_ms: off, duration_ms: dur, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        }
        p.angles[0].note = "wide stage".into();
        let d: Vec<u64> = (0..20).map(|k| k * 2_000).collect();
        (p, Beats { bpm: 120.0, beats_ms: d.clone(), downbeats_ms: d, confidence: 0.9 })
    }

    #[test]
    fn the_prompt_has_what_the_editor_needs() {
        let (p, b) = song();
        let secs = [Section { label: "Drop 1".into(), kind: "drop".into(), start_ms: 0, end_ms: 40_000, start_bar: 1, energy: "high".into(), notes: "four on the floor".into() }];
        let t = prompt(&p, &b, &secs, "favour the singer");
        assert!(t.contains("120 BPM, 20 bars") && t.contains("11 0:20.0"), "{t}");
        assert!(t.contains("Drop 1 (drop): bars 1–20, high energy · four on the floor"), "{t}");
        assert!(t.contains("A \"Wide\": bars 1–20 · note: wide stage") && t.contains("C \"Late\": bars 11–20"), "{t}");
        assert!(t.contains("director's brief") && t.contains("favour the singer"));
        assert!(!prompt(&p, &b, &[], "").contains("brief"));
    }

    #[test]
    fn a_plan_is_checked_and_applied() {
        let (mut p, b) = song();
        let answer = json!({"summary": "Wide to open, then the singer.", "cuts": [
            {"bar": 1, "pick": "A"}, {"bar": 3, "pick": "C"}, {"bar": 5, "pick": "singer"}, {"bar": 11, "pick": "Late"}, {"bar": 15, "pick": "Z"}, {"bar": 99, "pick": "A"}
        ]});
        let note = apply(&mut p, &b, &answer).unwrap();
        let cuts: Vec<(u64, usize)> = p.segs.iter().map(|s| (s.start_ms, s.angle)).collect();
        // bar 3 asked for C, which has no footage there: B instead, and bar 5's B merges into it;
        // unknown Z and bar 99 are dropped, so C runs to the end
        assert_eq!(cuts, vec![(0, 0), (4_000, 1), (20_000, 2)], "{cuts:?}");
        assert_eq!(p.segs.last().unwrap().end_ms, 40_000, "the whole song");
        assert!(note.starts_with("Wide to open") && note.contains("3 switches fixed"), "{note}");
    }

    #[test]
    fn groups_get_their_own_cuts() {
        let (mut p, b) = song();
        p.angles.push(Angle { name: "Drums".into(), duration_ms: 40_000, sync_status: SyncStatus::Confident, has_audio: true, ..Default::default() });
        p.groups = vec![Group { id: "g1".into(), name: "Singer".into(), color: 0, members: vec![1, 2], segs: Vec::new() }];
        p.normalize();
        assert!(p.grouped());
        let answer = json!({"summary": "x", "cuts": [{"bar": 1, "pick": "A"}, {"bar": 5, "pick": "Singer"}, {"bar": 13, "pick": "D"}],
            "groups": [{"group": "singer", "cuts": [{"bar": 1, "take": "B"}, {"bar": 11, "take": "C"}, {"bar": 15, "take": "A"}]}]});
        apply(&mut p, &b, &answer).unwrap();
        let top: Vec<(u64, Pick)> = p.top.iter().map(|t| (t.start_ms, t.pick)).collect();
        assert_eq!(top, vec![(0, Pick::Angle(0)), (8_000, Pick::Group(0)), (24_000, Pick::Angle(3))], "{top:?}");
        let inner: Vec<(u64, usize)> = p.groups[0].segs.iter().map(|s| (s.start_ms, s.angle)).collect();
        // A is not in the group, so its switch is dropped and C carries on
        assert_eq!(inner, vec![(0, 1), (20_000, 2)], "{inner:?}");
        let flat: Vec<(u64, usize)> = p.segs.iter().map(|s| (s.start_ms, s.angle)).collect();
        assert_eq!(flat, vec![(0, 0), (8_000, 1), (20_000, 2), (24_000, 3)], "{flat:?}");
    }
}
