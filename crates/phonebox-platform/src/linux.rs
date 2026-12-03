use super::*;
use std::process::Stdio;
use tokio::process::Command;

fn field(path: &str, prefix: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.lines()
        .find(|l| l.starts_with(prefix))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
}

async fn cmd(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().await {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

static NET_PREV: std::sync::Mutex<Option<(std::time::Instant, u64, u64)>> = std::sync::Mutex::new(None);

fn net_rates() -> (f64, f64) {
    let (rx, tx) = net_bytes();
    let now = std::time::Instant::now();
    let mut prev = NET_PREV.lock().unwrap();
    match prev.as_ref() {
        Some((t, prx, ptx)) => {
            let dt = now.duration_since(*t).as_secs_f64();
            let result = if dt > 0.0 {
                (rx.saturating_sub(*prx) as f64 / dt, tx.saturating_sub(*ptx) as f64 / dt)
            } else { (0.0, 0.0) };
            *prev = Some((now, rx, tx));
            result
        }
        None => { *prev = Some((now, rx, tx)); (0.0, 0.0) }
    }
}

fn net_bytes() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in text.lines().skip(2) {
        let mut p = line.split_whitespace();
        if let Some(name) = p.next() {
            if name.starts_with("lo:") { continue; }
            let r = p.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let t = p.nth(7).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            rx += r; tx += t;
        }
    }
    (rx, tx)
}

fn cpu_temp() -> Option<f64> {
    for entry in std::fs::read_dir("/sys/class/thermal").ok()? {
        let Ok(e) = entry else { continue };
        if e.file_name().to_string_lossy().starts_with("thermal_zone") {
            if let Ok(t) = std::fs::read_to_string(e.path().join("temp")) {
                if let Ok(v) = t.trim().parse::<f64>() { return Some(v / 1000.0); }
            }
        }
    }
    None
}

pub(super) async fn system_snapshot() -> SystemSnapshot {
    let mut s = SystemSnapshot::default();
    let a = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let cpu_a = a.lines().next().and_then(|l| {
        let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        if v.len() >= 4 { Some((v[0] + v[1] + v[2] + v[3], v[0])) } else { None }
    });
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    let b = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let cpu_b = b.lines().next().and_then(|l| {
        let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        if v.len() >= 4 { Some((v[0] + v[1] + v[2] + v[3], v[0])) } else { None }
    });
    if let (Some((ta, ia)), Some((tb, ib))) = (cpu_a, cpu_b) {
        let dt = tb.saturating_sub(ta);
        let di = ib.saturating_sub(ia);
        s.cpu = if dt > 0 { di as f64 * 100.0 / dt as f64 } else { 0.0 };
    }
    s.cpu_name = std::fs::read_to_string("/proc/cpuinfo").ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("model name"))
            .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string())))
        .unwrap_or_default();
    let total = field("/proc/meminfo", "MemTotal:").unwrap_or(0);
    let avail = field("/proc/meminfo", "MemAvailable:").unwrap_or(0);
    s.ram_total_gb = total as f64 / 1048576.0;
    s.ram_used_gb = total.saturating_sub(avail) as f64 / 1048576.0;
    s.uptime_sec = std::fs::read_to_string("/proc/uptime").ok()
        .and_then(|t| t.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .unwrap_or(0.0) as i64;
    s.cpu_temp = cpu_temp();

    let (down, up) = net_rates();
    s.net_down_bps = down;
    s.net_up_bps = up;

    let query = "index,name,utilization.gpu,temperature.gpu,power.draw,power.limit,memory.used,memory.total,fan.speed,clocks.current.graphics,clocks.current.memory,driver_version";
    let gpu = cmd("nvidia-smi", &["--query-gpu", query, "--format=csv,noheader,nounits"]).await;
    s.gpus = gpu.lines().filter_map(super::parse_nvidia_line).collect();
    s.gpu = s.gpus.first().cloned();

    let df = cmd("df", &["-B1", "--output=size,used,target", "/"]).await;
    let lines: Vec<&str> = df.lines().collect();
    if lines.len() >= 2 {
        let v: Vec<&str> = lines[1].split_whitespace().collect();
        if v.len() >= 3 {
            s.disks.push(DiskInfo {
                name: v[2].to_string(),
                total_gb: v[0].parse::<u64>().unwrap_or(0) as f64 / 1e9,
                used_gb: v[1].parse::<u64>().unwrap_or(0) as f64 / 1e9,
            });
        }
    }
    s
}

pub(super) async fn processes() -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    let Ok(mut dir) = tokio::fs::read_dir("/proc").await else { return out };
    while let Ok(Some(entry)) = entry_async(&mut dir).await {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.chars().all(|c| c.is_ascii_digit()) { continue; }
        let Ok(pid) = name.parse::<u32>() else { continue };
        let stat = std::fs::read_to_string(format!("/proc/{name}/stat")).unwrap_or_default();
        let comm = stat.split_once('(').and_then(|(_, r)| r.split_once(')'))
            .map(|(c, _)| c.to_string()).unwrap_or_default();
        let ticks: u64 = stat.rsplit(')').next()
            .and_then(|r| r.split_whitespace().nth(11))
            .and_then(|v| v.parse().ok()).unwrap_or(0);
        let mem_kb: u64 = std::fs::read_to_string(format!("/proc/{name}/status")).ok()
            .and_then(|t| t.lines().find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        out.push(ProcessInfo { pid, name: comm, cpu: ticks as f64 / 100.0, mem_mb: mem_kb as f64 / 1024.0 });
    }
    out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    out.truncate(25);
    out
}

async fn entry_async(dir: &mut tokio::fs::ReadDir) -> std::io::Result<Option<tokio::fs::DirEntry>> {
    futures_lite_workaround(dir).await
}

// tokio::fs::ReadDir implements Stream; poll it without adding a futures dependency.
async fn futures_lite_workaround(dir: &mut tokio::fs::ReadDir) -> std::io::Result<Option<tokio::fs::DirEntry>> {
    use tokio_stream::StreamExt;
    dir.next().await
}

pub(super) async fn kill_process(pid: u32) -> bool {
    Command::new("kill").args(["-TERM", &pid.to_string()]).status().await.is_ok()
}

pub(super) async fn lock_workstation() -> bool {
    if Command::new("loginctl").arg("lock-session").status().await.map(|s| s.success()).unwrap_or(false) {
        return true;
    }
    Command::new("xdg-screensaver").arg("lock").status().await.is_ok()
}

pub(super) async fn display_off() -> bool {
    if Command::new("xset").args(["dpms", "force", "off"]).status().await.map(|s| s.success()).unwrap_or(false) {
        return true;
    }
    Command::new("swaymsg").args(["output", "*", "dpms", "off"]).status().await.is_ok()
}

pub(super) async fn sleep_pc() -> bool {
    Command::new("systemctl").arg("suspend").status().await.is_ok()
}

pub(super) async fn set_power_plan(plan: &str) -> bool {
    let profile = match plan.trim().to_ascii_lowercase().as_str() {
        "high" | "performance" | "alto" => "performance",
        "saver" | "power-saver" | "powersave" | "ahorro" => "power-saver",
        _ => "balanced",
    };
    Command::new("powerprofilesctl")
        .args(["set", profile])
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(super) async fn launch_terminal(directory: &str, command: &str) -> bool {
    let escaped = directory.replace('\'', "'\\''");
    let script = format!("cd '{}' && {}", escaped, command);
    let candidates: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e", "bash", "-lc"]),
        ("gnome-terminal", &["--", "bash", "-lc"]),
        ("konsole", &["-e", "bash", "-lc"]),
        ("kitty", &["bash", "-lc"]),
        ("alacritty", &["-e", "bash", "-lc"]),
        ("xterm", &["-e", "bash", "-lc"]),
    ];
    for (program, prefix) in candidates {
        let mut args: Vec<&str> = prefix.to_vec();
        args.push(&script);
        if Command::new(program).args(&args).spawn().is_ok() {
            return true;
        }
    }
    false
}

fn volume_backend() -> (&'static str, &'static str) {
    if which("wpctl") { ("wpctl", "@DEFAULT_AUDIO_SINK@") } else { ("pactl", "@DEFAULT_SINK@") }
}

fn which(name: &str) -> bool {
    std::env::var("PATH").ok().map(|p| std::env::split_paths(&p)
        .any(|d| d.join(name).is_file())).unwrap_or(false)
}

pub(super) async fn audio_state() -> AudioState {
    let (backend, sink) = volume_backend();
    let text = cmd(backend, &["get-volume", sink]).await;
    let volume = text.split_whitespace().find_map(|v| v.parse::<f64>().ok())
        .map(|v| (v * 100.0) as u32).unwrap_or(0);
    let muted = cmd(backend, &["get-mute", sink]).await.contains("true")
        || cmd("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).await.contains("yes");
    AudioState { volume, muted, can_control: which(backend) }
}

pub(super) async fn set_volume(percent: u32) -> bool {
    let (backend, sink) = volume_backend();
    let p = format!("{}%", percent.min(150));
    if backend == "wpctl" {
        let _ = Command::new("wpctl").args(["set-volume", sink, &p]).status().await;
    } else {
        let _ = Command::new("pactl").args(["set-sink-volume", sink, &p]).status().await;
    }
    true
}

pub(super) async fn set_muted(muted: bool) -> bool {
    let (backend, sink) = volume_backend();
    let value = if muted { "1" } else { "0" };
    if backend == "wpctl" {
        let _ = Command::new("wpctl").args(["set-mute", sink, value]).status().await;
    } else {
        let _ = Command::new("pactl").args(["set-sink-mute", sink, &value.to_string()]).status().await;
    }
    true
}

pub(super) async fn focus_process(pid: u32) -> bool {
    Command::new("hyprctl").args(["dispatch", "focuswindow", &format!("pid:{pid}")]).status().await.is_ok()
        || Command::new("wmctrl").args(["-i", "-a", &pid.to_string()]).status().await.is_ok()
}

pub(super) async fn media_state() -> MediaState {
    let fmt = "{{player}}|{{title}}|{{artist}}|{{album}}|{{status}}|{{position}}|{{mpris:length}}|{{mpris:artUrl}}|{{shuffle}}";
    let text = cmd("playerctl", &["metadata", "--format", fmt]).await;
    let p: Vec<&str> = text.split('|').collect();
    if p.len() < 8 || p[0].is_empty() { return MediaState::default(); }
    MediaState {
        app: p[0].to_string(),
        title: p[1].to_string(),
        artist: p[2].to_string(),
        album: p[3].to_string(),
        playing: p[4] == "Playing",
        pos_ms: p[5].parse().unwrap_or(0),
        dur_ms: p[6].parse().unwrap_or(0) / 1000,
        art: !p[7].is_empty(),
        art_url: p[7].to_string(),
        art_mime: String::new(),
        art_version: 0,
        can_seek: true,
        shuffle: p.get(8).map(|v| *v == "On" || *v == "true").unwrap_or(false),
        source: "mpris".to_string(),
        sampled_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0),
    }
}

pub(super) async fn media_control(action: MediaAction) -> bool {
    if let MediaAction::Seek(ms) = action {
        let seconds = format!("{:.3}", ms as f64 / 1000.0);
        return Command::new("playerctl").args(["position", &seconds]).status().await.is_ok();
    }
    if let MediaAction::Shuffle(on) = action {
        let value = if on { "on" } else { "off" };
        return Command::new("playerctl").args(["shuffle", value]).status().await.is_ok();
    }
    let arg = match action {
        MediaAction::PlayPause => "play-pause",
        MediaAction::Next => "next",
        MediaAction::Prev => "previous",
        MediaAction::Stop => "stop",
        MediaAction::Seek(_) | MediaAction::Shuffle(_) => unreachable!(),
    };
    Command::new("playerctl").arg(arg).status().await.is_ok()
}

pub(super) async fn open_spotify() -> bool {
    Command::new("spotify").spawn().is_ok()
        || Command::new("gtk-launch").arg("spotify").spawn().is_ok()
}

pub(super) fn media_art_path() -> Option<std::path::PathBuf> { None }

pub(super) fn start_watchers() {}

pub(super) async fn run_deck_action(action: DeckAction) -> bool {
    match action {
        DeckAction::Launch { cmd, args } => {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            Command::new(&cmd).args(&refs).spawn().is_ok()
        }
        DeckAction::Url { url } => Command::new("xdg-open").arg(&url).spawn().is_ok()
            || Command::new("gio").args(["open", &url]).spawn().is_ok(),
        DeckAction::Keys { keys } => {
            Command::new("xdotool").args(["key", "--clearmodifiers", &keys]).status().await.is_ok()
                || Command::new("wtype").arg(&keys).status().await.is_ok()
        }
        DeckAction::Media(a) => media_control(a).await,
        DeckAction::Volume { percent } => set_volume(percent).await,
        DeckAction::Mute => {
            let muted = audio_state().await.muted;
            set_muted(!muted).await
        }
        DeckAction::Notify { title, body } => {
            Command::new("notify-send").args([&title, &body]).status().await.is_ok()
        }
        DeckAction::Webhook { url, body } => {
            Command::new("curl").args(["-sS", "-X", "POST", "-H", "content-type: application/json", "-d", &body, &url])
                .status().await.is_ok()
        }
    }
}
