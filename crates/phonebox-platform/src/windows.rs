use super::*;
use std::ffi::c_void;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::process::Command;

#[path = "windows_gpu.rs"]
mod gpu;
#[path = "windows_net.rs"]
mod net;
#[path = "windows_pdh.rs"]
mod pdh;

async fn ps(script: &str) -> String {
    match Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().await
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

fn ps_blocking(script: &str) -> String {
    use std::process::{Command, Stdio};
    Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null()).stderr(Stdio::null()).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[repr(C)]
#[derive(Default)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    fn GetTickCount64() -> u64;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(
        root: *const u16,
        free: *mut u64,
        total: *mut u64,
        total_free: *mut u64,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

struct CpuMeter {
    previous: Option<(u64, u64)>, // idle, total
    at: Option<Instant>,
    value: f64,
}

static CPU: Mutex<CpuMeter> = Mutex::new(CpuMeter {
    previous: None,
    at: None,
    value: 0.0,
});

fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (0u64, 0u64, 0u64);
    unsafe {
        GetSystemTimes(&mut idle, &mut kernel, &mut user);
    }
    // Kernel time includes idle time, as in GetSystemTimes' documentation.
    (idle, kernel + user)
}

fn cpu_usage() -> f64 {
    let mut cpu = CPU.lock().unwrap_or_else(|error| error.into_inner());
    let now = Instant::now();
    // /api/state and the stream both ask; a reading over a few milliseconds
    // would be noise, so keep the last one for about a second.
    if cpu
        .at
        .is_some_and(|at| now.duration_since(at) < Duration::from_millis(900))
    {
        return cpu.value;
    }
    let (idle, total) = cpu_times();
    if let Some((previous_idle, previous_total)) = cpu.previous {
        let total_delta = total.saturating_sub(previous_total);
        let idle_delta = idle.saturating_sub(previous_idle);
        if total_delta > 0 {
            let busy = total_delta.saturating_sub(idle_delta) as f64;
            cpu.value = (busy * 100.0 / total_delta as f64).clamp(0.0, 100.0);
        }
    }
    cpu.previous = Some((idle, total));
    cpu.at = Some(now);
    cpu.value
}

fn cpu_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        registry_string(
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        )
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "CPU".to_string())
    })
}

fn registry_string(subkey: &str, value: &str) -> Option<String> {
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    let subkey = pdh::wide(subkey);
    let value = pdh::wide(value);
    let mut buffer = [0u16; 256];
    let mut size = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    (status == 0).then(|| pdh::utf16z_units(&buffer))
}

fn memory() -> (f64, f64) {
    let mut status = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return (0.0, 0.0);
    }
    let used = (status.total_phys - status.avail_phys) as f64 / GIB;
    let total = status.total_phys as f64 / GIB;
    (round2(used), round2(total))
}

fn disks() -> Vec<DiskInfo> {
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let mut list = Vec::new();
    for letter in 0..26u32 {
        if mask & (1 << letter) == 0 {
            continue;
        }
        let name = (b'A' + letter as u8) as char;
        let root = pdh::wide(&format!("{name}:\\"));
        if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
        if unsafe {
            GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut total_free)
        } == 0
        {
            continue;
        }
        list.push(DiskInfo {
            name: format!("{name}:"),
            used_gb: round2((total - total_free) as f64 / GIB),
            total_gb: round2(total as f64 / GIB),
        });
    }
    list
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn uptime_sec() -> i64 {
    (unsafe { GetTickCount64() } / 1000) as i64
}

pub(super) async fn system_snapshot() -> SystemSnapshot {
    let (down, up) = net::rates();
    let (ram_used, ram_total) = memory();
    let mut s = SystemSnapshot {
        cpu: cpu_usage(),
        cpu_name: cpu_name().to_string(),
        ram_used_gb: ram_used,
        ram_total_gb: ram_total,
        net_down_bps: down,
        net_up_bps: up,
        disks: disks(),
        uptime_sec: uptime_sec(),
        ..Default::default()
    };
    let query = "index,name,utilization.gpu,temperature.gpu,power.draw,power.limit,memory.used,memory.total,fan.speed,clocks.current.graphics,clocks.current.memory,driver_version";
    let args = ["--query-gpu", query, "--format=csv,noheader,nounits"];
    let (nvidia_smi, windows) = tokio::join!(
        super::run_command_timeout("nvidia-smi", &args, Duration::from_secs(3)),
        tokio::task::spawn_blocking(gpu::sample)
    );
    let nvidia: Vec<GpuInfo> = nvidia_smi
        .lines()
        .filter_map(super::parse_nvidia_line)
        .collect();
    // nvidia-smi only covers one vendor. The Windows counters cover every
    // adapter (AMD, Intel, NVIDIA) and also fill the fields nvidia-smi
    // leaves empty (shared memory, power limit share, fan rpm, temp limit).
    // D3DKMT/PDH work is synchronous (and the first call also reads the
    // driver versions through PowerShell): keep it off the async workers.
    s.gpus = super::compose_gpus(&[nvidia, windows.unwrap_or_default()]);
    s.gpu = s.gpus.first().cloned();
    s
}

pub(super) async fn processes() -> Vec<ProcessInfo> {
    let script = r#"
Get-Process | Sort-Object CPU -Descending | Select-Object -First 60 Id,ProcessName,CPU,@{n='memMb';e={[math]::Round($_.WorkingSet64/1MB,1)}} | ConvertTo-Json -Compress -Depth 4
"#;
    let mut out = Vec::new();
    if let Ok(j) = serde_json::from_str::<Value>(&ps(script).await) {
        if let Some(arr) = j.as_array() {
            for p in arr {
                out.push(ProcessInfo {
                    pid: p.get("Id").and_then(Value::as_u64).unwrap_or(0) as u32,
                    name: p.get("ProcessName").and_then(Value::as_str).unwrap_or("").to_string(),
                    cpu: p.get("CPU").and_then(Value::as_f64).unwrap_or(0.0),
                    mem_mb: p.get("memMb").and_then(Value::as_f64).unwrap_or(0.0),
                });
            }
        }
    }
    out
}

pub(super) async fn kill_process(pid: u32) -> bool {
    // Confirm by PID instead of `$?`: Stop-Process can report failure when the
    // target exits between the lookup and the kill, even though it is gone.
    let script = format!(
        "Stop-Process -Id {pid} -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 120; if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ 'fail' }} else {{ 'ok' }}"
    );
    ps(&script).await == "ok"
}

fn has(program: &str) -> bool {
    std::env::var("PATH").ok().map(|p| std::env::split_paths(&p)
        .any(|d| d.join(program).is_file() || d.join(format!("{program}.exe")).is_file()))
        .unwrap_or(false)
}

pub(super) async fn audio_state() -> AudioState {
    if let Some(audio) = live_value().and_then(|v| v.get("audio").cloned()) {
        return AudioState {
            volume: audio.get("volume").and_then(Value::as_u64).unwrap_or(50) as u32,
            muted: audio.get("muted").and_then(Value::as_bool).unwrap_or(false),
            can_control: audio
                .get("canControl")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        };
    }
    AudioState { volume: 50, muted: false, can_control: true }
}

async fn keybd(vk: u8, times: u32) -> bool {
    let script = format!(
        "Add-Type -Namespace W -Name K -MemberDefinition '[DllImport(\"user32.dll\")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);'; 1..{times} | ForEach-Object {{ [W.K]::keybd_event({vk},0,0,[UIntPtr]::Zero); [W.K]::keybd_event({vk},0,2,[UIntPtr]::Zero) }}; 'ok'"
    );
    ps(&script).await == "ok"
}

pub(super) async fn lock_workstation() -> bool {
    Command::new("rundll32.exe")
        .arg("user32.dll,LockWorkStation")
        .spawn()
        .is_ok()
}

pub(super) async fn display_off() -> bool {
    let script = r#"
Add-Type -Namespace W -Name D -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);'
[W.D]::SendMessage([IntPtr]0xffff, 0x0112, [IntPtr]0xF170, [IntPtr]2) | Out-Null
'ok'
"#;
    ps(script).await == "ok"
}

pub(super) async fn sleep_pc() -> bool {
    // SetSuspendState(0, 1, 0): sleep (or hibernate if the OS has it enabled).
    Command::new("rundll32.exe")
        .args(["powrprof.dll,SetSuspendState", "0,1,0"])
        .spawn()
        .is_ok()
}

fn power_plan_guid(plan: &str) -> Option<String> {
    match plan.trim().to_ascii_lowercase().as_str() {
        "high" | "performance" | "alto" | "alto rendimiento" => {
            Some("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c".into())
        }
        "balanced" | "equilibrado" => Some("381b4222-f694-41f0-9685-ff5bb260df2e".into()),
        "saver" | "power-saver" | "powersave" | "ahorro" | "economico" => {
            Some("a1841308-3541-4fab-bc81-f71556f20b4a".into())
        }
        // A user may paste a custom plan GUID in config.json.
        other if other.len() == 36 && other.chars().filter(|c| *c == '-').count() == 4 => {
            Some(other.to_string())
        }
        _ => None,
    }
}

pub(super) async fn set_power_plan(plan: &str) -> bool {
    let Some(guid) = power_plan_guid(plan) else { return false };
    Command::new("powercfg")
        .args(["/setactive", &guid])
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(super) async fn launch_terminal(directory: &str, command: &str) -> bool {
    // Windows Terminal keeps a real tab open; cmd start is the fallback on
    // older Windows builds where wt.exe is not installed.
    if Command::new("wt.exe")
        .args(["-d", directory, "powershell.exe", "-NoExit", "-Command", command])
        .spawn()
        .is_ok()
    {
        return true;
    }
    Command::new("cmd.exe")
        .args(["/c", "start", "", "/D", directory, "powershell.exe", "-NoExit", "-Command", command])
        .spawn()
        .is_ok()
}

pub(super) async fn set_volume(percent: u32) -> bool {
    // The persistent SMTC/CoreAudio helper sets the exact level. The keybd
    // fallback is only used before the helper is ready.
    if let Some(ok) = helper_command("volume", json!(percent)).await {
        return ok;
    }
    if has("nircmd") {
        return Command::new("nircmd").args(["setsndvolume", &percent.to_string(), "0"]).status().await.is_ok();
    }
    let current = audio_state().await.volume;
    if percent > current {
        keybd(0xAF, (percent - current) / 2 + 1).await
    } else {
        keybd(0xAE, (current - percent) / 2 + 1).await
    }
}

pub(super) async fn set_muted(muted: bool) -> bool {
    if let Some(ok) = helper_command("mute", json!(muted)).await {
        return ok;
    }
    if has("nircmd") {
        let arg = if muted { "mutesndvolume" } else { "unmutesndvolume" };
        return Command::new("nircmd").arg(arg).status().await.is_ok();
    }
    keybd(0xAD, 2).await
}

pub(super) async fn focus_process(pid: u32) -> bool {
    let script = format!(r#"
$p = Get-CimInstance Win32_Process -Filter "ProcessId={pid}" -ErrorAction SilentlyContinue
Add-Type -Namespace W -Name F -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
[DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
'@
for ($i=0; $i -lt 12 -and $p; $i++) {{
  $proc = Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue
  if ($proc -and $proc.MainWindowHandle -ne 0) {{
    $h = $proc.MainWindowHandle
    $fg = [W.F]::GetForegroundWindow()
    [uint32]$fgPid = 0; [uint32]$targetPid = 0
    $fgThread = [W.F]::GetWindowThreadProcessId($fg, [ref]$fgPid)
    $targetThread = [W.F]::GetWindowThreadProcessId($h, [ref]$targetPid)
    [W.F]::ShowWindow($h, 9) | Out-Null
    # Windows refuses foreground changes from background processes unless we
    # attach to the current foreground thread; the Alt tap unlocks the queue.
    [W.F]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
    [W.F]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    if ($fgThread -ne 0 -and $fgThread -ne $targetThread) {{
      [W.F]::AttachThreadInput($fgThread, $targetThread, $true) | Out-Null
    }}
    [W.F]::BringWindowToTop($h) | Out-Null
    [W.F]::SetForegroundWindow($h) | Out-Null
    if ($fgThread -ne 0 -and $fgThread -ne $targetThread) {{
      [W.F]::AttachThreadInput($fgThread, $targetThread, $false) | Out-Null
    }}
    Start-Sleep -Milliseconds 120
    if ([W.F]::GetForegroundWindow() -eq $h) {{ 'ok'; exit 0 }}
  }}
  $p = Get-CimInstance Win32_Process -Filter "ProcessId=$($p.ParentProcessId)" -ErrorAction SilentlyContinue
}}
exit 2
"#);
    ps(&script).await == "ok"
}

fn friendly_app(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let name = if lower.contains("spotify") {
        "Spotify"
    } else if lower.contains("msedge") {
        "Edge"
    } else if lower.contains("chrome") {
        "Chrome"
    } else if lower.contains("firefox") {
        "Firefox"
    } else if lower.contains("vlc") {
        "VLC"
    } else if lower.contains("foobar") {
        "foobar2000"
    } else if lower.contains("music.ui") || lower.contains("zunemusic") {
        "Media Player"
    } else if lower.contains("tidal") {
        "TIDAL"
    } else if lower.contains("deezer") {
        "Deezer"
    } else {
        raw.trim_end_matches(".exe")
    };
    name.to_string()
}

fn live_value() -> Option<Value> {
    let path = std::env::temp_dir().join("phonebox-live.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub(super) async fn media_state() -> MediaState {
    let Some(value) = live_value() else { return MediaState::default() };
    if value.get("version").and_then(Value::as_u64) != Some(2) {
        return MediaState::default();
    }
    let sampled_at = value.get("ts").and_then(Value::as_i64).unwrap_or(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // A helper that died must not leave yesterday's song frozen on screen.
    if sampled_at > 0 && now.saturating_sub(sampled_at) > 8_000 {
        return MediaState::default();
    }
    let media = value.get("media").cloned().unwrap_or_default();
    let art = media.get("art").and_then(Value::as_bool).unwrap_or(false)
        && media_art_path().map(|p| p.is_file()).unwrap_or(false);
    let art_version = media.get("artVersion").and_then(Value::as_u64).unwrap_or(0);
    MediaState {
        app: friendly_app(media.get("app").and_then(Value::as_str).unwrap_or("")),
        title: media.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
        artist: media.get("artist").and_then(Value::as_str).unwrap_or("").to_string(),
        album: media.get("album").and_then(Value::as_str).unwrap_or("").to_string(),
        playing: media.get("playing").and_then(Value::as_bool).unwrap_or(false),
        pos_ms: media.get("posMs").and_then(Value::as_u64).unwrap_or(0),
        dur_ms: media.get("durMs").and_then(Value::as_u64).unwrap_or(0),
        art,
        art_mime: media.get("artMime").and_then(Value::as_str).unwrap_or("").to_string(),
        art_url: if art { format!("/api/media/art?v={art_version}") } else { String::new() },
        art_version,
        can_seek: media.get("canSeek").and_then(Value::as_bool).unwrap_or(false),
        shuffle: media.get("shuffle").and_then(Value::as_bool).unwrap_or(false),
        source: "smtc".to_string(),
        sampled_at,
    }
}

fn command_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(name)
}

async fn helper_command(action: &str, value: Value) -> Option<bool> {
    let id = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let ack_path = command_path("phonebox-media-ack.json");
    let _ = std::fs::remove_file(&ack_path);
    let tmp = command_path("phonebox-media-cmd.tmp");
    let cmd_path = command_path("phonebox-media-cmd.json");
    let body = json!({ "id": id, "action": action, "value": value });
    std::fs::write(&tmp, body.to_string()).ok()?;
    std::fs::rename(&tmp, &cmd_path).ok()?;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let Ok(text) = std::fs::read_to_string(&ack_path) else { continue };
        let Ok(ack) = serde_json::from_str::<Value>(&text) else { continue };
        if ack.get("id").and_then(Value::as_str) == Some(id.as_str()) {
            return Some(ack.get("ok").and_then(Value::as_bool).unwrap_or(false));
        }
    }
    None
}

pub(super) async fn media_control(action: MediaAction) -> bool {
    let (name, value) = match action {
        MediaAction::PlayPause => ("playpause", Value::Null),
        MediaAction::Next => ("next", Value::Null),
        MediaAction::Prev => ("prev", Value::Null),
        MediaAction::Stop => ("stop", Value::Null),
        MediaAction::Seek(ms) => ("seek", json!(ms)),
        MediaAction::Shuffle(on) => ("shuffle", json!(on)),
    };
    if let Some(ok) = helper_command(name, value).await {
        return ok;
    }
    let vk = match action {
        MediaAction::PlayPause => 0xB3,
        MediaAction::Next => 0xB0,
        MediaAction::Prev => 0xB1,
        MediaAction::Stop => 0xB2,
        MediaAction::Seek(_) | MediaAction::Shuffle(_) => return false,
    };
    keybd(vk, 2).await
}

pub(super) async fn open_spotify() -> bool {
    Command::new("cmd")
        .args(["/c", "start", "", "spotify:"])
        .spawn()
        .is_ok()
}

pub(super) fn media_art_path() -> Option<std::path::PathBuf> {
    Some(std::env::temp_dir().join("phonebox-media-art"))
}

fn live_is_healthy() -> bool {
    let Ok(text) = std::fs::read_to_string(command_path("phonebox-live.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if value.get("version").and_then(Value::as_u64) != Some(2) {
        return false;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let ts = value.get("ts").and_then(Value::as_i64).unwrap_or(0);
    now.saturating_sub(ts) < 4_000
}

/// Replaces the previous helper generation: a helper left over from an older
/// agent would keep writing an incompatible live file and holding the mutex.
fn stop_helpers() {
    let script = r#"Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like '*phonebox-live-helper.ps1*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; 'ok'"#;
    let mut command = std::process::Command::new("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = command.output();
}

fn ensure_helper() {
    if live_is_healthy() {
        return;
    }
    stop_helpers();
    let script = command_path("phonebox-live-helper.ps1");
    let source = include_str!("media_helper.ps1");
    let same = std::fs::read_to_string(&script)
        .map(|current| current == source)
        .unwrap_or(false);
    if !same {
        let _ = std::fs::write(&script, source);
    }
    let mut command = std::process::Command::new("powershell");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ]);
    command.arg(&script);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = command.spawn();
}

pub(super) fn start_watchers() {
    ensure_helper();
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(4));
            ensure_helper();
        }
    });
}

pub(super) async fn run_deck_action(action: DeckAction) -> bool {
    match action {
        DeckAction::Launch { cmd, args } => {
            let mut c = Command::new("cmd");
            c.args(["/c", "start", "", &cmd]);
            c.args(&args).spawn().is_ok()
        }
        DeckAction::Url { url } => Command::new("cmd").args(["/c", "start", "", &url]).spawn().is_ok(),
        DeckAction::Keys { keys } => {
            let script = format!("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{}'); 'ok'", keys.replace('\'', "''"));
            ps(&script).await == "ok"
        }
        DeckAction::Media(a) => media_control(a).await,
        DeckAction::Volume { percent } => set_volume(percent).await,
        DeckAction::Mute => set_muted(!audio_state().await.muted).await,
        DeckAction::Notify { title, body } => {
            let script = format!("Add-Type -AssemblyName System.Windows.Forms; $n=New-Object System.Windows.Forms.NotifyIcon; $n.Icon=[System.Drawing.SystemIcons]::Information; $n.Visible=$true; $n.ShowBalloonTip(5000,'{}','{}','Info'); 'ok'", title.replace('\'', "''"), body.replace('\'', "''"));
            ps(&script).await == "ok"
        }
        DeckAction::Webhook { url, body } => {
            Command::new("curl").args(["-sS", "-X", "POST", "-H", "content-type: application/json", "-d", &body, &url])
                .status().await.is_ok()
        }
    }
}
