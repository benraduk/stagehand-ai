//! `stagehand-cli`: the Phase 1 workflow without the app.
//!
//! ```text
//! stagehand-cli import --master song.wav [--out DIR] [--no-sync] take1.mov take2.mov ...
//! stagehand-cli sync     [PROJECT] [--json]
//! stagehand-cli info     [PROJECT] [--json]
//! stagehand-cli set-sync [PROJECT] --take B (--offset MS | --candidate N) [--json]
//! stagehand-cli sections [PROJECT] [--again] [--json]
//! stagehand-cli ai-cut   [PROJECT] [--brief TEXT]
//! ```
//! PROJECT is a project folder, id or title; left out, the most recent project is used.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stagehand_core::master_project::{self, SyncReport};
use stagehand_core::probe;
use stagehand_core::project::{letter, Project};
use stagehand_core::store;

const USAGE: &str = "\
Usage:
  stagehand-cli import --master SONG [--out DIR] [--no-sync] [--json] TAKE...
  stagehand-cli sync     [PROJECT] [--json]
  stagehand-cli info     [PROJECT] [--json]
  stagehand-cli set-sync [PROJECT] --take TAKE (--offset MS | --candidate N) [--json]
  stagehand-cli sections [PROJECT] [--again] [--json]
  stagehand-cli ai-cut   [PROJECT] [--brief TEXT]

PROJECT is a project folder, id or title (default: the most recent project).
TAKE in set-sync is a letter (A, B, ...), a 1-based number, or the take's name.
Candidates are numbered from 1, best first, as `info` lists them.
`sections` asks Gemini (your GEMINI_API_KEY, from the environment, a .env file or the
Keychain) to name the song's sections, snapped to bars; only the song's audio is sent.
Stored sections are shown without asking again unless --again is given.
`ai-cut` asks Gemini to plan the whole cut from the bars, sections, takes, groups and notes
(as text: no audio or footage is sent); --brief steers it (\"favour the singer\"). The cut
appears in the open app as an edit you can undo.";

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
        "sections" => sections(rest),
        "ai-cut" => ai_cut(rest),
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
    let mut out = render(&dir, &master_project::current_report(&dir, &p)?, a.has("json"));
    let tr = stagehand_core::transitions::summary(&p);
    if !a.has("json") && !tr.is_empty() {
        out.push_str(&format!("\nTransitions:\n  {}", tr.join("\n  ")));
    }
    Ok(out)
}

fn sections(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &[])?;
    a.only(&["json", "again"])?;
    let dir = project_dir(&a)?;
    let s = match stagehand_core::sections::load(&dir) {
        Some(s) if !a.has("again") => s,
        _ => {
            let p = store::load_project(&dir)?;
            stagehand_core::sections::find(&dir, &p)?
        }
    };
    if a.has("json") {
        return Ok(json(&serde_json::to_value(&s).map_err(|e| e.to_string())?));
    }
    let genre = if s.genre.is_empty() { String::new() } else { format!("{} · ", s.genre) };
    Ok(format!("{genre}{} sections (by {})\n{}", s.sections.len(), s.source, stagehand_core::sections::table(&s)))
}

fn ai_cut(rest: &[String]) -> Result<String, String> {
    let a = Args::parse(rest, &["brief"])?;
    a.only(&["brief"])?;
    let dir = project_dir(&a)?;
    let p = store::load_project(&dir)?;
    let (after, note) = stagehand_core::aicut::run(&dir, &p, a.get("brief").unwrap_or(""))?;
    stagehand_core::aicut::publish(&dir, &p, &after, &note)?;
    Ok(format!("{note}\n{} shots. Open the project in Stagehand to see it (⌘Z undoes it).", after.segs.len()))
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
    let r = master_project::current_report(&dir, &p)?;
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

fn json(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

fn render(dir: &Path, r: &SyncReport, as_json: bool) -> String {
    if as_json {
        return json(&serde_json::json!({ "project": dir, "report": r }));
    }
    format!("Project: {}\n{}", dir.display(), master_project::report_table(r))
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
