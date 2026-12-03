//! PhoneBox agent rewritten in Rust.
//! Wire-compatible with the original .NET agent: same settings UI, same panel
//! assets, same adb reverse flow and TLS certificate pinning.

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use clap::Parser;
use include_dir::{include_dir, Dir};
use phonebox_adb::{self as adb, Device};
use phonebox_config::{get_bool, get_str, get_u64, ConfigStore};
use phonebox_lan::{self as lan, Access, LanConfig, Pairing};
use phonebox_ai as ai;
use phonebox_platform::{self as platform, DeckAction, MediaAction, ProcessInfo};
use phonebox_security::{self as security, AgentCertificate, AGENT_VERSION};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::sleep;
use tokio_stream::StreamExt;

static ASSETS: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets");
static WWW: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets/www");

#[derive(Parser, Debug)]
struct Args {
    #[arg(long)]
    config: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = 8765)]
    port: u16,
    #[arg(long)]
    usb_port: Option<u16>,
    #[arg(long)]
    print_install_dir: bool,
}

#[derive(Clone)]
struct AppState {
    config: Arc<ConfigStore>,
    cert: AgentCertificate,
    usb_keys: Arc<Mutex<HashMap<String, String>>>,
    usb_unknown_key: Arc<AtomicBool>,
    usb_opened: Arc<Mutex<HashSet<String>>>,
    usb_awake: Arc<Mutex<HashSet<String>>>,
    devices: Arc<Mutex<Vec<Device>>>,
    pairing: Arc<Pairing>,
    pc_cache: Arc<Mutex<Value>>,
    lyrics_cache: Arc<Mutex<std::collections::HashMap<String, Value>>>,
    spotify_verifier: Arc<Mutex<String>>,
    adb_path: Option<std::path::PathBuf>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn mime(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn file_response(bytes: &[u8], content_type: &str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
            (header::PRAGMA, "no-cache"),
            (header::EXPIRES, "0"),
        ],
        bytes.to_vec(),
    )
        .into_response()
}

async fn index() -> Response {
    match ASSETS.get_file("settings.html") {
        Some(f) => file_response(f.contents(), "text/html; charset=utf-8"),
        None => (StatusCode::NOT_FOUND, "settings.html missing").into_response(),
    }
}

async fn panel(Path(name): Path<String>) -> Response {
    if name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    match WWW.get_file(&name) {
        Some(f) => file_response(f.contents(), mime(&name)),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn modern() -> Response {
    match WWW.get_file("modern.html") {
        Some(f) => file_response(f.contents(), "text/html; charset=utf-8"),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn favicon() -> Response {
    match ASSETS.get_file("phonebox.ico") {
        Some(f) => file_response(f.contents(), "image/x-icon"),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_settings(State(s): State<AppState>) -> Response {
    let version = s.config.version();
    let mut response = Json(s.config.get()).into_response();
    if let Ok(value) = axum::http::HeaderValue::from_str(&version) {
        response.headers_mut().insert("x-config-version", value);
    }
    response
}

async fn put_settings(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(value): Json<Value>,
) -> Response {
    if !value.is_object() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let expected = headers
        .get("x-config-version")
        .and_then(|v| v.to_str().ok());
    match s.config.put(value, expected) {
        Ok(version) => Json(json!({ "version": version })).into_response(),
        Err(_) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": phonebox_config::CONFLICT_MESSAGE })),
        )
            .into_response(),
    }
}

async fn get_config(State(s): State<AppState>) -> Response {
    let version = s.config.version();
    let mut response = Json(s.config.get()).into_response();
    if let Ok(value) = axum::http::HeaderValue::from_str(&version) {
        response.headers_mut().insert("x-config-version", value);
    }
    response
}

/// Exact replacement used by the Control Deck tree editor: the payload is the
/// complete document, so deleting a key here really deletes it.
async fn put_config(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(value): Json<Value>,
) -> Response {
    if !value.is_object() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let expected = headers
        .get("x-config-version")
        .and_then(|v| v.to_str().ok());
    match s.config.replace(value, expected) {
        Ok(version) => Json(json!({ "version": version })).into_response(),
        Err(_) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": phonebox_config::CONFLICT_MESSAGE })),
        )
            .into_response(),
    }
}

async fn get_catalog() -> Response {
    match ASSETS.get_file("widgets.json") {
        Some(f) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            f.contents().to_vec(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_lan(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    let port = get_u64(&cfg, "lan", "port", 8766);
    let enabled = get_bool(&cfg, "lan", "enabled", false);
    Json(
        json!({ "enabled": enabled, "port": port, "addresses": [], "fingerprint": s.cert.fingerprint }),
    )
}

async fn get_info(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    let devices = s.devices.lock().unwrap().clone();
    let serials: Vec<String> = devices.iter().map(|d| d.serial.clone()).collect();
    Json(json!({
        "version": AGENT_VERSION,
        "os": std::env::consts::OS,
        "sensors": { "lhm": "unavailable" },
        "configPath": s.config.path().to_string_lossy(),
        "adb": s.adb_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "connected": !serials.is_empty(),
        "via": if serials.is_empty() { Value::Null } else { json!("USB") },
        "devices": serials,
        "appMissing": [],
        "usbProblem": Value::Null,
        "webviewProblem": Value::Null,
        "bridgeRefused": false,
        "lanEnabled": get_bool(&cfg, "lan", "enabled", false),
    }))
}

async fn get_phones(State(s): State<AppState>) -> Json<Value> {
    let devices = s.devices.lock().unwrap().clone();
    let phones: Vec<Value> = devices
        .iter()
        .map(|d| {
            json!({
                "id": &d.serial,
                "model": if d.model.is_empty() { "Android" } else { &d.model },
                "lastSeen": now_ms(),
                "via": "USB",
                "webView": Value::Null,
                "viewport": { "width": 780, "height": 360 },
                "webviewProblem": Value::Null,
                "name": Value::Null,
                "pages": Value::Null,
            })
        })
        .collect();
    Json(Value::Array(phones))
}

async fn pc_snapshot() -> Value {
    platform::system_snapshot().await.to_json()
}

/// The full state frame the original agent sends from `/api/state` and from
/// the live stream. The stream used to send only `pc`, which made the panel
/// replace its whole state with a partial object (ping, media, rules… gone).
fn state_body(s: &AppState, pc: Value) -> Value {
    let cfg = s.config.get();
    let media = platform::cached_media();
    let audio = platform::cached_audio();
    json!({
        "update": Value::Null,
        "ts": now_ms(),
        "host": std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_default(),
        "os": std::env::consts::OS,
        "cfgVersion": s.config.version(),
        // No push store in the Rust agent yet. Null is stable: a number that
        // differs from the panel's null makes it reload /api/push every second.
        "pushVersion": Value::Null,
        "evSeq": 0,
        "events": [],
        "pc": pc,
        "media": media.to_json(),
        "audio": audio.to_json(),
        "ping": { "host": get_str(&cfg, "ping", "host", "1.1.1.1"), "ms": Value::Null, "avgMs": Value::Null, "lossPct": 0 },
        "rules": [],
        "rulesPaused": false,
        "privacy": {},
        "obs": { "connected": false },
        "toggles": [],
        "cycles": [],
        "phoneMic": { "active": false },
    })
}

async fn get_state(State(s): State<AppState>) -> Json<Value> {
    let pc = pc_snapshot().await;
    Json(state_body(&s, pc))
}


async fn get_work() -> Json<Value> {
    let sessions = ai::sessions().await;
    Json(json!({
        "sessions": sessions,
        "tree": ai::tree_from(&sessions),
        "github": []
    }))
}

async fn get_work_services() -> Json<Value> { Json(ai::services().await) }
async fn get_work_tree() -> Json<Value> { Json(ai::orchestration_tree().await) }
async fn get_work_limits() -> Json<Value> { Json(ai::limits().await) }

/// Focus the terminal that owns a session. The panel knows the tool and the
/// session id, not the PID, so the matching process is resolved here and
/// `focus_process` walks up to its terminal window.
async fn work_focus(Json(value): Json<Value>) -> StatusCode {
    let mut pid = value.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
    let mut candidates: Vec<u32> = Vec::new();
    if pid == 0 {
        let tool = value
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let needle = match tool.as_str() {
            "antigravity" | "agy" => "agy",
            other => other,
        };
        if !needle.is_empty() {
            let processes = platform::processes().await;
            candidates = processes
                .iter()
                .filter(|p| {
                    let name = p.name.to_ascii_lowercase();
                    name.contains(needle) && !name.contains("runtime")
                })
                .map(|p| p.pid)
                .collect();
            pid = candidates.first().copied().unwrap_or(0);
        }
    }
    if pid == 0 {
        return StatusCode::NOT_FOUND;
    }
    // A tool can own several processes (Electron helpers, CLI, PTY). Try the
    // one that resolves to a window instead of failing on the first match.
    for candidate in std::iter::once(pid).chain(candidates.into_iter().filter(|p| *p != pid)) {
        if platform::focus_process(candidate).await {
            return StatusCode::NO_CONTENT;
        }
    }
    StatusCode::NOT_FOUND
}

async fn stream(
    State(s): State<AppState>,
) -> Sse<
    impl tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>,
> {
    tracing::info!("SSE client connected");
    let state = s.clone();
    let cache = s.pc_cache.clone();
    let stream =
        tokio_stream::wrappers::IntervalStream::new(tokio::time::interval(Duration::from_secs(1)))
            .map(move |_| {
                let pc = cache.lock().unwrap().clone();
                let body = state_body(&state, pc);
                Ok(axum::response::sse::Event::default()
                    .event("state")
                    .json_data(body)
                    .unwrap())
            });
    Sse::new(stream)
}

async fn pair_status() -> Json<Value> {
    Json(json!({ "claims": 0 }))
}
async fn ok() -> Json<Value> {
    Json(json!({ "ok": true }))
}
async fn no_content() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn require_usb(
    keys: Arc<Mutex<HashMap<String, String>>>,
    unknown: Arc<AtomicBool>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().as_str();
    let path = req.uri().path().to_string();
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !origin.is_empty() || !lan::allowed_over_usb(method, &path) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let auth = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    let known = {
        let keys = keys.lock().unwrap();
        keys.values().any(|key| lan::bearer(auth, key))
    };
    if known {
        next.run(req).await
    } else {
        // The app was reinstalled or its data was cleared: ask adb for the
        // new key on the next USB round instead of dropping the phone.
        unknown.store(true, Ordering::Relaxed);
        StatusCode::UNAUTHORIZED.into_response()
    }
}

async fn media_art() -> Response {
    let Some(path) = platform::media_art_path() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if bytes.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mime = if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") {
        "image/webp"
    } else {
        "application/octet-stream"
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
}

async fn get_media() -> Json<Value> {
    Json(platform::media_state().await.to_json())
}

fn spotify_linked(cfg: &Value) -> bool {
    let spotify = cfg.get("spotify");
    let access = spotify.and_then(|s| s.get("accessToken")).and_then(Value::as_str).unwrap_or("");
    let refresh = spotify.and_then(|s| s.get("refreshToken")).and_then(Value::as_str).unwrap_or("");
    !access.is_empty() || !refresh.is_empty()
}

async fn spotify_media_fallback(
    s: &AppState,
    method: reqwest::Method,
    path: &str,
) -> bool {
    let Some((status, _)) = spotify_request(s, method, path, None).await else {
        return false;
    };
    (200..300).contains(&status)
}

async fn media_play_pause(State(s): State<AppState>) -> StatusCode {
    let media = platform::cached_media();
    if !media.title.is_empty() {
        return if platform::media_control(MediaAction::PlayPause).await {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::BAD_GATEWAY
        };
    }
    if spotify_media_fallback(&s, reqwest::Method::PUT, "/me/player/play").await {
        return StatusCode::NO_CONTENT;
    }
    if platform::open_spotify().await {
        StatusCode::ACCEPTED
    } else {
        StatusCode::BAD_GATEWAY
    }
}

async fn media_next(State(s): State<AppState>) -> StatusCode {
    if platform::cached_media().title.is_empty() {
        if spotify_media_fallback(&s, reqwest::Method::POST, "/me/player/next").await {
            return StatusCode::NO_CONTENT;
        }
    }
    if platform::media_control(MediaAction::Next).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::BAD_GATEWAY
    }
}

async fn media_previous(State(s): State<AppState>) -> StatusCode {
    if platform::cached_media().title.is_empty() {
        if spotify_media_fallback(&s, reqwest::Method::POST, "/me/player/previous").await {
            return StatusCode::NO_CONTENT;
        }
    }
    if platform::media_control(MediaAction::Prev).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::BAD_GATEWAY
    }
}

async fn media_seek(State(s): State<AppState>, Json(value): Json<Value>) -> StatusCode {
    let Some(ms) = value.get("positionMs").or_else(|| value.get("posMs")).and_then(Value::as_u64) else {
        return StatusCode::BAD_REQUEST;
    };
    if platform::media_control(MediaAction::Seek(ms)).await {
        return StatusCode::NO_CONTENT;
    }
    let path = format!("/me/player/seek?position_ms={ms}");
    if spotify_media_fallback(&s, reqwest::Method::PUT, &path).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::BAD_GATEWAY
    }
}

async fn media_volume(Json(value): Json<Value>) -> Json<Value> {
    let percent = value.get("volume").and_then(Value::as_u64).unwrap_or(0) as u32;
    if let Some(muted) = value.get("muted").and_then(Value::as_bool) {
        platform::set_muted(muted).await;
    } else {
        platform::set_volume(percent).await;
    }
    // Give the helper one beat to settle before reading the level back.
    tokio::time::sleep(Duration::from_millis(80)).await;
    Json(platform::audio_state().await.to_json())
}

async fn media_shuffle(State(s): State<AppState>) -> Json<Value> {
    let media = platform::cached_media();
    let cfg = s.config.get();
    let desired = !media.shuffle;
    let helper_ok = platform::media_control(MediaAction::Shuffle(desired)).await;
    let mut api_ok = false;
    if spotify_linked(&cfg) {
        let path = format!("/me/player/shuffle?state={desired}");
        api_ok = spotify_media_fallback(&s, reqwest::Method::PUT, &path).await;
    }
    let mut patch = json!({});
    patch["spotify"]["shuffle"] = json!(desired);
    let _ = s.config.put(patch, None);
    Json(json!({ "shuffle": desired, "helper": helper_ok, "spotify": api_ok }))
}

async fn get_volume() -> Json<Value> {
    Json(platform::audio_state().await.to_json())
}

async fn put_volume(Json(value): Json<Value>) -> Json<Value> {
    let percent = value.get("volume").and_then(Value::as_u64).unwrap_or(0) as u32;
    let muted = value.get("muted").and_then(Value::as_bool);
    if let Some(m) = muted {
        platform::set_muted(m).await;
    } else {
        platform::set_volume(percent).await;
    }
    Json(platform::audio_state().await.to_json())
}

async fn get_procs() -> Json<Value> {
    let list: Vec<Value> = platform::processes().await.iter().map(ProcessInfo::to_json).collect();
    Json(json!({ "processes": list }))
}

async fn kill_proc(Path(pid): Path<u32>) -> StatusCode {
    if platform::kill_process(pid).await { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

fn profile_defaults() -> Vec<Value> {
    vec![
        json!({ "id": "gaming", "name": "Gaming", "icon": "🎮", "description": "Máximo rendimiento", "powerPlan": "high", "volume": 80, "muted": false }),
        json!({ "id": "studio", "name": "Estudio / Código", "icon": "💻", "description": "Equilibrio y concentración", "powerPlan": "balanced", "volume": 55, "muted": false }),
        json!({ "id": "night", "name": "Noche / Silencio", "icon": "🌙", "description": "Bajo consumo y silencio", "powerPlan": "saver", "volume": 20, "muted": true }),
    ]
}

/// Applies a partial profile over the defaults, ignoring unknown or invalid keys.
fn merge_profile(profile: &mut Value, patch: &Value) {
    let Some(obj) = patch.as_object() else { return };
    if let Some(v) = obj.get("name").and_then(Value::as_str) {
        profile["name"] = json!(v);
    }
    if let Some(v) = obj.get("icon").and_then(Value::as_str) {
        profile["icon"] = json!(v);
    }
    if let Some(v) = obj.get("description").and_then(Value::as_str) {
        profile["description"] = json!(v);
    }
    if let Some(v) = obj.get("powerPlan").and_then(Value::as_str) {
        profile["powerPlan"] = json!(v);
    }
    if let Some(v) = obj.get("volume") {
        let volume = v.as_u64().or_else(|| {
            v.as_f64()
                .filter(|f| *f >= 0.0 && *f <= 100.0)
                .map(|f| f as u64)
        });
        if let Some(volume) = volume.filter(|n| *n <= 100) {
            profile["volume"] = json!(volume);
        }
    }
    if let Some(v) = obj.get("muted").and_then(Value::as_bool) {
        profile["muted"] = json!(v);
    }
}

/// Resolves the three built-in profiles merged with `config.profiles`, which
/// may be either an array of partial objects or an object keyed by profile id.
fn configured_profiles(cfg: &Value) -> (Vec<Value>, bool) {
    let mut profiles = profile_defaults();
    let Some(value) = cfg.get("profiles") else {
        return (profiles, false);
    };
    let mut custom = false;
    if let Some(items) = value.as_array() {
        custom = true;
        for patch in items {
            let Some(id) = patch.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(profile) = profiles.iter_mut().find(|p| p["id"].as_str() == Some(id)) {
                merge_profile(profile, patch);
            }
        }
    } else if let Some(map) = value.as_object() {
        custom = true;
        for (id, patch) in map {
            if let Some(profile) = profiles
                .iter_mut()
                .find(|p| p["id"].as_str() == Some(id.as_str()))
            {
                merge_profile(profile, patch);
            }
        }
    }
    (profiles, custom)
}

async fn get_profiles(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    let (profiles, custom) = configured_profiles(&cfg);
    Json(json!({ "profiles": profiles, "custom": custom }))
}

async fn apply_profile(State(s): State<AppState>, Json(value): Json<Value>) -> Response {
    let id = value.get("id").and_then(Value::as_str).unwrap_or("");
    let cfg = s.config.get();
    let (profiles, _) = configured_profiles(&cfg);
    let Some(profile) = profiles.into_iter().find(|p| p["id"].as_str() == Some(id)) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Perfil desconocido" })),
        )
            .into_response();
    };
    let plan = profile["powerPlan"]
        .as_str()
        .unwrap_or("balanced")
        .to_string();
    let volume = profile["volume"].as_u64().unwrap_or(0) as u32;
    let muted = profile["muted"].as_bool().unwrap_or(false);
    let applied_plan = platform::set_power_plan(&plan).await;
    let applied_volume = platform::set_volume(volume).await;
    let applied_muted = platform::set_muted(muted).await;
    Json(json!({
        "ok": true,
        "profile": profile,
        "applied": {
            "powerPlan": applied_plan,
            "volume": applied_volume,
            "muted": applied_muted,
        },
    }))
    .into_response()
}

async fn get_processes(State(_s): State<AppState>) -> Json<Value> {
    let mut list: Vec<ProcessInfo> = platform::processes().await;
    list.sort_by(|a, b| {
        b.cpu
            .partial_cmp(&a.cpu)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.mem_mb
                    .partial_cmp(&a.mem_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    list.truncate(50);
    let count = list.len();
    let processes: Vec<Value> = list.iter().map(ProcessInfo::to_json).collect();
    Json(json!({ "processes": processes, "count": count }))
}

async fn kill_process(State(_s): State<AppState>, Json(value): Json<Value>) -> Response {
    let pid = value
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .unwrap_or(0);
    let error = if pid == 0 {
        Some("PID no válido")
    } else if pid == 4 {
        Some("No se puede cerrar un proceso del sistema")
    } else if pid < 8 {
        Some("No se puede cerrar un proceso crítico")
    } else if pid == std::process::id() {
        Some("No se puede cerrar el propio agente")
    } else {
        None
    };
    if let Some(error) = error {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response();
    }
    if platform::kill_process(pid).await {
        Json(json!({ "ok": true, "pid": pid })).into_response()
    } else {
        (
            StatusCode::CONFLICT,
            Json(json!({ "ok": false, "error": "No se pudo cerrar el proceso" })),
        )
            .into_response()
    }
}

async fn power_action(Path(action): Path<String>, State(_s): State<AppState>) -> Response {
    let ok = match action.as_str() {
        "lock" => platform::lock_workstation().await,
        "sleep" => platform::sleep_pc().await,
        "display-off" | "display_off" => platform::display_off().await,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Acción de energía desconocida" })),
            )
                .into_response();
        }
    };
    Json(json!({ "ok": ok, "action": action })).into_response()
}

async fn work_launch(State(_s): State<AppState>, Json(value): Json<Value>) -> Response {
    let tool = value
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(tool.as_str(), "opencode" | "claude" | "codex") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Herramienta no permitida" })),
        )
            .into_response();
    }
    let requested = value.get("directory").and_then(Value::as_str).unwrap_or("");
    let directory = if requested.trim().is_empty() {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default()
    } else {
        requested.to_string()
    };
    if directory.is_empty() || !std::path::Path::new(&directory).is_dir() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Directorio no válido" })),
        )
            .into_response();
    }
    if platform::launch_terminal(&directory, &tool).await {
        Json(json!({ "ok": true, "tool": tool, "directory": directory })).into_response()
    } else {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": "No se pudo abrir la terminal" })),
        )
            .into_response()
    }
}

async fn get_apps() -> Json<Value> {
    let mut apps: Vec<Value> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let script = r#"Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Filter *.lnk -Recurse -ErrorAction SilentlyContinue | Select-Object -First 80 -Property @{n='id';e={$_.BaseName}},@{n='name';e={$_.BaseName}} | ConvertTo-Json -Compress -Depth 3"#;
        if let Ok(j) = serde_json::from_str::<Value>(
            &platform::run_command("powershell", &["-NoProfile", "-Command", script]).await,
        ) {
            if let Some(arr) = j.as_array() { apps.extend(arr.iter().cloned()); }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for dir in ["/usr/share/applications", "/var/lib/snapd/desktop/applications"] {
            if let Ok(mut rd) = std::fs::read_dir(dir) {
                while let Some(Ok(e)) = rd.next() {
                    let p = e.path();
                    if p.extension().and_then(|x| x.to_str()) == Some("desktop") {
                        apps.push(json!({ "id": p.file_name().unwrap().to_string_lossy(), "name": p.file_name().unwrap().to_string_lossy() }));
                    }
                }
            }
        }
    }
    Json(json!({ "apps": apps }))
}

async fn run_shortcut(Path(id): Path<String>, State(s): State<AppState>) -> StatusCode {
    let cfg = s.config.get();
    let Some(shortcut) = cfg.get("shortcuts").and_then(Value::as_array)
        .and_then(|a| a.iter().find(|v| v.get("id").and_then(Value::as_str) == Some(id.as_str())))
    else { return StatusCode::NOT_FOUND };
    let cmd = shortcut.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "builtin:mute" {
        let muted = platform::cached_audio().muted;
        return if platform::set_muted(!muted).await { StatusCode::NO_CONTENT } else { StatusCode::BAD_REQUEST };
    }
    let action = if cmd == "builtin:lock" {
        DeckAction::Launch { cmd: "rundll32.exe".into(), args: vec!["user32.dll,LockWorkStation".into()] }
    } else if cmd == "builtin:monitor-off" {
        DeckAction::Keys { keys: "{ESC}".into() }
    } else if cmd.starts_with("http") || cmd.starts_with("ms-settings:") {
        DeckAction::Url { url: cmd.to_string() }
    } else {
        DeckAction::Launch { cmd: cmd.to_string(), args: Vec::new() }
    };
    if platform::run_deck_action(action).await { StatusCode::NO_CONTENT } else { StatusCode::BAD_REQUEST }
}

async fn control_command(Path(kind): Path<String>, Json(value): Json<Value>) -> StatusCode {
    let action = match kind.as_str() {
        "playpause" | "play" | "pause" => Some(DeckAction::Media(MediaAction::PlayPause)),
        "next" => Some(DeckAction::Media(MediaAction::Next)),
        "prev" | "previous" => Some(DeckAction::Media(MediaAction::Prev)),
        "stop" => Some(DeckAction::Media(MediaAction::Stop)),
        "volume" => value.get("volume").and_then(Value::as_u64)
            .map(|v| DeckAction::Volume { percent: v as u32 }),
        "mute" => Some(DeckAction::Mute),
        "keys" => value.get("keys").and_then(Value::as_str)
            .map(|k| DeckAction::Keys { keys: k.to_string() }),
        _ => None,
    };
    match action {
        Some(a) => {
            if platform::run_deck_action(a).await { StatusCode::NO_CONTENT } else { StatusCode::BAD_REQUEST }
        }
        None => StatusCode::NOT_FOUND,
    }
}

async fn pair_start(State(s): State<AppState>) -> Json<Value> {
    let code = s.pairing.start();
    let hosts: Vec<String> = Vec::new();
    let svg = s.pairing.qr_svg(&code, &hosts).unwrap_or_default();
    Json(json!({ "code": code, "svg": svg }))
}

async fn pair_claim(State(s): State<AppState>, Json(value): Json<Value>) -> Response {
    let code = value.get("code").and_then(Value::as_str).unwrap_or("");
    if s.pairing.claim(code) {
        let token = s.pairing.token();
        Json(json!({ "token": token })).into_response()
    } else {
        (StatusCode::FORBIDDEN, Json(json!({ "error": "invalid code" }))).into_response()
    }
}

async fn require_lan(config: Arc<ConfigStore>, req: Request, next: Next) -> Response {
    let lc = LanConfig::from(&config.get());
    let method = req.method().as_str();
    let path = req.uri().path().to_string();
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("");
    let auth = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    let query_token = req.uri().query().and_then(|q| {
        q.split('&').find_map(|p| p.strip_prefix("token="))
    });
    match lan::authorize(&lc, method, &path, origin, auth, query_token) {
        Access::Denied => StatusCode::FORBIDDEN.into_response(),
        _ => next.run(req).await,
    }
}

fn lan_router(config: Arc<ConfigStore>) -> Router<AppState> {
    api_router().layer(middleware::from_fn(move |req, next| {
        let config = config.clone();
        async move { require_lan(config, req, next).await }
    }))
}

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Access token with automatic PKCE refresh. Spotify access tokens live one
/// hour; the panel may stay open for days, so the refresh token is the real
/// credential and `tokenExpiresAt` avoids a failed call before every action.
async fn spotify_request(
    s: &AppState,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Option<(u16, Value)> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    for attempt in 0..2 {
        let cfg = s.config.get();
        let spotify = cfg.get("spotify").cloned().unwrap_or_default();
        let access = spotify.get("accessToken").and_then(Value::as_str).unwrap_or("").to_string();
        let refresh = spotify.get("refreshToken").and_then(Value::as_str).unwrap_or("").to_string();
        let client_id = spotify.get("clientId").and_then(Value::as_str).unwrap_or("").to_string();
        let expires_at = spotify.get("tokenExpiresAt").and_then(Value::as_i64).unwrap_or(0);
        let expired = expires_at > 0 && expires_at <= now_ms() + 20_000;
        let mut token = access;
        if attempt > 0 || expired || token.is_empty() {
            if refresh.is_empty() || client_id.is_empty() {
                if token.is_empty() {
                    return None;
                }
            } else {
                let res = client
                    .post("https://accounts.spotify.com/api/token")
                    .form(&[
                        ("grant_type", "refresh_token"),
                        ("refresh_token", refresh.as_str()),
                        ("client_id", client_id.as_str()),
                    ])
                    .send()
                    .await
                    .ok()?;
                if !res.status().is_success() {
                    return None;
                }
                let tokens = res.json::<Value>().await.ok()?;
                token = tokens.get("access_token").and_then(Value::as_str)?.to_string();
                let expires_in = tokens.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
                let new_refresh = tokens
                    .get("refresh_token")
                    .and_then(Value::as_str)
                    .unwrap_or(refresh.as_str())
                    .to_string();
                let mut patch = json!({});
                patch["spotify"]["accessToken"] = json!(token);
                patch["spotify"]["refreshToken"] = json!(new_refresh);
                patch["spotify"]["tokenExpiresAt"] = json!(now_ms() + expires_in * 1000);
                let _ = s.config.put(patch, None);
            }
        }
        if token.is_empty() {
            return None;
        }
        let mut request = client
            .request(method.clone(), format!("https://api.spotify.com/v1{path}"))
            .bearer_auth(token);
        if let Some(body) = &body {
            request = request.json(body);
        }
        let res = request.send().await.ok()?;
        let status = res.status().as_u16();
        if status == 401 && attempt == 0 {
            continue;
        }
        let text = res.text().await.unwrap_or_default();
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        return Some((status, value));
    }
    None
}

async fn spotify_json(
    s: &AppState,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Json<Value> {
    let linked = spotify_linked(&s.config.get());
    match spotify_request(s, method, path, body).await {
        Some((status, value)) if (200..300).contains(&status) => {
            let mut value = value;
            if let Some(object) = value.as_object_mut() {
                object.insert("linked".into(), json!(true));
            }
            Json(if value.is_object() { value } else { json!({ "linked": true, "data": value }) })
        }
        Some((status, value)) => Json(json!({
            "linked": linked,
            "error": format!("Spotify HTTP {status}"),
            "details": value
        })),
        None => Json(json!({ "linked": linked, "error": "Spotify token unavailable" })),
    }
}

fn parse_lrc(synced: &str) -> Vec<Value> {
    let mut lines = Vec::new();
    for line in synced.lines() {
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((ts, text)) = rest.split_once(']') else { continue };
        let parts: Vec<&str> = ts.split(':').collect();
        if parts.len() < 2 {
            continue;
        }
        let min = parts[0].parse::<f64>().unwrap_or(0.0);
        let sec = parts[1].parse::<f64>().unwrap_or(0.0);
        lines.push(json!({
            "timeMs": ((min * 60.0 + sec) * 1000.0) as u64,
            "text": text.trim()
        }));
    }
    lines.sort_by_key(|v| v.get("timeMs").and_then(Value::as_u64).unwrap_or(0));
    lines
}

async fn get_lyrics(
    State(s): State<AppState>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Json<Value> {
    let mut media = platform::media_state().await;
    if let Some(a) = q.get("artist") { media.artist = a.clone(); }
    if let Some(t) = q.get("title") { media.title = t.clone(); }
    let key = format!("{}|{}", media.artist.to_lowercase(), media.title.to_lowercase());
    if let Some(cached) = s.lyrics_cache.lock().unwrap().get(&key).cloned() {
        let mut cached = cached;
        if let Some(object) = cached.as_object_mut() {
            object.insert("positionMs".into(), json!(media.pos_ms));
            object.insert("durationMs".into(), json!(media.dur_ms));
        }
        return Json(cached);
    }
    let client = reqwest::Client::builder().timeout(Duration::from_secs(7)).build().ok();
    let mut result = json!({
        "artist": media.artist, "title": media.title,
        "positionMs": media.pos_ms, "durationMs": media.dur_ms,
        "lines": [], "plain": "", "synced": false, "source": "lrclib",
        "updatedAt": now_ms()
    });
    if let (Some(client), false) = (client, key.trim().is_empty() || key == "|") {
        let mut body: Option<Value> = None;
        let mut query = vec![
            ("artist", media.artist.as_str()),
            ("track_name", media.title.as_str()),
        ];
        let duration = media.dur_ms / 1000;
        let seconds = (duration > 10).then(|| duration.to_string());
        if let Some(ref seconds) = seconds {
            query.push(("duration", seconds.as_str()));
        }
        if let Ok(res) = client
            .get("https://lrclib.net/api/get")
            .query(&query)
            .header("User-Agent", format!("PhoneBox/{}", AGENT_VERSION))
            .send().await
        {
            if res.status().is_success() {
                body = res.json::<Value>().await.ok();
            }
        }
        if body.is_none() {
            let search = format!("{} {}", media.artist, media.title);
            if let Ok(res) = client
                .get("https://lrclib.net/api/search")
                .query(&[("q", search.as_str())])
                .header("User-Agent", format!("PhoneBox/{}", AGENT_VERSION))
                .send().await
            {
                if let Ok(items) = res.json::<Value>().await {
                    body = items.as_array().and_then(|a| {
                        a.iter()
                            .find(|item| item.get("syncedLyrics").and_then(Value::as_str).map(|v| !v.is_empty()).unwrap_or(false))
                            .or_else(|| a.first())
                            .cloned()
                    });
                }
            }
        }
        if let Some(body) = body {
            let synced = body.get("syncedLyrics").and_then(Value::as_str).unwrap_or("");
            let plain = body.get("plainLyrics").and_then(Value::as_str).unwrap_or("").to_string();
            let instrumental = body.get("instrumental").and_then(Value::as_bool).unwrap_or(false);
            result = json!({
                "artist": media.artist, "title": media.title,
                "positionMs": media.pos_ms, "durationMs": media.dur_ms,
                "lines": parse_lrc(synced),
                "plain": plain,
                "synced": !synced.trim().is_empty(),
                "instrumental": instrumental,
                "source": "lrclib",
                "updatedAt": now_ms()
            });
        }
    }
    if s.lyrics_cache.lock().unwrap().len() > 80 {
        s.lyrics_cache.lock().unwrap().clear();
    }
    s.lyrics_cache.lock().unwrap().insert(key, result.clone());
    Json(result)
}

async fn spotify_status(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    let spotify = cfg.get("spotify").cloned().unwrap_or_default();
    let client_id = spotify.get("clientId").and_then(Value::as_str).unwrap_or("");
    Json(json!({
        "linked": spotify_linked(&cfg),
        "configured": !client_id.is_empty(),
        "clientId": client_id,
        "expiresAt": spotify.get("tokenExpiresAt").cloned().unwrap_or(Value::Null),
        "shuffle": spotify.get("shuffle").and_then(Value::as_bool).unwrap_or(false)
    }))
}

async fn spotify_queue(State(s): State<AppState>) -> Json<Value> {
    spotify_json(&s, reqwest::Method::GET, "/me/player/queue", None).await
}

async fn spotify_playlists(State(s): State<AppState>) -> Json<Value> {
    spotify_json(&s, reqwest::Method::GET, "/me/playlists?limit=50", None).await
}

async fn spotify_play_track(State(s): State<AppState>, Json(value): Json<Value>) -> StatusCode {
    let Some(uri) = value.get("uri").and_then(Value::as_str) else {
        return StatusCode::BAD_REQUEST;
    };
    let body = json!({ "uris": [uri] });
    match spotify_request(&s, reqwest::Method::PUT, "/me/player/play", Some(body)).await {
        Some((status, _)) if (200..300).contains(&status) => StatusCode::NO_CONTENT,
        Some(_) => StatusCode::BAD_GATEWAY,
        None => StatusCode::FORBIDDEN,
    }
}

async fn spotify_play_playlist(State(s): State<AppState>, Json(value): Json<Value>) -> StatusCode {
    let Some(uri) = value.get("uri").and_then(Value::as_str) else {
        return StatusCode::BAD_REQUEST;
    };
    let body = json!({ "context_uri": uri });
    match spotify_request(&s, reqwest::Method::PUT, "/me/player/play", Some(body)).await {
        Some((status, _)) if (200..300).contains(&status) => StatusCode::NO_CONTENT,
        Some(_) => StatusCode::BAD_GATEWAY,
        None => StatusCode::FORBIDDEN,
    }
}

fn html_page(title: &str, message: &str, ok: bool) -> Response {
    let accent = if ok { "#4ade80" } else { "#f87171" };
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
         <body style=\"margin:0;background:#0b0d12;color:#e6e8ee;font:15px/1.6 system-ui;display:grid;place-items:center;height:100vh\">\
         <div style=\"max-width:520px;padding:32px;border:1px solid #232733;border-radius:16px;background:#11141c;text-align:center\">\
         <div style=\"width:48px;height:48px;border-radius:14px;margin:0 auto 16px;background:{accent}22;color:{accent};display:grid;place-items:center;font-size:24px\">&#10003;</div>\
         <h1 style=\"margin:0 0 8px;font-size:20px\">{title}</h1><p style=\"margin:0 0 24px;color:#98a0b3\">{message}</p>\
         <a href=\"/\" style=\"display:inline-block;padding:10px 18px;border-radius:10px;background:#e6e8ee;color:#0b0d12;text-decoration:none;font-weight:600\">Volver al panel</a>\
         </div></body>"
    );
    (
        if ok { StatusCode::OK } else { StatusCode::BAD_GATEWAY },
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn spotify_auth_start(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    let Some(client_id) = cfg.get("spotify").and_then(|x| x.get("clientId")).and_then(Value::as_str).filter(|v| !v.is_empty()) else {
        return Json(json!({
            "error": "Configura primero el Client ID de Spotify en Ajustes.",
            "url": ""
        }));
    };
    use sha2::{Digest, Sha256};
    let verifier = security::random_token(32);
    *s.spotify_verifier.lock().unwrap() = verifier.clone();
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let scope = "user-read-playback-state%20user-modify-playback-state%20playlist-read-private%20playlist-read-collaborative%20user-read-currently-playing";
    let url = format!(
        "https://accounts.spotify.com/authorize?response_type=code&client_id={}&scope={}&redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Fapi%2Fmedia%2Fspotify%2Fcallback&code_challenge_method=S256&code_challenge={}&state=phonebox",
        client_id, scope, challenge
    );
    Json(json!({ "url": url, "redirectUri": "http://127.0.0.1:8765/api/media/spotify/callback" }))
}

async fn spotify_callback(State(s): State<AppState>, Query(q): Query<std::collections::HashMap<String, String>>) -> Response {
    if let Some(error) = q.get("error") {
        return html_page("No se pudo vincular Spotify", error, false);
    }
    let Some(code) = q.get("code") else {
        return html_page("Falta el código", "Spotify no devolvió el parámetro code.", false);
    };
    let cfg = s.config.get();
    let Some(client_id) = cfg.get("spotify").and_then(|x| x.get("clientId")).and_then(Value::as_str).filter(|v| !v.is_empty()) else {
        return html_page("Falta el Client ID", "Guarda tu Client ID de Spotify en el panel y vuelve a intentarlo.", false);
    };
    let verifier = s.spotify_verifier.lock().unwrap().clone();
    if verifier.is_empty() {
        return html_page("Sesión caducada", "Inicia de nuevo la vinculación desde el panel.", false);
    }
    let client = reqwest::Client::new();
    let res = client.post("https://accounts.spotify.com/api/token")
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", "http://127.0.0.1:8765/api/media/spotify/callback"),
            ("client_id", client_id),
            ("code_verifier", verifier.as_str()),
        ]).send().await;
    match res {
        Ok(r) if r.status().is_success() => {
            if let Ok(tokens) = r.json::<Value>().await {
                let expires_in = tokens.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
                let mut patch = json!({});
                patch["spotify"]["accessToken"] = tokens.get("access_token").cloned().unwrap_or(json!(""));
                patch["spotify"]["refreshToken"] = tokens.get("refresh_token").cloned().unwrap_or(json!(""));
                patch["spotify"]["tokenExpiresAt"] = json!(now_ms() + expires_in * 1000);
                let _ = s.config.put(patch, None);
                *s.spotify_verifier.lock().unwrap() = String::new();
                return html_page("Spotify vinculado", "La cola y las playlists ya están disponibles en la vista Música.", true);
            }
            html_page("Respuesta inválida", "Spotify no devolvió los tokens esperados.", false)
        }
        Ok(r) => html_page("Spotify rechazó el código", &format!("HTTP {}", r.status()), false),
        Err(e) => html_page("Sin conexión con Spotify", &e.to_string(), false),
    }
}

fn api_routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(get_settings).put(put_settings))
        .route("/config", get(get_config).put(put_config))
        .route("/catalog", get(get_catalog))
        .route("/info", get(get_info))
        .route("/phones", get(get_phones))
        .route("/state", get(get_state))
        .route("/work", get(get_work))
        .route("/work/services", get(get_work_services))
        .route("/work/tree", get(get_work_tree))
        .route("/work/limits", get(get_work_limits))
        .route("/work/focus", post(work_focus))
        .route("/lan", get(get_lan))
        .route("/stream", get(stream))
        .route("/pair/status", get(pair_status))
        .route("/pair/start", post(pair_start))
        .route("/pair/claim", post(pair_claim))
        .route("/pair", get(pair_status))
        .route("/media", get(get_media))
        .route("/media/art", get(media_art))
        .route("/media/lyrics", get(get_lyrics))
        .route("/media/play-pause", post(media_play_pause))
        .route("/media/next", post(media_next))
        .route("/media/previous", post(media_previous))
        .route("/media/shuffle", post(media_shuffle))
        .route("/media/seek", post(media_seek))
        .route("/media/volume", post(media_volume))
        .route("/media/spotify/status", get(spotify_status))
        .route("/media/spotify/shuffle", post(media_shuffle))
        .route("/media/spotify/queue", get(spotify_queue))
        .route("/media/spotify/playlists", get(spotify_playlists))
        .route("/media/spotify/play-track", post(spotify_play_track))
        .route("/media/spotify/play-playlist", post(spotify_play_playlist))
        .route("/media/spotify/auth/start", get(spotify_auth_start))
        .route("/media/spotify/callback", get(spotify_callback))
        .route("/volume", get(get_volume).put(put_volume))
        .route("/procs", get(get_procs))
        .route("/procs/:pid", axum::routing::delete(kill_proc))
        .route("/profiles", get(get_profiles))
        .route("/profiles/apply", post(apply_profile))
        .route("/processes", get(get_processes))
        .route("/processes/kill", post(kill_process))
        .route("/power/:action", post(power_action))
        .route("/work/launch", post(work_launch))
        .route("/apps", get(get_apps))
        .route("/run/:id", post(run_shortcut))
        .route("/controls/command/:kind", post(control_command))
        .route("/update/check", get(ok))
        .route("/restart", post(ok))
        .route("/refresh", post(ok))
        .route("/notify", post(ok))
        .route("/push/:key", post(ok).put(ok))
        .route("/goto/:page", post(no_content))
        .route("/goto/next", post(no_content))
        .route("/goto/prev", post(no_content))
        .route("/controls/state", get(ok))
        .route("/controls/levels", get(ok))
}

async fn json_charset(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let needs_charset = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("application/json"))
        .unwrap_or(false);
    if needs_charset {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json; charset=utf-8"),
        );
    }
    response
}

fn api_router() -> Router<AppState> {
    // The browser preview calls /agent/api/*; the phone calls /api/*.
    Router::new()
        .nest("/api", api_routes())
        .nest("/agent/api", api_routes())
        .layer(middleware::from_fn(json_charset))
}

fn local_router() -> Router<AppState> {
    Router::new()
        .route("/", get(index))
        .route("/modern", get(modern))
        .route("/favicon.ico", get(favicon))
        .route("/panel/*name", get(panel))
        .merge(api_router())
}

fn phone_router(
    keys: Arc<Mutex<HashMap<String, String>>>,
    unknown: Arc<AtomicBool>,
) -> Router<AppState> {
    Router::new()
        .route("/favicon.ico", get(favicon))
        .route("/panel/*name", get(panel))
        .merge(api_router())
        .layer(middleware::from_fn(move |req, next| {
            let keys = keys.clone();
            let unknown = unknown.clone();
            async move { require_usb(keys, unknown, req, next).await }
        }))
}

async fn usb_loop(state: AppState, usb_port: u16) {
    let mut empty_polls = 0u32;
    // Android API level per phone, asked once; and the transport id on which
    // the reverse rule was last set on Android 5/6 (see below).
    let mut sdks: HashMap<String, u32> = HashMap::new();
    let mut legacy_rules: HashMap<String, Option<u32>> = HashMap::new();
    loop {
        match adb::try_devices().await {
            Ok(devices) => {
                if devices.is_empty() {
                    empty_polls += 1;
                    // adb answered and nothing is attached: a phone plugged
                    // back in must be woken and opened again. Keys stay for
                    // one more answer (the adb server may still be
                    // re-enumerating), but the wake state does not wait.
                    state.usb_opened.lock().unwrap().clear();
                    state.usb_awake.lock().unwrap().clear();
                } else {
                    empty_polls = 0;
                }
                // One failed `adb devices` must not wipe the key and turn
                // the phone's next request into a 401. Only a successful
                // list that stays empty for two rounds forgets the phone.
                if !devices.is_empty() || empty_polls >= 2 {
                    *state.devices.lock().unwrap() = devices.clone();
                    let serials: HashSet<&str> =
                        devices.iter().map(|device| device.serial.as_str()).collect();
                    state
                        .usb_keys
                        .lock()
                        .unwrap()
                        .retain(|serial, _| serials.contains(serial.as_str()));
                    state
                        .usb_opened
                        .lock()
                        .unwrap()
                        .retain(|serial| serials.contains(serial.as_str()));
                    state
                        .usb_awake
                        .lock()
                        .unwrap()
                        .retain(|serial| serials.contains(serial.as_str()));
                    sdks.retain(|serial, _| serials.contains(serial.as_str()));
                    legacy_rules.retain(|serial, _| serials.contains(serial.as_str()));
                }

                // A request arrived with a key we do not know (the app was
                // reinstalled, its data cleared): read it again this round.
                // Asked only when adb answered, so a failed round keeps the
                // request for the next one instead of swallowing it.
                let refresh_keys = state.usb_unknown_key.swap(false, Ordering::Relaxed);
                for device in &devices {
                    let serial = device.serial.as_str();
                    let installed = adb::is_installed(serial).await;
                    if !installed {
                        // Do not forget the key here: is_installed() also
                        // returns false when adb itself hiccups.
                        tracing::debug!("{serial}: PhoneBox app not installed");
                        continue;
                    }

                    let sdk = match sdks.get(serial).copied() {
                        Some(sdk) => Some(sdk),
                        None => adb::sdk_level(serial).await.map(|sdk| {
                            sdks.insert(serial.to_string(), sdk);
                            sdk
                        }),
                    };
                    let Some(sdk) = sdk else {
                        tracing::debug!("{serial}: could not read the Android version");
                        continue;
                    };
                    let reverse_ready = if sdk <= 23 {
                        // adbd on Android 5/6 answers "reverse --list" with a
                        // protocol fault and adb re-attaches the phone, so
                        // remember the rule and only set it again when the
                        // connection (its transport id) changes.
                        let transport = device.transport_id;
                        if legacy_rules.get(serial) == Some(&transport) {
                            true
                        } else if adb::add_reverse(serial, 8765, usb_port).await {
                            legacy_rules.insert(serial.to_string(), transport);
                            true
                        } else {
                            false
                        }
                    } else {
                        adb::ensure_reverse(serial, 8765, usb_port).await
                    };
                    if !reverse_ready {
                        tracing::debug!("{serial}: adb reverse is not ready yet");
                        continue;
                    }

                    let has_key = state.usb_keys.lock().unwrap().contains_key(serial);
                    if !has_key || refresh_keys {
                        let dump = adb::dumpsys_package(serial).await;
                        if dump.contains(adb::APK_PACKAGE) {
                            if let Some(key) = adb::read_usb_key(serial).await {
                                adb::pin_certificate(serial, &state.cert.fingerprint).await;
                                state
                                    .usb_keys
                                    .lock()
                                    .unwrap()
                                    .insert(serial.to_string(), key);
                                tracing::info!("{serial}: USB key loaded");
                            } else {
                                tracing::warn!("{serial}: could not read the app's USB key");
                            }
                        } else {
                            tracing::warn!(
                                "{serial}: the PhoneBox app's key provider was not found"
                            );
                        }
                    }

                    let first_wake = state.usb_opened.lock().unwrap().insert(serial.to_string());
                    if first_wake {
                        adb::wake_and_open(serial).await;
                    }
                    let first_keep_awake =
                        state.usb_awake.lock().unwrap().insert(serial.to_string());
                    if first_keep_awake {
                        adb::keep_awake(serial, true).await;
                    }
                    tracing::info!("{serial}: USB ready");
                }
            }
            Err(error) => {
                // Keep the previous device list and keys: the phone is
                // still attached, adb just could not answer this round.
                empty_polls = 0;
                tracing::debug!("adb devices failed: {error}");
            }
        }
        sleep(Duration::from_secs(4)).await;
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    // reqwest and axum-server pull two rustls crypto backends; select one explicitly.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let args = Args::parse();
    if let Some(path) = &args.config {
        if let Some(parent) = path.parent() {
            if let Some(grand) = parent.parent() {
                std::env::set_var("XDG_CONFIG_HOME", grand);
            }
        }
    }
    if args.print_install_dir {
        println!("{}", std::env::current_exe()?.parent().unwrap().display());
        return Ok(());
    }

    let config = Arc::new(ConfigStore::load()?);
    // Generate LAN keys on first run, exactly as the original agent does.
    let mut cfg = config.get();
    {
        let lan_section = ConfigStore::section_mut(&mut cfg, "lan");
        if lan_section.get("token").and_then(Value::as_str).unwrap_or("").is_empty() {
            lan_section["token"] = json!(security::random_token(32));
        }
        if lan_section.get("webhookToken").and_then(Value::as_str).unwrap_or("").is_empty() {
            lan_section["webhookToken"] = json!(security::random_token(32));
        }
        if lan_section.get("port").is_none() { lan_section["port"] = json!(8766); }
        if lan_section.get("enabled").is_none() { lan_section["enabled"] = json!(false); }
    }
    let _ = config.put(cfg, None);
    let lan_config = LanConfig::from(&config.get());

    let (_, data_dir, _) = phonebox_config::paths();
    let cert = security::load_or_create(&data_dir)?;
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "phonebox".to_string());
    let pairing = Arc::new(Pairing::new(cert.fingerprint.clone(), lan_config.port, host));
    let adb_path = adb::find_adb();
    if adb_path.is_none() {
        tracing::warn!("adb not found; USB connection will be unavailable");
    }

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let usb_port = args
        .usb_port
        .unwrap_or_else(|| listener.local_addr().unwrap().port());
    drop(listener);

    // Prime the snapshot before the first stream frame: the panel then shows
    // the GPU from the very first second instead of "No GPU data".
    let initial_pc = platform::system_snapshot().await.to_json();
    let state = AppState {
        config: config.clone(),
        cert: cert.clone(),
        usb_keys: Arc::new(Mutex::new(HashMap::new())),
        usb_unknown_key: Arc::new(AtomicBool::new(false)),
        usb_opened: Arc::new(Mutex::new(HashSet::new())),
        usb_awake: Arc::new(Mutex::new(HashSet::new())),
        devices: Arc::new(Mutex::new(Vec::new())),
        pairing,
        pc_cache: Arc::new(Mutex::new(initial_pc)),
        lyrics_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
        spotify_verifier: Arc::new(Mutex::new(String::new())),
        adb_path,
    };

    tokio::spawn(usb_loop(state.clone(), usb_port));
    platform::start_watchers();
    {
        let cache = state.pc_cache.clone();
        tokio::spawn(async move {
            loop {
                *cache.lock().unwrap() = platform::system_snapshot().await.to_json();
                sleep(Duration::from_secs(1)).await;
            }
        });
    }

    tracing::info!(
        "PhoneBox agent {} ready on http://127.0.0.1:{}, phone USB port {} (config: {})",
        AGENT_VERSION,
        args.port,
        usb_port,
        config.path().display()
    );

    let local_addr = std::net::SocketAddr::from(([127, 0, 0, 1], args.port));
    let local = local_router().with_state(state.clone());
    let usb_addr = std::net::SocketAddr::from(([127, 0, 0, 1], usb_port));
    let usb_tls = axum_server::tls_rustls::RustlsConfig::from_pem(
        cert.cert_pem.clone().into_bytes(),
        cert.key_pem.clone().into_bytes(),
    )
    .await?;
    let phone = phone_router(
        state.usb_keys.clone(),
        state.usb_unknown_key.clone(),
    )
    .with_state(state.clone());

    if lan_config.enabled {
        let lan_addr = std::net::SocketAddr::from(([0, 0, 0, 0], lan_config.port));
        let lan_tls = axum_server::tls_rustls::RustlsConfig::from_pem(
            cert.cert_pem.clone().into_bytes(),
            cert.key_pem.clone().into_bytes(),
        )
        .await?;
        let lan_app = lan_router(config.clone()).with_state(state.clone());
        tokio::spawn(async move {
            if let Err(e) = axum_server::bind_rustls(lan_addr, lan_tls)
                .serve(lan_app.into_make_service()).await
            {
                tracing::warn!("LAN listener stopped: {e}");
            }
        });
        tracing::info!("LAN listener ready on https://0.0.0.0:{}", lan_config.port);
    }

    tokio::select! {
        r = axum::serve(tokio::net::TcpListener::bind(local_addr).await?, local) => r?,
        r = axum_server::bind_rustls(usb_addr, usb_tls).serve(phone.into_make_service()) => r?,
    }
    Ok(())
}
