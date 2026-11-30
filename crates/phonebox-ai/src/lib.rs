//! Detection and orchestration view for local AI coding agents and services.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn home() -> PathBuf {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn which(name: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        let p = dir.join(name);
        if p.is_file() || dir.join(format!("{name}.exe")).is_file() || dir.join(format!("{name}.cmd")).is_file() {
            return true;
        }
    }
    false
}

fn count_jsonl(dir: &Path, ext: &str) -> usize {
    fn walk(p: &Path, ext: &str, depth: usize, n: &mut usize) {
        if depth > 6 { return; }
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                let path = e.path();
                if path.is_dir() { walk(&path, ext, depth + 1, n); }
                else if path.extension().and_then(|x| x.to_str()) == Some(ext) { *n += 1; }
            }
        }
    }
    let mut n = 0;
    walk(dir, ext, 0, &mut n);
    n
}

async fn running_processes() -> Vec<String> {
    let out = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Process | Select-Object -ExpandProperty ProcessName | Sort-Object -Unique"])
        .output().await;
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).lines().map(|s| s.trim().to_ascii_lowercase()).collect(),
        Err(_) => Vec::new(),
    }
}

#[derive(Clone, Debug)]
struct ServiceDef {
    id: &'static str,
    name: &'static str,
    binary: &'static str,
    process: &'static str,
    session_dir: Option<PathBuf>,
    ext: &'static str,
}

fn definitions() -> Vec<ServiceDef> {
    let h = home();
    vec![
        ServiceDef { id: "opencode", name: "OpenCode", binary: "opencode", process: "opencode", session_dir: Some(h.join(".local/share/opencode")), ext: "json" },
        ServiceDef { id: "claude", name: "Claude Code", binary: "claude", process: "claude", session_dir: Some(h.join(".claude/projects")), ext: "jsonl" },
        ServiceDef { id: "codex", name: "OpenAI Codex", binary: "codex", process: "codex", session_dir: Some(h.join(".codex/sessions")), ext: "jsonl" },
        ServiceDef { id: "antigravity", name: "Antigravity (agy)", binary: "agy", process: "agy", session_dir: Some(h.join(".gemini/antigravity")), ext: "json" },
        ServiceDef { id: "gemini", name: "Gemini CLI", binary: "gemini", process: "gemini", session_dir: Some(h.join(".gemini/history")), ext: "json" },
        ServiceDef { id: "ollama", name: "Ollama", binary: "ollama", process: "ollama", session_dir: Some(h.join(".ollama/models")), ext: "json" },
        ServiceDef { id: "llamacpp", name: "llama.cpp", binary: "llama-server", process: "llama-server", session_dir: None, ext: "json" },
    ]
}

pub async fn services() -> Value {
    let procs = running_processes().await;
    let h = home();
    let opencode_service = h.join(".local/state/opencode/service.json");
    let mut out = Vec::new();
    for d in definitions() {
        let installed = which(d.binary) || d.session_dir.as_ref().map(|p| p.exists()).unwrap_or(false)
            || (d.id == "opencode" && opencode_service.exists());
        let active = procs.iter().any(|p| p.contains(d.process))
            || (d.id == "opencode" && opencode_service.exists());
        let sessions = d.session_dir.as_ref().map(|p| count_jsonl(p, d.ext)).unwrap_or(0);
        let model = if d.id == "opencode" { opencode_model().await } else { None };
        out.push(json!({
            "id": d.id, "name": d.name,
            "installed": installed, "active": active,
            "sessions": sessions, "model": model,
            "status": if active { "active" } else if installed { "installed" } else { "missing" }
        }));
    }
    Value::Array(out)
}

async fn opencode_model() -> Option<String> {
    let h = home();
    let svc = serde_json::from_str::<Value>(&std::fs::read_to_string(h.join(".local/state/opencode/service.json")).ok()?).ok()?;
    let url = svc.get("url")?.as_str()?;
    let password = svc.get("password")?.as_str()?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(3)).build().ok()?;
    let res = client.get(format!("{url}/api/session"))
        .basic_auth("opencode", Some(password)).send().await.ok()?;
    let body: Value = res.json().await.ok()?;
    body.get("data")?.as_array()?.first()?
        .get("model")?.get("id")?.as_str().map(str::to_string)
}

/// OpenCode sessions enriched with effort, last action and context percentage.
pub async fn sessions() -> Vec<Value> {
    let h = home();
    let Ok(svc) = serde_json::from_str::<Value>(&std::fs::read_to_string(h.join(".local/state/opencode/service.json")).unwrap_or_default()) else { return vec![] };
    let (Some(url), Some(password)) = (svc.get("url").and_then(Value::as_str), svc.get("password").and_then(Value::as_str)) else { return vec![] };
    let Some(client) = reqwest::Client::builder().timeout(Duration::from_secs(5)).build().ok() else { return vec![] };
    let Ok(res) = client.get(format!("{url}/api/session")).basic_auth("opencode", Some(password)).send().await else { return vec![] };
    let Ok(body) = res.json::<Value>().await else { return vec![] };
    let Some(items) = body.get("data").and_then(Value::as_array) else { return vec![] };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
    let cutoff = now - 3 * 3600_000;
    let mut out = Vec::new();
    for item in items {
        let time = item.get("time");
        let updated = time.and_then(|t| t.get("updated")).and_then(Value::as_i64).unwrap_or(0);
        if updated < cutoff { continue; }
        let tokens = item.get("tokens").and_then(Value::as_object);
        let input = tokens.and_then(|t| t.get("input")).and_then(Value::as_u64).unwrap_or(0);
        let output = tokens.and_then(|t| t.get("output")).and_then(Value::as_u64).unwrap_or(0);
        let cache = tokens.and_then(|t| t.get("cache")).and_then(|c| c.get("read")).and_then(Value::as_u64).unwrap_or(0);
        let busy = time.and_then(|t| t.get("busy")).and_then(Value::as_i64).unwrap_or(0);
        let idle = time.and_then(|t| t.get("idle")).and_then(Value::as_i64).unwrap_or(0);
        let outcome = item.get("outcome").and_then(Value::as_str).unwrap_or("");
        let agent = item.get("agent").and_then(Value::as_str).unwrap_or("build");
        let model = item.get("model").and_then(|m| m.get("id")).and_then(Value::as_str).unwrap_or("");
        let variant = item.get("model").and_then(|m| m.get("variant")).and_then(Value::as_str).unwrap_or("");
        let dir = item.get("location").and_then(|l| l.get("directory")).and_then(Value::as_str).unwrap_or("");
        out.push(json!({
            "id": format!("opencode:{}", item.get("id").and_then(Value::as_str).unwrap_or("")),
            "tool": "opencode",
            "agent": agent,
            "title": item.get("title").and_then(Value::as_str).unwrap_or(""),
            "name": item.get("title").and_then(Value::as_str).unwrap_or(""),
            "model": model,
            "effort": variant,
            "project": Path::new(dir).file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "directory": dir,
            "status": if outcome == "succeeded" { "done" } else { "working" },
            "doing": if busy > idle { "working" } else if outcome == "succeeded" { "finished" } else { "idle" },
            "since": updated,
            "tokens": input + output + cache,
            "contextPct": ((input + output + cache) as f64 / 200_000.0 * 100.0).min(100.0),
            "lastAction": if outcome == "succeeded" { "turn finished" } else { "tool call" },
        }));
    }
    out.sort_by(|a, b| b["since"].as_i64().unwrap_or(0).cmp(&a["since"].as_i64().unwrap_or(0)));
    out.truncate(50);
    out
}

/// Group worker/reviewer/tester sessions under their orchestrator by project.
pub async fn orchestration_tree() -> Value {
    let all = sessions().await;
    let mut roots: Vec<Value> = Vec::new();
    let mut by_project: HashMap<String, Vec<Value>> = HashMap::new();
    for s in &all {
        if s["agent"].as_str() == Some("orchestrator") || roots.is_empty() {
            roots.push(s.clone());
        } else {
            by_project.entry(s["project"].as_str().unwrap_or("").to_string()).or_default().push(s.clone());
        }
    }
    for root in &mut roots {
        let children = by_project.remove(root["project"].as_str().unwrap_or("")).unwrap_or_default();
        root["children"] = json!(children);
    }
    for (project, children) in by_project {
        roots.push(json!({ "id": format!("project:{project}"), "title": project, "children": children }));
    }
    json!({ "roots": roots, "total": all.len() })
}
