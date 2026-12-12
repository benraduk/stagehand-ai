//! Runs the real binary on the committed fixture.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/fixtures/take-aac.mov")
}

fn run(home: &Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_stagehand-cli")).env("STAGEHAND_HOME", home).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

#[test]
fn import_info_and_set_sync() {
    let tmp = std::env::temp_dir().join(format!("sh-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    let f = fixture();
    let (f, proj_s) = (f.to_str().unwrap(), proj.to_str().unwrap());

    let (ok, out, err) = run(&tmp, &["import", "--master", f, "--out", proj_s, "--no-sync", f]);
    assert!(ok, "{err}");
    assert!(out.contains("Loaded 1 take"), "{out}");

    let (ok, out, err) = run(&tmp, &["info", proj_s, "--json"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["report"]["takes"][0]["status"], "unsynced");
    assert!(v["report"]["master_ms"].as_u64().unwrap() > 1900);

    let (ok, out, err) = run(&tmp, &["set-sync", proj_s, "--take", "A", "--offset", "1500"]);
    assert!(ok, "{err}");
    assert!(out.contains("manual") && out.contains("0:01.500"), "{out}");

    let (ok, _, err) = run(&tmp, &["set-sync", proj_s, "--take", "Z", "--offset", "0"]);
    assert!(!ok && err.contains("no take"), "{err}");
    let (ok, _, err) = run(&tmp, &["import", "--master", f, f, "--bogus"]);
    assert!(!ok && err.contains("unknown option"), "{err}");
    let _ = std::fs::remove_dir_all(&tmp);
}
