//! Headless commands: `Stagehand import a.mp4 b.mp4 ...`, `Stagehand info [project]`, `Stagehand export [project]`,
//! `Stagehand proxies [project] [--all]`.
//! The same code the app runs, usable from a terminal or a script.

use crate::engine::{self, Emit, ImportOpts};
use stagehand_core::project::letter;
use stagehand_core::store;
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.first()?.as_str();
    match cmd {
        "import" => Some(import(&args[1..])),
        "export" => Some(export(args.get(1).map(String::as_str))),
        "info" => Some(info(args.get(1).map(String::as_str))),
        "proxies" => Some(proxies(&args[1..])),
        "--help" | "-h" | "help" => {
            println!("Stagehand [import <video>... [--no-transcribe] | info [project] | export [project] | proxies [project] [--all]]");
            Some(0)
        }
        _ => None,
    }
}

fn load(which: Option<&str>) -> Result<(std::path::PathBuf, stagehand_core::project::Project), String> {
    let dir = store::resolve(which)?;
    let mut p = store::load_project(&dir)?;
    // an edit Claude saved that the app has not picked up yet
    let sug = store::load_suggestion(&dir);
    if sug.rev > p.applied_rev {
        store::apply_suggestion(&mut p, sug);
        p.normalize();
        store::save_project(&dir, &p)?;
    }
    Ok((dir, p))
}

fn import(args: &[String]) -> i32 {
    let transcribe = !args.iter().any(|a| a == "--no-transcribe");
    let files: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(|a| std::fs::canonicalize(a).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| a.clone()))
        .collect();
    let (dir, _) = match engine::create_project(&files) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let emit: Emit = Arc::new(|_n: &str, v: Value| {
        let stage = v["stage"].as_str().unwrap_or("");
        let pct = v["pct"].as_f64().unwrap_or(0.0);
        if pct == 0.0 || pct >= 100.0 {
            eprintln!("  {stage} {pct:.0}%");
        }
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = ImportOpts { model: "base.en".into(), language: "en".into(), transcribe };
    if let Err(e) = engine::run_pipeline(&dir, &opts, &emit, &cancel) {
        eprintln!("error: {e}");
        return 1;
    }
    println!("{}", dir.display());
    info(Some(&dir.to_string_lossy()))
}

fn info(which: Option<&str>) -> i32 {
    let (dir, p) = match load(which) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    println!(
        "{} · {} · timeline {:.1}s · edit {:.1}s in {} shots · transcript {}",
        p.title,
        dir.display(),
        p.timeline_len() as f64 / 1000.0,
        p.out_len() as f64 / 1000.0,
        p.segs.len(),
        p.transcribed
    );
    let tr = stagehand_core::transitions::summary(&p);
    if !tr.is_empty() {
        println!("transitions:");
        for l in &tr {
            println!("  {l}");
        }
    }
    for (i, a) in p.angles.iter().enumerate() {
        println!(
            "  {} {:<14} {}x{} {:.1}fps  starts {:+.3}s  length {:.1}s  sync score {:.1}",
            letter(i),
            a.name,
            a.width,
            a.height,
            a.fps,
            a.offset_ms as f64 / 1000.0,
            a.duration_ms as f64 / 1000.0,
            a.sync_score
        );
    }
    0
}

fn export(which: Option<&str>) -> i32 {
    let (_, p) = match load(which) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let last = std::sync::atomic::AtomicI64::new(-1);
    match engine::export_edit(&p, &|pct| {
        let q = (pct / 10.0) as i64;
        if last.swap(q, std::sync::atomic::Ordering::Relaxed) != q {
            eprintln!("  export {pct:.0}%");
        }
        false
    }) {
        Ok(path) => {
            println!("{path}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// Make the 720p editing proxies now (takes over 720p, or every take with `--all`) and list them.
fn proxies(args: &[String]) -> i32 {
    let all = args.iter().any(|a| a == "--all");
    let which = args.iter().find(|a| !a.starts_with("--")).map(String::as_str);
    let (dir, p) = match load(which) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if let Err(e) = engine::make_proxies(&dir, &p.angles, all, &|_| false) {
        eprintln!("error: {e}");
        return 1;
    }
    for (i, a) in p.angles.iter().enumerate() {
        let f = engine::proxy_file(&dir, a);
        if f.exists() {
            println!("{}\t{}\t{}", letter(i), a.path, f.display());
        }
    }
    0
}
