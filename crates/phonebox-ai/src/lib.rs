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

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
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
    plan: &'static str,
}

fn definitions() -> Vec<ServiceDef> {
    let h = home();
    vec![
        ServiceDef { id: "opencode", name: "OpenCode", binary: "opencode", process: "opencode", session_dir: Some(h.join(".local/share/opencode")), ext: "json", plan: "OpenCode Zen" },
        ServiceDef { id: "claude", name: "Claude Code", binary: "claude", process: "claude", session_dir: Some(h.join(".claude/projects")), ext: "jsonl", plan: "Anthropic" },
        ServiceDef { id: "codex", name: "ChatGPT / Codex", binary: "codex", process: "codex", session_dir: Some(h.join(".codex/sessions")), ext: "jsonl", plan: "OpenAI" },
        ServiceDef { id: "antigravity", name: "Antigravity (agy)", binary: "agy", process: "agy", session_dir: Some(h.join(".gemini/antigravity/conversations")), ext: "db", plan: "Google Antigravity" },
        ServiceDef { id: "gemini", name: "Gemini CLI", binary: "gemini", process: "gemini", session_dir: Some(h.join(".gemini/tmp")), ext: "json", plan: "Google" },
        ServiceDef { id: "ollama", name: "Ollama", binary: "ollama", process: "ollama", session_dir: Some(h.join(".ollama/models")), ext: "json", plan: "Local" },
        ServiceDef { id: "llamacpp", name: "llama.cpp", binary: "llama-server", process: "llama-server", session_dir: None, ext: "json", plan: "Local" },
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
            "plan": d.plan,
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

fn context_window(model: &str) -> u64 {
    let lower = model.to_ascii_lowercase();
    if lower.contains("gemini") || lower.contains("antigravity") {
        1_000_000
    } else if lower.contains("claude") {
        200_000
    } else {
        200_000
    }
}

fn model_from(item: &Value) -> String {
    item.get("model")
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn last_tool(message: &Value) -> Option<String> {
    let content = message.get("content")?.as_array()?;
    content.iter().rev().find_map(|part| {
        (part.get("type").and_then(Value::as_str) == Some("tool"))
            .then(|| part.get("name").and_then(Value::as_str).unwrap_or("tool").to_string())
    })
}

fn message_usage(message: &Value) -> (u64, u64) {
    let Some(tokens) = message.get("tokens") else { return (0, 0) };
    let input = tokens.get("input").and_then(Value::as_u64).unwrap_or(0);
    let output = tokens.get("output").and_then(Value::as_u64).unwrap_or(0);
    let reasoning = tokens.get("reasoning").and_then(Value::as_u64).unwrap_or(0);
    let cache = tokens.get("cache").and_then(|c| c.get("read")).and_then(Value::as_u64).unwrap_or(0);
    (input + output + reasoning + cache, input + cache)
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
    let now = now_ms();
    let cutoff = now - 3 * 3600_000;
    let mut recent: Vec<(&Value, u64)> = items.iter().filter(|item| {
        item.get("time").and_then(|t| t.get("updated")).and_then(Value::as_i64).unwrap_or(0) >= cutoff
    }).map(|item| (item, 1)).collect();
    recent.sort_by(|a, b| {
        let ta = a.0.get("time").and_then(|t| t.get("updated")).and_then(Value::as_i64).unwrap_or(0);
        let tb = b.0.get("time").and_then(|t| t.get("updated")).and_then(Value::as_i64).unwrap_or(0);
        tb.cmp(&ta)
    });
    recent.truncate(50);
    // Automated loops leave dozens of finished sessions with the same title.
    // Collapse those repeats (keeping working sessions and children intact)
    // so the panel stays readable and context enrichment reaches real work.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut unique: Vec<(&Value, u64)> = Vec::new();
    for (item, count) in recent {
        let title = item.get("title").and_then(Value::as_str).unwrap_or("");
        let dir = item.get("location").and_then(|l| l.get("directory")).and_then(Value::as_str).unwrap_or("");
        let parent = item.get("parentID").and_then(Value::as_str).unwrap_or("");
        let time = item.get("time");
        let busy = time.and_then(|t| t.get("busy")).and_then(Value::as_i64).unwrap_or(0);
        let idle = time.and_then(|t| t.get("idle")).and_then(Value::as_i64).unwrap_or(0);
        let outcome = item.get("outcome").and_then(Value::as_str).unwrap_or("");
        let finished = !outcome.is_empty() || busy <= idle;
        if !title.is_empty() && parent.is_empty() && finished {
            let key = format!("{dir}|{}", title.to_lowercase());
            if let Some(&index) = seen.get(&key) {
                unique[index].1 += count;
                continue;
            }
            seen.insert(key, unique.len());
        }
        unique.push((item, count));
    }

    let mut out = Vec::new();
    for (index, (item, duplicates)) in unique.iter().enumerate() {
        let item = *item;
        let duplicates = *duplicates;
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let time = item.get("time");
        let updated = time.and_then(|t| t.get("updated")).and_then(Value::as_i64).unwrap_or(0);
        let tokens = item.get("tokens");
        let input = tokens.and_then(|t| t.get("input")).and_then(Value::as_u64).unwrap_or(0);
        let output = tokens.and_then(|t| t.get("output")).and_then(Value::as_u64).unwrap_or(0);
        let reasoning = tokens.and_then(|t| t.get("reasoning")).and_then(Value::as_u64).unwrap_or(0);
        let cache = tokens.and_then(|t| t.get("cache")).and_then(|c| c.get("read")).and_then(Value::as_u64).unwrap_or(0);
        let busy = time.and_then(|t| t.get("busy")).and_then(Value::as_i64).unwrap_or(0);
        let idle = time.and_then(|t| t.get("idle")).and_then(Value::as_i64).unwrap_or(0);
        let outcome = item.get("outcome").and_then(Value::as_str).unwrap_or("");
        let agent = item.get("agent").and_then(Value::as_str).unwrap_or("build");
        let model = model_from(item);
        let variant = item.get("model").and_then(|m| m.get("variant")).and_then(Value::as_str).unwrap_or("");
        let dir = item.get("location").and_then(|l| l.get("directory")).and_then(Value::as_str).unwrap_or("");
        let title = item.get("title").and_then(Value::as_str).unwrap_or("");
        let mut context_used = 0u64;
        let mut tool = String::new();
        // The list endpoint only carries the totals. One cheap request for
        // the newest message gives the real context occupancy and last tool.
        if index < 12 {
            if let Ok(res) = client.get(format!("{url}/api/session/{id}/message?limit=4"))
                .basic_auth("opencode", Some(password)).send().await
            {
                if let Ok(message) = res.json::<Value>().await {
                    if let Some(messages) = message.get("data").and_then(Value::as_array) {
                        tool = messages.last().and_then(last_tool).unwrap_or_default();
                        // The newest assistant turn may still be streaming and
                        // have no usage yet; walk back to the last completed one.
                        context_used = messages.iter().rev().find_map(|m| {
                            let (_, context) = message_usage(m);
                            (context > 0).then_some(context)
                        }).unwrap_or(0);
                    }
                }
            }
        }
        let window = context_window(&model);
        let context_pct = if context_used > 0 {
            (context_used as f64 * 100.0 / window as f64).min(100.0)
        } else {
            0.0
        };
        let status = if outcome == "succeeded" { "done" }
            else if outcome == "failed" { "error" }
            else if outcome == "interrupted" { "idle" }
            else if busy > idle { "working" }
            else { "idle" };
        let doing = if !tool.is_empty() { format!("ejecutando {tool}") }
            else if status == "working" { "razonando / escribiendo".to_string() }
            else if outcome == "succeeded" { "turno terminado".to_string() }
            else if outcome == "failed" { "turno fallido".to_string() }
            else { "en espera".to_string() };
        out.push(json!({
            "id": format!("opencode:{id}"),
            "sessionId": id,
            "duplicates": duplicates,
            "tool": "opencode",
            "agent": agent,
            "title": title,
            "name": title,
            "model": model,
            "effort": variant,
            "project": Path::new(dir).file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "directory": dir,
            "status": status,
            "doing": doing,
            "lastAction": if tool.is_empty() { if outcome == "succeeded" { "turno terminado" } else { "" } } else { tool.as_str() },
            "since": updated,
            "tokens": input + output + reasoning + cache,
            "contextUsed": context_used,
            "contextWindow": window,
            "contextPct": context_pct,
            "remainingPct": 100.0 - context_pct,
            "parentId": item.get("parentID").and_then(Value::as_str),
            "pid": Value::Null,
        }));
    }
    out
}

/// Group worker/reviewer/tester sessions under the orchestrator (or the
/// project root when the parent is no longer in the recent window).
pub fn tree_from(sessions: &[Value]) -> Value {
    let ids: std::collections::HashSet<String> = sessions.iter()
        .filter_map(|s| s.get("sessionId").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut roots: Vec<Value> = Vec::new();
    let mut children: HashMap<String, Vec<Value>> = HashMap::new();
    for session in sessions {
        let parent = session.get("parentId").and_then(Value::as_str).unwrap_or("");
        if !parent.is_empty() && ids.contains(parent) {
            children.entry(parent.to_string()).or_default().push(session.clone());
        } else {
            roots.push(session.clone());
        }
    }
    fn attach(node: &mut Value, children: &HashMap<String, Vec<Value>>, depth: usize) {
        if depth > 6 { return; }
        let id = node.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string();
        let mut kids = children.get(&id).cloned().unwrap_or_default();
        for kid in &mut kids { attach(kid, children, depth + 1); }
        node["children"] = json!(kids);
    }
    for root in &mut roots { attach(root, &children, 0); }
    json!({ "roots": roots, "total": sessions.len() })
}

pub async fn orchestration_tree() -> Value {
    tree_from(&sessions().await)
}

fn token_scan(dir: &Path, limit: usize) -> Option<(u64, u64)> {
    fn files(p: &Path, out: &mut Vec<PathBuf>, depth: usize, limit: usize) {
        if depth > 5 || out.len() >= limit { return; }
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                if out.len() >= limit { break; }
                let path = e.path();
                if path.is_dir() { files(&path, out, depth + 1, limit); }
                else if path.extension().and_then(|x| x.to_str()) == Some("jsonl") { out.push(path); }
            }
        }
    }
    let mut list = Vec::new();
    files(dir, &mut list, 0, limit);
    list.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    list.reverse();
    let mut total = 0u64;
    let mut context = 0u64;
    for file in list {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for line in text.lines().rev().take(12) {
            let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
            let usage = record.get("usage").or_else(|| record.get("tokens")).or_else(|| {
                record.get("info").and_then(|i| i.get("total_token_usage"))
            });
            let Some(usage) = usage else { continue };
            let input = usage.get("input_tokens").or_else(|| usage.get("input")).and_then(Value::as_u64).unwrap_or(0);
            let cached = usage.get("cache_read_input_tokens").or_else(|| usage.get("cached_input_tokens")).and_then(Value::as_u64).unwrap_or(0);
            let output = usage.get("output_tokens").or_else(|| usage.get("output")).and_then(Value::as_u64).unwrap_or(0);
            let reasoning = usage.get("reasoning_output_tokens").and_then(Value::as_u64).unwrap_or(0);
            total += input + cached + output + reasoning;
            context = context.max(input + cached);
        }
    }
    (total > 0 || context > 0).then_some((total, context))
}

/// All installed/active services with the token and context figures the
/// panel draws as bars. OpenCode is read from its live API; Claude/Codex are
/// read from their transcripts when those tools are installed.
pub async fn limits() -> Value {
    let sessions = sessions().await;
    let services = services().await;
    let list = services.as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    let mut total_tokens = 0u64;
    let mut total_sessions = 0usize;
    let mut active = 0usize;
    for service in list {
        let id = service.get("id").and_then(Value::as_str).unwrap_or("");
        if service.get("active").and_then(Value::as_bool).unwrap_or(false) { active += 1; }
        let mine: Vec<&Value> = sessions.iter().filter(|s| {
            s.get("tool").and_then(Value::as_str) == Some(id)
        }).collect();
        let session_count = mine.len().max(service.get("sessions").and_then(Value::as_u64).unwrap_or(0) as usize);
        total_sessions += session_count;
        let mut used: u64 = mine.iter().filter_map(|s| s.get("tokens").and_then(Value::as_u64)).sum();
        let mut context_used = mine.iter().filter_map(|s| s.get("contextUsed").and_then(Value::as_u64)).max().unwrap_or(0);
        let mut window = mine.iter().filter_map(|s| s.get("contextWindow").and_then(Value::as_u64)).max().unwrap_or(0);
        let mut source = if id == "opencode" { "OpenCode API" } else { "sesiones locales" };
        if id == "claude" || id == "codex" {
            if let Some(dir) = definitions().into_iter().find(|d| d.id == id).and_then(|d| d.session_dir) {
                if let Some((tokens, context)) = token_scan(&dir, 80) {
                    used = used.max(tokens);
                    context_used = context_used.max(context);
                    window = window.max(200_000);
                    source = "transcripciones locales";
                }
            }
        }
        if window == 0 && !mine.is_empty() {
            window = 200_000;
        }
        let pct = if window > 0 && context_used > 0 {
            (context_used as f64 * 100.0 / window as f64).min(100.0)
        } else {
            -1.0
        };
        total_tokens += used;
        let installed = service.get("installed").and_then(Value::as_bool).unwrap_or(false);
        let active_now = service.get("active").and_then(Value::as_bool).unwrap_or(false);
        let detail = if pct >= 0.0 {
            format!("{:.1}k / {:.0}k tokens de contexto", context_used as f64 / 1000.0, window as f64 / 1000.0)
        } else if installed {
            "Sin telemetría de contexto".to_string()
        } else {
            "No instalado".to_string()
        };
        out.push(json!({
            "id": id,
            "name": service.get("name"),
            "installed": installed,
            "active": active_now,
            "sessions": session_count,
            "model": service.get("model"),
            "plan": service.get("plan"),
            "usedTokens": used,
            "contextUsed": context_used,
            "contextWindow": window,
            "contextPct": pct,
            "remainingPct": if pct >= 0.0 { (100.0 - pct).max(0.0) } else { -1.0 },
            "source": source,
            "detail": detail,
            "status": service.get("status"),
        }));
    }
    json!({
        "updatedAt": now_ms(),
        "totals": {
            "tokens": total_tokens,
            "sessions": total_sessions,
            "active": active,
        },
        "services": out
    })
}
