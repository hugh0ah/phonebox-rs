//! Cross-platform hardware, audio, media and Control Deck actions.
//!
//! Windows uses native/PowerShell interfaces, Linux uses /proc, sysfs,
//! wpctl/pactl, playerctl and xdotool/wtype. All functions are safe to call
//! from an async runtime: blocking probing is kept short and subprocesses are
//! spawned through tokio.

use serde_json::json;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub name: String,
    pub used_gb: f64,
    pub total_gb: f64,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub cpu: f64,
    pub cpu_name: String,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub gpu_name: String,
    pub gpu_util: f64,
    pub disks: Vec<DiskInfo>,
    pub net_down_bps: u64,
    pub net_up_bps: u64,
    pub uptime_sec: u64,
}

impl SystemSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "cpu": self.cpu,
            "cpuName": self.cpu_name,
            "ramUsedGb": self.ram_used_gb,
            "ramTotalGb": self.ram_total_gb,
            "gpu": if self.gpu_name.is_empty() { Value::Null } else {
                json!({ "name": self.gpu_name, "util": self.gpu_util })
            },
            "gpus": if self.gpu_name.is_empty() { json!([]) } else {
                json!([{ "name": self.gpu_name, "util": self.gpu_util }])
            },
            "disks": self.disks.iter().map(|d| json!({
                "name": d.name, "usedGb": d.used_gb, "totalGb": d.total_gb
            })).collect::<Vec<_>>(),
            "netDownBps": self.net_down_bps,
            "netUpBps": self.net_up_bps,
            "uptimeSec": self.uptime_sec,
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
pub enum MediaAction {
    PlayPause,
    Next,
    Prev,
    Stop,
}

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

pub async fn run_command(program: &str, args: &[&str]) -> String {
    use tokio::process::Command;
    match Command::new(program).args(args).output().await {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}
