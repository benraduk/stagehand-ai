//! Bring-your-own-key LLM calls (Gemini). Only the song's audio is ever sent, never camera
//! footage, and only with the user's own key.
//!
//! The key is looked up in this order:
//! 1. the environment (`GEMINI_API_KEY`, `GEMINI_MODEL`),
//! 2. a `.env` file in the current folder, then `~/Stagehand Projects/.env`,
//! 3. the key saved in Stagehand's settings (the macOS Keychain, service `Stagehand`, account
//!    `GEMINI_API_KEY`).
//!
//! See `.env.example` at the root of the repository.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const KEY_VAR: &str = "GEMINI_API_KEY";
pub const MODEL_VAR: &str = "GEMINI_MODEL";
pub const DEFAULT_MODEL: &str = "gemini-4-hydrogen";
/// Keychain service for keys saved in the app's settings.
pub const KEYCHAIN_SERVICE: &str = "Stagehand";
const BASE_URL: &str = "https://generativelanguage.googleapis.com";
/// Requests bigger than this send the audio through the Files API instead of inline (the API
/// takes about 20 MB per request, and base64 grows the audio by a third).
const INLINE_MAX: usize = 14 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub api_key: String,
    pub model: String,
    /// Where the key came from, for messages ("GEMINI_API_KEY in /path/.env").
    pub source: String,
    /// Server root (tests point it at a local server).
    pub base_url: String,
}

/// Read `KEY=VALUE` lines (with `#` comments, optional `export`, optional quotes).
pub fn parse_dotenv(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else { continue };
        let k = k.trim().to_string();
        let mut v = v.trim().to_string();
        if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2) || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2) {
            v = v[1..v.len() - 1].to_string();
        } else if let Some(i) = v.find(" #") {
            v = v[..i].trim().to_string();
        }
        out.push((k, v));
    }
    out
}

/// The `.env` files that are read, in order.
pub fn dotenv_paths() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(c) = std::env::current_dir() {
        v.push(c.join(".env"));
    }
    v.push(crate::store::home().join(".env"));
    v
}

fn from_dotenv(path: &Path) -> Option<(Option<String>, Option<String>)> {
    let text = std::fs::read_to_string(path).ok()?;
    let kv = parse_dotenv(&text);
    let get = |k: &str| kv.iter().rev().find(|(n, v)| n == k && !v.is_empty()).map(|(_, v)| v.clone());
    Some((get(KEY_VAR), get(MODEL_VAR)))
}

/// A key saved by the app in the macOS Keychain.
pub fn keychain_get(account: &str) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", account, "-w"]).output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
}

/// Save (or, with an empty value, remove) a key in the macOS Keychain.
pub fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("the Keychain is only on macOS: put the key in .env instead".into());
    }
    let args: Vec<&str> = if value.is_empty() {
        vec!["delete-generic-password", "-s", KEYCHAIN_SERVICE, "-a", account]
    } else {
        vec!["add-generic-password", "-U", "-s", KEYCHAIN_SERVICE, "-a", account, "-w", value]
    };
    let st = std::process::Command::new("/usr/bin/security").args(&args).output().map_err(|e| e.to_string())?;
    if st.status.success() || value.is_empty() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&st.stderr).trim().to_string())
    }
}

/// Find the user's Gemini key and model (see the module docs for the order).
pub fn config() -> Result<Config, String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_string());
    let base_url = env("GEMINI_BASE_URL").unwrap_or_else(|| BASE_URL.to_string());
    let mut model = env(MODEL_VAR);
    if let Some(k) = env(KEY_VAR) {
        return Ok(Config { api_key: k, model: model.unwrap_or_else(|| DEFAULT_MODEL.into()), source: format!("{KEY_VAR} in the environment"), base_url });
    }
    for p in dotenv_paths() {
        if let Some((key, m)) = from_dotenv(&p) {
            if model.is_none() {
                model = m;
            }
            if let Some(k) = key {
                return Ok(Config { api_key: k, model: model.unwrap_or_else(|| DEFAULT_MODEL.into()), source: format!("{KEY_VAR} in {}", p.display()), base_url });
            }
        }
    }
    if let Some(k) = keychain_get(KEY_VAR) {
        let model = model.or_else(|| keychain_get(MODEL_VAR)).unwrap_or_else(|| DEFAULT_MODEL.into());
        return Ok(Config { api_key: k, model, source: "the key saved in Stagehand's settings".into(), base_url });
    }
    Err(format!(
        "No Gemini API key. Get one at https://aistudio.google.com/apikey, then either set {KEY_VAR} in a .env file ({}), or in the environment, or save it in Stagehand's settings.",
        crate::store::home().join(".env").display()
    ))
}

/// 16-bit mono WAV bytes.
pub fn wav_bytes(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + pcm.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for &s in pcm {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout(Duration::from_secs(300)).build()
}

fn http_error(e: ureq::Error, model: &str) -> String {
    match e {
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or(body);
            match code {
                400 if msg.to_lowercase().contains("api key") => format!("Gemini rejected the API key: {msg}"),
                401 | 403 => format!("Gemini refused the API key ({code}): {msg}"),
                404 => format!("Gemini has no model \"{model}\" ({msg}). Set {MODEL_VAR} to a model that takes audio."),
                429 => format!("Gemini rate limit or quota reached: {msg}"),
                _ => format!("Gemini error {code}: {msg}"),
            }
        }
        ureq::Error::Transport(t) => format!("Could not reach Gemini: {t}"),
    }
}

/// Upload audio through the Files API; returns its file URI once it is ready to use.
fn upload(cfg: &Config, bytes: &[u8], mime: &str) -> Result<String, String> {
    let a = agent();
    let start = a
        .post(&format!("{}/upload/v1beta/files", cfg.base_url))
        .set("x-goog-api-key", &cfg.api_key)
        .set("X-Goog-Upload-Protocol", "resumable")
        .set("X-Goog-Upload-Command", "start")
        .set("X-Goog-Upload-Header-Content-Length", &bytes.len().to_string())
        .set("X-Goog-Upload-Header-Content-Type", mime)
        .send_json(json!({"file": {"display_name": "stagehand-song"}}))
        .map_err(|e| http_error(e, &cfg.model))?;
    let url = start.header("x-goog-upload-url").ok_or("Gemini gave no upload address")?.to_string();
    let done: Value = a
        .post(&url)
        .set("X-Goog-Upload-Offset", "0")
        .set("X-Goog-Upload-Command", "upload, finalize")
        .send_bytes(bytes)
        .map_err(|e| http_error(e, &cfg.model))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let uri = done["file"]["uri"].as_str().ok_or("Gemini's upload reply had no file address")?.to_string();
    let name = done["file"]["name"].as_str().unwrap_or_default().to_string();
    // audio is usually ready at once; wait a little if not
    let mut state = done["file"]["state"].as_str().unwrap_or("ACTIVE").to_string();
    let mut tries = 0;
    while state == "PROCESSING" && tries < 30 && !name.is_empty() {
        std::thread::sleep(Duration::from_secs(2));
        let v: Value = a.get(&format!("{}/v1beta/{name}", cfg.base_url)).set("x-goog-api-key", &cfg.api_key).call().map_err(|e| http_error(e, &cfg.model))?.into_json().map_err(|e| e.to_string())?;
        state = v["state"].as_str().unwrap_or("ACTIVE").to_string();
        tries += 1;
    }
    if state == "FAILED" {
        return Err("Gemini could not read the song's audio".into());
    }
    Ok(uri)
}

/// The generateContent request body for audio plus a prompt, answered as JSON matching `schema`.
pub fn request_body(audio: Value, prompt: &str, schema: &Value) -> Value {
    json!({
        "contents": [{"role": "user", "parts": [audio, {"text": prompt}]}],
        "generationConfig": {"responseMimeType": "application/json", "responseSchema": schema, "temperature": 0.2}
    })
}

/// Send the song (WAV bytes) and a prompt; return the model's JSON answer.
pub fn ask_about_audio(cfg: &Config, wav: &[u8], prompt: &str, schema: &Value) -> Result<Value, String> {
    use base64::Engine;
    let audio = if wav.len() <= INLINE_MAX {
        json!({"inline_data": {"mime_type": "audio/wav", "data": base64::engine::general_purpose::STANDARD.encode(wav)}})
    } else {
        json!({"file_data": {"mime_type": "audio/wav", "file_uri": upload(cfg, wav, "audio/wav")?}})
    };
    let body = request_body(audio, prompt, schema);
    let url = format!("{}/v1beta/models/{}:generateContent", cfg.base_url, cfg.model);
    let reply: Value = agent().post(&url).set("x-goog-api-key", &cfg.api_key).send_json(body).map_err(|e| http_error(e, &cfg.model))?.into_json().map_err(|e| e.to_string())?;
    reply_json(&reply)
}

/// A text-only question (no audio is sent); return the model's JSON answer.
pub fn ask_text(cfg: &Config, prompt: &str, schema: &Value) -> Result<Value, String> {
    let body = json!({
        "contents": [{"role": "user", "parts": [{"text": prompt}]}],
        "generationConfig": {"responseMimeType": "application/json", "responseSchema": schema, "temperature": 0.4}
    });
    let url = format!("{}/v1beta/models/{}:generateContent", cfg.base_url, cfg.model);
    let reply: Value = agent().post(&url).set("x-goog-api-key", &cfg.api_key).send_json(body).map_err(|e| http_error(e, &cfg.model))?.into_json().map_err(|e| e.to_string())?;
    reply_json(&reply)
}

/// The JSON the model wrote, from a generateContent reply.
pub fn reply_json(reply: &Value) -> Result<Value, String> {
    if let Some(r) = reply["promptFeedback"]["blockReason"].as_str() {
        return Err(format!("Gemini declined the request ({r})"));
    }
    let parts = reply["candidates"][0]["content"]["parts"].as_array().ok_or_else(|| {
        let why = reply["candidates"][0]["finishReason"].as_str().unwrap_or("no answer");
        format!("Gemini gave no answer ({why})")
    })?;
    let text: String = parts.iter().filter_map(|p| p["text"].as_str()).collect();
    let t = text.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    serde_json::from_str(t).map_err(|e| format!("Gemini's answer was not the JSON asked for ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_lines() {
        let kv = parse_dotenv("# keys\nGEMINI_API_KEY=abc123\nexport GEMINI_MODEL=\"gemini-x\"\nEMPTY=\nOTHER='q v' \nX=1 # note\nbad line\n");
        assert_eq!(
            kv,
            vec![
                ("GEMINI_API_KEY".into(), "abc123".into()),
                ("GEMINI_MODEL".into(), "gemini-x".into()),
                ("EMPTY".into(), "".into()),
                ("OTHER".into(), "q v".into()),
                ("X".into(), "1".into()),
            ]
        );
    }

    #[test]
    fn wav_header() {
        let b = wav_bytes(&[0.0, 1.0, -1.0], 16_000);
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(b.len(), 44 + 6);
        assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 16_000);
        assert_eq!(i16::from_le_bytes([b[46], b[47]]), 32767);
    }

    #[test]
    fn reading_the_answer() {
        let r = json!({"candidates": [{"content": {"parts": [{"text": "```json\n{\"a\": 1}\n```"}]}}]});
        assert_eq!(reply_json(&r).unwrap(), json!({"a": 1}));
        let blocked = json!({"promptFeedback": {"blockReason": "SAFETY"}});
        assert!(reply_json(&blocked).unwrap_err().contains("SAFETY"));
        let empty = json!({"candidates": [{"finishReason": "MAX_TOKENS"}]});
        assert!(reply_json(&empty).unwrap_err().contains("MAX_TOKENS"));
    }
}
