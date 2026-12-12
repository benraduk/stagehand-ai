//! `stagehand-cli`: the Phase 1 workflow without the app.
//!
//! ```text
//! stagehand-cli import --master song.wav [--out DIR] [--no-sync] take1.mov take2.mov ...
//! stagehand-cli sync     [PROJECT] [--json]
//! stagehand-cli info     [PROJECT] [--json]
//! stagehand-cli set-sync [PROJECT] --take B (--offset MS | --candidate N) [--json]
//! ```
//! PROJECT is a project folder, id or title; left out, the most recent project is used.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stagehand_core::master_project::{self, SyncReport, TakeReport};
use stagehand_core::probe;
use stagehand_core::project::{letter, Project, SyncStatus};
use stagehand_core::store;

const USAGE: &str = "\
Usage:
  stagehand-cli import --master SONG [--out DIR] [--no-sync] [--json] TAKE...
  stagehand-cli sync     [PROJECT] [--json]
  stagehand-cli info     [PROJECT] [--json]
  stagehand-cli set-sync [PROJECT] --take TAKE (--offset MS | --candidate N) [--json]

PROJECT is a project folder, id or title (default: the most recent project).
TAKE in set-sync is a letter (A, B, ...), a 1-based number, or the take's name.
Candidates are numbered from 1, best first, as `info` lists them.";

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(raw: &[String], valued: &[&str]) -> Result<Args, String> {
        let (mut pos, mut flags) = (Vec::new(), Vec::new());
        let mut it = raw.iter();
        while let Some(a) = it.next() {
            if let Some(name) = a.strip_prefix("--") {
                let (name, inline) = match name.split_once('=') {
                    Some((n, v)) => (n.to_string(), Some(v.to_string())),
                    None => (name.to_string(), None),
                };
                if valued.contains(&name.as_str()) {
                    let v = match inline {
                        Some(v) => v,
                        None => it.next().cloned().ok_or(format!("--{name} needs a value"))?,
                    };
                    flags.push((name, Some(v)));
                } else {
                    flags.push((name, inline));
                }
            } else {
                pos.push(a.clone());
            }
        }
        Ok(Args { pos, flags })
    }
    fn has(&self, n: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == n)
    }
    fn get(&self, n: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(k, _)| k == n).and_then(|(_, v)| v.as_deref())
    }
    fn only(&self, allowed: &[&str]) -> Result<(), String> {
        match self.flags.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
            Some((k, _)) => Err(format!("unknown option --{k}")),
            None => Ok(()),
        }
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw) {
        Ok(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("stagehand-cli: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(raw: &[String]) -> Result<String, String> {
    let Some((cmd, rest)) = raw.split_first() else { return Ok(format!("{USAGE}\n")) };
    match cmd.as_str() {
        "-h" | "--help" | "help" => Ok(format!("{USAGE}\n")),
        "import" => import(rest),
        "sync" => sync(rest),
        "info" => info(rest),
        "set-sync" => set_sync(rest),
        other => Err(format!("unknown command \"{other}\"\n\n{USAGE}")),
    }
}

fn project_dir(a: &Args) -> Result<PathBuf, String> {
    if a.pos.len() > 1 {
        return Err("give at most one project".into());
    }
    store::resolve(a.pos.first().map(String::as_str))
}

fn import(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &["master", "out"])?;
    a.only(&["master", "out", "no-sync", "json"])?;
    let master = a.get("master").ok_or("import needs --master SONG")?;
    let takes: Vec<PathBuf> = a.pos.iter().map(PathBuf::from).collect();
    let (dir, mut p) = master_project::create_in(a.get("out").map(PathBuf::from), Path::new(master), &takes, &probe::probe_video)?;
    if a.has("no-sync") {
        return Ok(if a.has("json") {
            json(&serde_json::json!({ "project": dir, "takes": p.angles.len() }))
        } else {
            format!("Project: {}\nLoaded {} take(s); not synced yet. Run: stagehand-cli sync \"{}\"\n", dir.display(), p.angles.len(), dir.display())
        });
    }
    let r = master_project::sync(&dir, &mut p, &master_project::decode_portable)?;
    Ok(render(&dir, &r, a.has("json")))
}

fn sync(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &[])?;
    a.only(&["json"])?;
    let dir = project_dir(&a)?;
    let mut p = store::load_project(&dir)?;
    let r = master_project::sync(&dir, &mut p, &master_project::decode_portable)?;
    Ok(render(&dir, &r, a.has("json")))
}

fn info(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &[])?;
    a.only(&["json"])?;
    let dir = project_dir(&a)?;
    let p = store::load_project(&dir)?;
    Ok(render(&dir, &current_report(&dir, &p)?, a.has("json")))
}

fn set_sync(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &["take", "offset", "candidate"])?;
    a.only(&["take", "offset", "candidate", "json"])?;
    let dir = project_dir(&a)?;
    let mut p = store::load_project(&dir)?;
    let take = find_take(&p, a.get("take").ok_or("set-sync needs --take")?)?;
    let offset = a.get("offset").map(|v| v.parse::<i64>().map_err(|_| format!("--offset must be whole milliseconds, not \"{v}\""))).transpose()?;
    let candidate = a
        .get("candidate")
        .map(|v| match v.parse::<usize>() {
            Ok(n) if n >= 1 => Ok(n - 1),
            _ => Err(format!("--candidate must be 1 or more, not \"{v}\"")),
        })
        .transpose()?;
    if offset.is_some() && candidate.is_some() {
        return Err("give --offset or --candidate, not both".into());
    }
    master_project::set_sync(&dir, &mut p, take, offset, candidate)?;
    // keep sync.json in step so `info` and agents see the choice
    let r = current_report(&dir, &p)?;
    store::write_json(&master_project::report_file(&dir), &r)?;
    Ok(render(&dir, &r, a.has("json")))
}

/// A take by letter, 1-based number or name.
fn find_take(p: &Project, q: &str) -> Result<usize, String> {
    let n = p.angles.len();
    if let Some(i) = (0..n).find(|&i| letter(i).eq_ignore_ascii_case(q)) {
        return Ok(i);
    }
    if let Ok(k) = q.parse::<usize>() {
        if (1..=n).contains(&k) {
            return Ok(k - 1);
        }
    }
    (0..n)
        .find(|&i| p.angles[i].name.eq_ignore_ascii_case(q))
        .ok_or_else(|| format!("no take \"{q}\"; this project has takes A to {}", letter(n.saturating_sub(1))))
}

/// The report as the project stands now: the last sync's numbers, with the project's current
/// placement (which a hand-set take overrides).
fn current_report(dir: &Path, p: &Project) -> Result<SyncReport, String> {
    let master = p.master.as_ref().ok_or("this project has no master track")?;
    let last = master_project::load_report(dir);
    let takes = p
        .angles
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let prev = last.as_ref().and_then(|r| r.takes.iter().find(|t| t.path == a.path));
            let manual = a.sync_status == SyncStatus::Manual;
            TakeReport {
                angle: letter(i),
                name: a.name.clone(),
                path: a.path.clone(),
                status: a.sync_status,
                offset_ms: a.offset_ms,
                drift_ppm: a.drift_ppm,
                coverage: a.coverage.clone(),
                confidence: if manual { 1.0 } else { prev.map_or(0.0, |t| t.confidence) },
                score: a.sync_score,
                residual_ms: prev.map_or(0.0, |t| t.residual_ms),
                windows_used: prev.map_or(0, |t| t.windows_used),
                windows_total: prev.map_or(0, |t| t.windows_total),
                candidates: a.candidates.clone(),
                error: if a.sync_status == SyncStatus::Failed { prev.and_then(|t| t.error.clone()) } else { None },
            }
        })
        .collect();
    Ok(SyncReport {
        master: master.path.clone(),
        master_ms: master.duration_ms,
        synced_at_ms: last.map_or(0, |r| r.synced_at_ms),
        takes,
    })
}

fn json(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

fn render(dir: &Path, r: &SyncReport, as_json: bool) -> String {
    if as_json {
        return json(&serde_json::json!({ "project": dir, "report": r }));
    }
    let mut s = format!("Project: {}\nMaster:  {} ({})\n\n", dir.display(), r.master, clock(r.master_ms as i64));
    s += &format!("{:<4} {:<18} {:<10} {:>10} {:>8} {:>9} {:>6}  {}\n", "", "Take", "Status", "Starts at", "Drift", "Covers", "Conf", "Notes");
    for t in &r.takes {
        let covered: u64 = t.coverage.iter().map(|(a, b)| b - a).sum();
        let pct = if r.master_ms > 0 { 100.0 * covered as f64 / r.master_ms as f64 } else { 0.0 };
        let note = match t.status {
            SyncStatus::Ambiguous => {
                let c: Vec<String> = t.candidates.iter().enumerate().map(|(i, c)| format!("{}) {}", i + 1, clock(c.offset_ms))).collect();
                format!("could be {}; pick with --candidate", c.join(" or "))
            }
            SyncStatus::Failed => t.error.clone().unwrap_or_else(|| "no match with the master".into()),
            SyncStatus::Manual => "set by hand".into(),
            _ => String::new(),
        };
        s += &format!(
            "{:<4} {:<18} {:<10} {:>10} {:>8} {:>8.0}% {:>6.2}  {}\n",
            t.angle,
            trunc(&t.name, 18),
            status(t.status),
            clock(t.offset_ms),
            format!("{:+.0}ppm", t.drift_ppm),
            pct,
            t.confidence,
            note
        );
    }
    s
}

fn status(s: SyncStatus) -> &'static str {
    match s {
        SyncStatus::Unsynced => "unsynced",
        SyncStatus::Confident => "synced",
        SyncStatus::Ambiguous => "ambiguous",
        SyncStatus::Failed => "failed",
        SyncStatus::Manual => "manual",
    }
}

/// `-0:01.500`, `2:03.250`.
fn clock(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let m = ms.unsigned_abs();
    format!("{sign}{}:{:02}.{:03}", m / 60_000, m / 1000 % 60, m % 1000)
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_flags_and_positionals() {
        let a = Args::parse(&args(&["--master", "song.wav", "a.mov", "--out=x", "b.mov", "--json"]), &["master", "out"]).unwrap();
        assert_eq!(a.pos, vec!["a.mov", "b.mov"]);
        assert_eq!(a.get("master"), Some("song.wav"));
        assert_eq!(a.get("out"), Some("x"));
        assert!(a.has("json"));
        assert!(a.only(&["master", "out", "json"]).is_ok());
        assert!(a.only(&["master"]).is_err());
        assert!(Args::parse(&args(&["--master"]), &["master"]).is_err());
    }

    #[test]
    fn clock_reads_like_an_editor() {
        assert_eq!(clock(-1500), "-0:01.500");
        assert_eq!(clock(123_250), "2:03.250");
    }

    #[test]
    fn finds_takes_by_letter_number_or_name() {
        let mut p = Project::default();
        for n in ["Wide", "Close"] {
            p.angles.push(stagehand_core::project::Angle { name: n.into(), ..Default::default() });
        }
        assert_eq!(find_take(&p, "b").unwrap(), 1);
        assert_eq!(find_take(&p, "1").unwrap(), 0);
        assert_eq!(find_take(&p, "close").unwrap(), 1);
        assert!(find_take(&p, "C").is_err());
    }
}
