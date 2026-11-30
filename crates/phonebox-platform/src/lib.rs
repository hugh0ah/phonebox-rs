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
    pub playing: bool,
    pub pos_ms: u64,
    pub dur_ms: u64,
}

impl MediaState {
    pub fn to_json(&self) -> Value {
        json!({
            "app": self.app, "title": self.title, "artist": self.artist,
            "playing": self.playing, "posMs": self.pos_ms, "durMs": self.dur_ms
        })
    }
}

#[derive(Clone, Debug)]
pub enum MediaAction { PlayPause, Next, Prev, Stop }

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

pub async fn system_snapshot() -> SystemSnapshot { imp::system_snapshot().await }
pub async fn processes() -> Vec<ProcessInfo> { imp::processes().await }
pub async fn kill_process(pid: u32) -> bool { imp::kill_process(pid).await }
pub async fn audio_state() -> AudioState { imp::audio_state().await }
pub async fn set_volume(percent: u32) -> bool { imp::set_volume(percent).await }
pub async fn set_muted(muted: bool) -> bool { imp::set_muted(muted).await }
pub async fn media_state() -> MediaState { imp::media_state().await }
pub async fn media_control(action: MediaAction) -> bool { imp::media_control(action).await }
pub async fn run_deck_action(action: DeckAction) -> bool { imp::run_deck_action(action).await }
pub async fn focus_process(pid: u32) -> bool { imp::focus_process(pid).await }

pub async fn run_command(program: &str, args: &[&str]) -> String {
    use tokio::process::Command;
    match Command::new(program).args(args).output().await {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(_) => String::new(),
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
        source: Some("nvidia-smi+windows".into()),
        integrated: false,
        hot_spot: None,
        mem_temp: None,
        mem_clock: f(10),
        shared_used: None,
        shared_total: None,
        power_pct: power.zip(power_limit).map(|(w, l)| if l > 0.0 { w * 100.0 / l } else { 0.0 }),
        fan_rpm: None,
        temp_max: None,
        driver: p.get(11).map(|s| s.to_string()),
    })
}
