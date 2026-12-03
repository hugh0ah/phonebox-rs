//! Cross-platform hardware, audio, media and Control Deck actions.
//!
//! The JSON shape mirrors `SystemMonitor.PcSnapshot` / `GpuInfo` from the
//! original agent, so the Android panel and settings preview need no changes.

use serde_json::{json, Value};

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub name: String,
    pub used_gb: f64,
    pub total_gb: f64,
}

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub name: String,
    pub util: Option<f64>,
    pub temp: Option<f64>,
    pub power: Option<f64>,
    pub power_limit: Option<f64>,
    pub vram_used: Option<f64>,
    pub vram_total: Option<f64>,
    pub fan: Option<f64>,
    pub clock: Option<f64>,
    pub vendor: Option<String>,
    pub source: Option<String>,
    pub integrated: bool,
    pub hot_spot: Option<f64>,
    pub mem_temp: Option<f64>,
    pub mem_clock: Option<f64>,
    pub shared_used: Option<f64>,
    pub shared_total: Option<f64>,
    pub power_pct: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub temp_max: Option<f64>,
    pub driver: Option<String>,
}

impl GpuInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "util": self.util,
            "temp": self.temp,
            "power": self.power,
            "powerLimit": self.power_limit,
            "vramUsed": self.vram_used,
            "vramTotal": self.vram_total,
            "fan": self.fan,
            "clock": self.clock,
            "vendor": self.vendor,
            "source": self.source,
            "integrated": self.integrated,
            "hotSpot": self.hot_spot,
            "memTemp": self.mem_temp,
            "memClock": self.mem_clock,
            "sharedUsed": self.shared_used,
            "sharedTotal": self.shared_total,
            "powerPct": self.power_pct,
            "fanRpm": self.fan_rpm,
            "tempMax": self.temp_max,
            "driver": self.driver,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub cpu: f64,
    pub cpu_temp: Option<f64>,
    pub cpu_power: Option<f64>,
    pub cpu_name: String,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub gpu: Option<GpuInfo>,
    pub gpus: Vec<GpuInfo>,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub disks: Vec<DiskInfo>,
    pub uptime_sec: i64,
    pub seq: i64,
    pub run_id: Option<String>,
}

impl SystemSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "cpu": self.cpu,
            "cpuTemp": self.cpu_temp,
            "cpuName": self.cpu_name,
            "ramUsedGb": self.ram_used_gb,
            "ramTotalGb": self.ram_total_gb,
            "gpu": self.gpu.as_ref().map(GpuInfo::to_json),
            "netDownBps": self.net_down_bps,
            "netUpBps": self.net_up_bps,
            "disks": self.disks.iter().map(|d| json!({
                "name": d.name, "usedGb": d.used_gb, "totalGb": d.total_gb
            })).collect::<Vec<_>>(),
            "uptimeSec": self.uptime_sec,
            "gpus": self.gpus.iter().map(GpuInfo::to_json).collect::<Vec<_>>(),
            "cpuPower": self.cpu_power,
            "seq": self.seq,
            "runId": self.run_id,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub cpu: f64,
    pub mem_mb: f64,
}

impl ProcessInfo {
    pub fn to_json(&self) -> Value {
        json!({ "pid": self.pid, "name": self.name, "cpu": self.cpu, "memMb": self.mem_mb })
    }
}

#[derive(Clone, Debug, Default)]
pub struct AudioState {
    pub volume: u32,
    pub muted: bool,
    pub can_control: bool,
}

impl AudioState {
    pub fn to_json(&self) -> Value {
        json!({ "volume": self.volume, "muted": self.muted, "canControl": self.can_control })
    }
}

#[derive(Clone, Debug, Default)]
pub struct MediaState {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub pos_ms: u64,
    pub dur_ms: u64,
    /// Cover art is cached at `%TEMP%\phonebox-media-art` on Windows and
    /// served by `/api/media/art`; `art` tells the panel whether to ask.
    pub art: bool,
    pub art_mime: String,
    pub art_url: String,
    pub art_version: u64,
    pub can_seek: bool,
    pub shuffle: bool,
    pub source: String,
    pub sampled_at: i64,
}

impl MediaState {
    pub fn to_json(&self) -> Value {
        json!({
            "app": self.app, "title": self.title, "artist": self.artist,
            "album": self.album, "playing": self.playing,
            "posMs": self.pos_ms, "durMs": self.dur_ms,
            "art": self.art, "artMime": self.art_mime,
            // The phone's media widget keys its art cache on an integer id and
            // fetches /api/art?id=…; the desktop panel uses art/artUrl instead.
            "artId": if self.art { self.art_version.max(1) as i64 } else { 0 },
            "artUrl": self.art_url,
            "artVersion": self.art_version, "canSeek": self.can_seek,
            "shuffle": self.shuffle, "source": self.source,
            "sampledAt": self.sampled_at
        })
    }
}

#[derive(Clone, Debug)]
pub enum MediaAction { PlayPause, Next, Prev, Stop, Seek(u64), Shuffle(bool) }

#[derive(Clone, Debug)]
pub enum DeckAction {
    Launch { cmd: String, args: Vec<String> },
    Url { url: String },
    Keys { keys: String },
    Media(MediaAction),
    Volume { percent: u32 },
    Mute,
    Notify { title: String, body: String },
    Webhook { url: String, body: String },
}

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "linux.rs"]
mod imp;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod imp;
#[cfg(target_os = "macos")]
#[path = "stub.rs"]
mod imp;

/// The panel only appends to its charts when `seq` changes (and clears them
/// when `runId` changes, i.e. the agent restarted), as the original agent's
/// SystemMonitor does with `Seq = ++_seq` and a per-process GUID.
fn stamp(snapshot: &mut SystemSnapshot) {
    use std::sync::atomic::{AtomicI64, Ordering};
    static SEQ: AtomicI64 = AtomicI64::new(0);
    static RUN_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    snapshot.seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    snapshot.run_id = Some(
        RUN_ID
            .get_or_init(|| {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                format!("{:x}{:x}", std::process::id(), nanos)
            })
            .clone(),
    );
}

pub async fn system_snapshot() -> SystemSnapshot {
    let mut snapshot = imp::system_snapshot().await;
    stamp(&mut snapshot);
    snapshot
}
pub async fn processes() -> Vec<ProcessInfo> { imp::processes().await }
pub async fn kill_process(pid: u32) -> bool { imp::kill_process(pid).await }
pub async fn lock_workstation() -> bool { imp::lock_workstation().await }
pub async fn display_off() -> bool { imp::display_off().await }
pub async fn sleep_pc() -> bool { imp::sleep_pc().await }
pub async fn set_power_plan(plan: &str) -> bool { imp::set_power_plan(plan).await }
/// Opens a chat/generation tool in a visible terminal rooted at `directory`.
pub async fn launch_terminal(directory: &str, command: &str) -> bool {
    imp::launch_terminal(directory, command).await
}

static MEDIA_CACHE: std::sync::Mutex<Option<MediaState>> = std::sync::Mutex::new(None);
static AUDIO_CACHE: std::sync::Mutex<Option<AudioState>> = std::sync::Mutex::new(None);

/// The last media reading, for the synchronous SSE frame builder.
pub fn cached_media() -> MediaState {
    MEDIA_CACHE.lock().unwrap().clone().unwrap_or_default()
}

/// The last audio reading, for the synchronous SSE frame builder.
pub fn cached_audio() -> AudioState {
    AUDIO_CACHE.lock().unwrap().clone().unwrap_or_default()
}

pub async fn audio_state() -> AudioState {
    let state = imp::audio_state().await;
    *AUDIO_CACHE.lock().unwrap() = Some(state.clone());
    state
}
pub async fn set_volume(percent: u32) -> bool { imp::set_volume(percent).await }
pub async fn set_muted(muted: bool) -> bool { imp::set_muted(muted).await }
pub async fn media_state() -> MediaState {
    let state = imp::media_state().await;
    *MEDIA_CACHE.lock().unwrap() = Some(state.clone());
    state
}
pub async fn media_control(action: MediaAction) -> bool { imp::media_control(action).await }
pub async fn run_deck_action(action: DeckAction) -> bool { imp::run_deck_action(action).await }
pub async fn focus_process(pid: u32) -> bool { imp::focus_process(pid).await }
pub async fn open_spotify() -> bool { imp::open_spotify().await }
pub fn media_art_path() -> Option<std::path::PathBuf> { imp::media_art_path() }

/// Keeps the media/audio caches warm for `/api/state` and `/api/stream`.
///
/// Windows also starts a small persistent helper that talks to SMTC and
/// CoreAudio: polling it is a file read, not a PowerShell start per second.
pub fn start_watchers() {
    imp::start_watchers();
    tokio::spawn(async {
        loop {
            let _ = media_state().await;
            let _ = audio_state().await;
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

pub async fn run_command(program: &str, args: &[&str]) -> String {
    run_command_timeout(program, args, std::time::Duration::from_secs(10)).await
}

/// A hung helper (a wedged nvidia-smi, a stuck nircmd) must not freeze the
/// whole snapshot loop: the process is killed when the deadline passes.
pub async fn run_command_timeout(
    program: &str,
    args: &[&str],
    timeout: std::time::Duration,
) -> String {
    use tokio::process::Command;
    let mut command = Command::new(program);
    command.args(args).kill_on_drop(true);
    match tokio::time::timeout(timeout, command.output()).await {
        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

/// Shared nvidia-smi parser for both platforms.
pub fn parse_nvidia_line(line: &str) -> Option<GpuInfo> {
    let p: Vec<&str> = line.split(',').map(str::trim).collect();
    if p.len() < 12 { return None; }
    let f = |i: usize| p.get(i).and_then(|v| v.parse::<f64>().ok());
    // index,name,util,temp,power.draw,power.limit,memory.used,memory.total,
    // fan.speed,clocks.graphics,clocks.memory,driver_version
    let power = f(4);
    let power_limit = f(5);
    Some(GpuInfo {
        name: p[1].to_string(),
        util: f(2),
        temp: f(3),
        power,
        power_limit,
        vram_used: f(6).map(|mb| mb / 1024.0),
        vram_total: f(7).map(|mb| mb / 1024.0),
        fan: f(8),
        clock: f(9),
        vendor: Some("nvidia".into()),
        source: Some("nvidia-smi".into()),
        integrated: false,
        hot_spot: None,
        mem_temp: None,
        mem_clock: f(10),
        shared_used: None,
        shared_total: None,
        power_pct: power.zip(power_limit).map(|(w, l)| if l > 0.0 { w * 100.0 / l } else { 0.0 }),
        fan_rpm: None,
        temp_max: None,
        driver: p
            .get(11)
            .filter(|value| **value != "[N/A]" && !value.is_empty())
            .map(|value| value.to_string()),
    })
}

/// Normalised adapter name used to match the same card from several sources
/// (`nvidia-smi`, the Windows counters, LibreHardwareMonitor…).
pub fn gpu_key(name: &str) -> String {
    name.to_lowercase()
        .replace("(tm)", "")
        .replace("(r)", "")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

pub fn vendor_of_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") {
        Some("nvidia".into())
    } else if lower.contains("amd") || lower.contains("radeon") {
        Some("amd".into())
    } else if lower.contains("intel") {
        Some("intel".into())
    } else {
        None
    }
}

/// Integrated graphics by name, as the original agent does: Intel's Arc
/// A/B cards are discrete, everything else Intel is integrated; AMD APUs
/// are the Radeon models that end in "Graphics" and are not RX/Pro/W.
pub fn looks_integrated(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("intel") {
        return !intel_discrete(&lower);
    }
    if lower.contains("radeon") || lower.starts_with("amd") {
        return lower.trim_end().ends_with("graphics") && !amd_discrete(&lower);
    }
    false
}

fn intel_discrete(name: &str) -> bool {
    let mut rest = name;
    while let Some(i) = rest.find("arc") {
        let mut after = rest[i + 3..].trim_start();
        if let Some(s) = after.strip_prefix("(tm)") {
            after = s.trim_start();
        }
        if let Some(s) = after.strip_prefix("pro") {
            after = s.trim_start();
        }
        let bytes = after.as_bytes();
        if bytes.len() >= 3 && (bytes[0] == b'a' || bytes[0] == b'b') {
            let digits = bytes[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if (2..=3).contains(&digits) {
                return true;
            }
        }
        rest = &rest[i + 3..];
    }
    false
}

fn amd_discrete(name: &str) -> bool {
    let tokens: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    for (i, token) in tokens.iter().enumerate() {
        if *token == "rx" {
            if let Some(next) = tokens.get(i + 1) {
                if next.len() >= 3 && next.chars().all(|c| c.is_ascii_digit()) {
                    return true;
                }
            }
        }
        if *token == "pro" {
            if let Some(next) = tokens.get(i + 1) {
                if next.starts_with('w') && next.len() >= 2 && next[1..].chars().all(|c| c.is_ascii_digit()) {
                    return true;
                }
            }
        }
        if token.starts_with('w') && token.len() >= 5 && token[1..].chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}

/// D3DKMT_ADAPTER_PERFDATACAPS.TemperatureMax is documented in tenths of a
/// degree, but the AMD driver reports whole degrees. Accept the reading that
/// lands in a plausible range.
pub fn temp_max_from_caps(raw: u32) -> Option<f64> {
    match raw {
        500..=1500 => Some(raw as f64 / 10.0),
        50..=150 => Some(raw as f64),
        _ => None,
    }
}

/// Fields of `a` win; `b` fills the gaps. A Windows adapter is allowed to
/// mark a GPU integrated even when an earlier source guessed otherwise.
pub fn merge_gpu(a: GpuInfo, b: GpuInfo) -> GpuInfo {
    let b_is_windows = b.source.as_deref() == Some("windows");
    let source = match (a.source.as_deref(), b.source.as_deref()) {
        (None, None) => None,
        (Some(s), None) => Some(s.to_string()),
        (None, Some(s)) => Some(s.to_string()),
        (Some(s), Some(t)) if s.contains(t) => Some(s.to_string()),
        (Some(s), Some(t)) => Some(format!("{s}+{t}")),
    };
    GpuInfo {
        name: a.name,
        util: a.util.or(b.util),
        temp: a.temp.or(b.temp),
        power: a.power.or(b.power),
        power_limit: a.power_limit.or(b.power_limit),
        vram_used: a.vram_used.or(b.vram_used),
        vram_total: a.vram_total.or(b.vram_total),
        fan: a.fan.or(b.fan),
        clock: a.clock.or(b.clock),
        vendor: a.vendor.or(b.vendor),
        source,
        integrated: a.integrated || (b.integrated && b_is_windows),
        hot_spot: a.hot_spot.or(b.hot_spot),
        mem_temp: a.mem_temp.or(b.mem_temp),
        mem_clock: a.mem_clock.or(b.mem_clock),
        shared_used: a.shared_used.or(b.shared_used),
        shared_total: a.shared_total.or(b.shared_total),
        power_pct: a.power_pct.or(b.power_pct),
        fan_rpm: a.fan_rpm.or(b.fan_rpm),
        temp_max: a.temp_max.or(b.temp_max),
        driver: a.driver.or(b.driver),
    }
}

/// Merges the sources (highest priority first) and puts the main GPU first:
/// discrete before integrated, then the most video memory.
pub fn compose_gpus(sources: &[Vec<GpuInfo>]) -> Vec<GpuInfo> {
    let mut list: Vec<GpuInfo> = Vec::new();
    for source in sources {
        let mut taken = vec![false; list.len()];
        for gpu in source {
            let key = gpu_key(&gpu.name);
            let found = list
                .iter()
                .enumerate()
                .find(|(i, existing)| !taken[*i] && gpu_key(&existing.name) == key)
                .map(|(i, _)| i);
            match found {
                Some(i) => {
                    taken[i] = true;
                    list[i] = merge_gpu(list[i].clone(), gpu.clone());
                }
                None => {
                    list.push(gpu.clone());
                    taken.push(true);
                }
            }
        }
    }
    let mut indexed: Vec<(usize, GpuInfo)> = list.into_iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| {
        a.integrated
            .cmp(&b.integrated)
            .then_with(|| {
                b.vram_total
                    .unwrap_or(0.0)
                    .partial_cmp(&a.vram_total.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| ia.cmp(ib))
    });
    indexed.into_iter().map(|(_, gpu)| gpu).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(name: &str, source: &str) -> GpuInfo {
        GpuInfo {
            name: name.into(),
            source: Some(source.into()),
            ..Default::default()
        }
    }

    #[test]
    fn merge_keeps_nvidia_values_and_fills_windows_fields() {
        let mut nvidia = gpu("NVIDIA GeForce RTX 4060", "nvidia-smi");
        nvidia.util = Some(12.0);
        nvidia.vram_total = Some(8.0);
        let mut windows = gpu("NVIDIA GeForce RTX 4060", "windows");
        windows.util = Some(99.0);
        windows.shared_total = Some(16.0);
        windows.power_pct = Some(42.0);
        windows.temp_max = Some(90.0);
        let merged = merge_gpu(nvidia, windows);
        assert_eq!(merged.util, Some(12.0));
        assert_eq!(merged.shared_total, Some(16.0));
        assert_eq!(merged.power_pct, Some(42.0));
        assert_eq!(merged.source.as_deref(), Some("nvidia-smi+windows"));
    }

    #[test]
    fn compose_matches_names_across_sources_and_orders_discrete_first() {
        let nvidia = vec![gpu("NVIDIA GeForce RTX 4060", "nvidia-smi")];
        let mut intel = gpu("Intel(R) UHD Graphics 770", "windows");
        intel.integrated = true;
        let mut windows_nvidia = gpu("NVIDIA GeForce RTX 4060", "windows");
        windows_nvidia.shared_total = Some(16.0);
        let list = compose_gpus(&[nvidia, vec![intel, windows_nvidia]]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "NVIDIA GeForce RTX 4060");
        assert_eq!(list[0].source.as_deref(), Some("nvidia-smi+windows"));
        assert!(list[1].integrated);
    }

    #[test]
    fn integrated_heuristic_matches_apus_and_arc() {
        assert!(looks_integrated("AMD Radeon(TM) Graphics"));
        assert!(looks_integrated("AMD Radeon 780M Graphics"));
        assert!(!looks_integrated("AMD Radeon RX 7900 XT"));
        assert!(!looks_integrated("Intel(R) Arc(TM) A770 Graphics"));
        assert!(looks_integrated("Intel(R) Arc(TM) Graphics"));
        assert!(looks_integrated("Intel(R) UHD Graphics 770"));
    }

    #[test]
    fn temp_limit_accepts_tenths_and_whole_degrees() {
        assert_eq!(temp_max_from_caps(950), Some(95.0));
        assert_eq!(temp_max_from_caps(95), Some(95.0));
        assert_eq!(temp_max_from_caps(0), None);
        assert_eq!(temp_max_from_caps(3000), None);
    }
}
