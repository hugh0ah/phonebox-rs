//! PhoneBox agent rewritten in Rust.
//! Wire-compatible with the original .NET agent: same settings UI, same panel
//! assets, same adb reverse flow and TLS certificate pinning.

use axum::extract::{Path, Request, State};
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
use phonebox_platform::{self as platform, DeckAction, MediaAction, ProcessInfo};
use phonebox_security::{self as security, AgentCertificate, AGENT_VERSION};
use serde_json::{json, Value};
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
    usb_key: Arc<Mutex<Option<String>>>,
    devices: Arc<Mutex<Vec<Device>>>,
    pairing: Arc<Pairing>,
    pc_cache: Arc<Mutex<Value>>,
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
        [(header::CONTENT_TYPE, content_type)],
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

async fn get_config(State(s): State<AppState>) -> Json<Value> {
    Json(s.config.get())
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

async fn get_state(State(s): State<AppState>) -> Json<Value> {
    let cfg = s.config.get();
    Json(json!({
        "update": Value::Null,
        "ts": now_ms(),
        "host": std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_default(),
        "os": std::env::consts::OS,
        "cfgVersion": s.config.version(),
        "pushVersion": now_ms(),
        "evSeq": 0,
        "events": [],
        "pc": pc_snapshot().await,
        "media": { "app": "", "title": "", "artist": "", "playing": false, "posMs": 0, "durMs": 0 },
        "audio": { "volume": 0, "muted": false, "canControl": false },
        "ping": { "host": get_str(&cfg, "ping", "host", "1.1.1.1"), "ms": Value::Null, "avgMs": Value::Null, "lossPct": 0 },
        "rules": [],
        "rulesPaused": false,
        "privacy": {},
        "obs": { "connected": false },
        "toggles": [],
        "cycles": [],
        "phoneMic": { "active": false },
    }))
}

async fn read_opencode_sessions() -> Vec<Value> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let path = std::path::Path::new(&home).join(".local/state/opencode/service.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let Ok(service) = serde_json::from_str::<Value>(&text) else {
        return vec![];
    };
    let (Some(url), Some(password)) = (
        service.get("url").and_then(Value::as_str),
        service.get("password").and_then(Value::as_str),
    ) else {
        return vec![];
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok();
    let Some(client) = client else { return vec![] };
    let Ok(res) = client
        .get(format!("{url}/api/session"))
        .basic_auth("opencode", Some(password))
        .send()
        .await
    else {
        return vec![];
    };
    let Ok(body) = res.json::<Value>().await else {
        return vec![];
    };
    let Some(items) = body.get("data").and_then(Value::as_array) else {
        return vec![];
    };
    let cutoff = now_ms() - 3 * 3600_000;
    let mut out = Vec::new();
    for item in items {
        let updated = item
            .get("time")
            .and_then(|t| t.get("updated"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if updated < cutoff {
            continue;
        }
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let title = item.get("title").and_then(Value::as_str).unwrap_or("");
        let directory = item
            .get("location")
            .and_then(|l| l.get("directory"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let model = item
            .get("model")
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let tokens = item.get("tokens").and_then(Value::as_object);
        let total = tokens
            .map(|t| {
                t.get("input").and_then(Value::as_u64).unwrap_or(0)
                    + t.get("output").and_then(Value::as_u64).unwrap_or(0)
                    + t.get("reasoning").and_then(Value::as_u64).unwrap_or(0)
                    + t.get("cache")
                        .and_then(|c| c.get("read"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
            })
            .unwrap_or(0);
        out.push(json!({
            "id": format!("opencode:{id}"),
            "tool": "opencode",
            "name": title,
            "title": title,
            "project": std::path::Path::new(directory).file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "status": if item.get("outcome").and_then(Value::as_str) == Some("succeeded") { "done" } else { "busy" },
            "since": updated,
            "startedAt": item.get("time").and_then(|t| t.get("created")).and_then(Value::as_i64).unwrap_or(updated),
            "model": model,
            "totalTokens": total,
        }));
    }
    out.sort_by(|a, b| {
        b.get("since")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .cmp(&a.get("since").and_then(Value::as_i64).unwrap_or(0))
    });
    out.truncate(50);
    out
}

async fn get_work() -> Json<Value> {
    Json(json!({ "sessions": read_opencode_sessions().await, "github": [] }))
}

async fn stream(
    State(s): State<AppState>,
) -> Sse<
    impl tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>,
> {
    let cfg = s.config.clone();
    let cache = s.pc_cache.clone();
    let stream =
        tokio_stream::wrappers::IntervalStream::new(tokio::time::interval(Duration::from_secs(1)))
            .map(move |_| {
                let body = json!({
                    "ts": now_ms(),
                    "cfgVersion": cfg.version(),
                    "pc": cache.lock().unwrap().clone()
                });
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

async fn require_usb(key: Arc<Mutex<Option<String>>>, req: Request, next: Next) -> Response {
    let method = req.method().as_str();
    let path = req.uri().path().to_string();
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !origin.is_empty() || !lan::allowed_over_usb(method, &path) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let expected = key.lock().unwrap().clone();
    let auth = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if expected.as_deref().map(|e| lan::bearer(auth, e)).unwrap_or(false) {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

async fn get_media() -> Json<Value> {
    Json(platform::media_state().await.to_json())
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
    let action = if cmd.starts_with("http") || cmd.starts_with("ms-settings:") {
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

fn api_routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(get_settings).put(put_settings))
        .route("/config", get(get_config))
        .route("/catalog", get(get_catalog))
        .route("/info", get(get_info))
        .route("/phones", get(get_phones))
        .route("/state", get(get_state))
        .route("/work", get(get_work))
        .route("/lan", get(get_lan))
        .route("/stream", get(stream))
        .route("/pair/status", get(pair_status))
        .route("/pair/start", post(pair_start))
        .route("/pair/claim", post(pair_claim))
        .route("/pair", get(pair_status))
        .route("/media", get(get_media))
        .route("/volume", get(get_volume).put(put_volume))
        .route("/procs", get(get_procs))
        .route("/procs/:pid", axum::routing::delete(kill_proc))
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
        .route("/favicon.ico", get(favicon))
        .route("/panel/*name", get(panel))
        .merge(api_router())
}

fn phone_router(key: Arc<Mutex<Option<String>>>) -> Router<AppState> {
    Router::new()
        .route("/favicon.ico", get(favicon))
        .route("/panel/*name", get(panel))
        .merge(api_router())
        .layer(middleware::from_fn(move |req, next| {
            let key = key.clone();
            async move { require_usb(key, req, next).await }
        }))
}

async fn usb_loop(state: AppState, usb_port: u16) {
    let mut opened = false;
    loop {
        let devices = adb::devices().await;
        *state.devices.lock().unwrap() = devices.clone();
        if let Some(d) = devices.first() {
            let serial = &d.serial;
            adb::ensure_reverse(serial, 8765, usb_port).await;
            let owns_provider = adb::dumpsys_package(serial).await.contains(adb::APK_PACKAGE);
            if owns_provider {
            if let Some(key) = adb::read_usb_key(serial).await {
                *state.usb_key.lock().unwrap() = Some(key);
                adb::pin_certificate(serial, &state.cert.fingerprint).await;
            }
            }
            if adb::is_installed(serial).await {
                if !opened {
                    adb::wake_and_open(serial).await;
                    opened = true;
                }
                adb::keep_awake(serial, true).await;
            }
        } else {
            opened = false;
            state.usb_key.lock().unwrap().take();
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

    let state = AppState {
        config: config.clone(),
        cert: cert.clone(),
        usb_key: Arc::new(Mutex::new(None)),
        devices: Arc::new(Mutex::new(Vec::new())),
        pairing,
        pc_cache: Arc::new(Mutex::new(json!({}))),
        adb_path,
    };

    tokio::spawn(usb_loop(state.clone(), usb_port));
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
    let phone = phone_router(state.usb_key.clone()).with_state(state.clone());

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
