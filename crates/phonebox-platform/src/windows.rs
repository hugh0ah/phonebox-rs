use super::*;
use std::process::Stdio;
use tokio::process::Command;

async fn ps(script: &str) -> String {
    match Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().await
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

fn as_f64(v: Option<&Value>) -> f64 { v.and_then(Value::as_f64).unwrap_or(0.0) }
fn opt_f64(v: Option<&Value>) -> Option<f64> { v.and_then(Value::as_f64) }

pub(super) async fn system_snapshot() -> SystemSnapshot {
    let script = r#"
$cpu = @(Get-Counter '\Processor(_Total)\% Processor Time' -ErrorAction SilentlyContinue | ForEach-Object { $_.CounterSamples } | ForEach-Object { $_.CookedValue })
if ($cpu.Count -eq 0) { $cpu = @((Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average) }
$o = Get-CimInstance Win32_OperatingSystem
$rx = @(Get-Counter '\Network Interface(*)\Bytes Received/sec' -ErrorAction SilentlyContinue | ForEach-Object { $_.CounterSamples } | ForEach-Object { $_.CookedValue } | Measure-Object -Sum).Sum
$tx = @(Get-Counter '\Network Interface(*)\Bytes Sent/sec' -ErrorAction SilentlyContinue | ForEach-Object { $_.CounterSamples } | ForEach-Object { $_.CookedValue } | Measure-Object -Sum).Sum
$temp = $null
try { $temp = [double](@(Get-CimInstance -Namespace root/wmi -ClassName MSAcpi_ThermalZoneTemperature -ErrorAction Stop | Select-Object -First 1)[0].CurrentTemperature)/10.0 - 273.15 } catch {}
$d = @(Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object {
  [pscustomobject]@{ name=$_.DeviceID; totalGb=[math]::Round([double]$_.Size/1GB,2); usedGb=[math]::Round([double]($_.Size - $_.FreeSpace)/1GB,2) }
})
[pscustomobject]@{
  cpu=[double]$cpu[0]
  cpuTemp=$temp
  cpuName=(Get-CimInstance Win32_Processor).Name
  ramTotalGb=[math]::Round($o.TotalVisibleMemorySize/1MB,2)
  ramUsedGb=[math]::Round(($o.TotalVisibleMemorySize-$o.FreePhysicalMemory)/1MB,2)
  netDownBps=[double]$rx
  netUpBps=[double]$tx
  uptimeSec=[long]((Get-Date)-$o.LastBootUpTime).TotalSeconds
  disks=$d
} | ConvertTo-Json -Compress -Depth 5
"#;
    let mut s = SystemSnapshot::default();
    if let Ok(j) = serde_json::from_str::<Value>(&ps(script).await) {
        s.cpu = as_f64(j.get("cpu"));
        s.cpu_temp = opt_f64(j.get("cpuTemp"));
        s.cpu_name = j.get("cpuName").and_then(Value::as_str).unwrap_or("").to_string();
        s.ram_total_gb = as_f64(j.get("ramTotalGb"));
        s.ram_used_gb = as_f64(j.get("ramUsedGb"));
        s.net_down_bps = as_f64(j.get("netDownBps"));
        s.net_up_bps = as_f64(j.get("netUpBps"));
        s.uptime_sec = j.get("uptimeSec").and_then(Value::as_i64).unwrap_or(0);
        if let Some(disks) = j.get("disks").and_then(Value::as_array) {
            for d in disks {
                s.disks.push(DiskInfo {
                    name: d.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    total_gb: as_f64(d.get("totalGb")),
                    used_gb: as_f64(d.get("usedGb")),
                });
            }
        }
    }
    let query = "index,name,utilization.gpu,temperature.gpu,power.draw,power.limit,memory.used,memory.total,fan.speed,clocks.current.graphics,clocks.current.memory,driver_version";
    let gpu = super::run_command("nvidia-smi", &["--query-gpu", query, "--format=csv,noheader,nounits"]).await;
    s.gpus = gpu.lines().filter_map(super::parse_nvidia_line).collect();
    s.gpu = s.gpus.first().cloned();
    s
}

pub(super) async fn processes() -> Vec<ProcessInfo> {
    let script = r#"
Get-Process | Sort-Object CPU -Descending | Select-Object -First 25 Id,ProcessName,CPU,@{n='memMb';e={[math]::Round($_.WorkingSet64/1MB,1)}} | ConvertTo-Json -Compress -Depth 4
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
    ps(&format!("Stop-Process -Id {pid} -Force -ErrorAction SilentlyContinue; if ($?) {{ 'ok' }}")).await == "ok"
}

fn has(program: &str) -> bool {
    std::env::var("PATH").ok().map(|p| std::env::split_paths(&p)
        .any(|d| d.join(program).is_file() || d.join(format!("{program}.exe")).is_file()))
        .unwrap_or(false)
}

pub(super) async fn audio_state() -> AudioState {
    let volume = if has("nircmd") {
        super::run_command("nircmd", &["getsndvolume"]).await
            .split_whitespace().last().and_then(|v| v.parse().ok()).unwrap_or(50)
    } else { 50 };
    AudioState { volume, muted: false, can_control: true }
}

async fn keybd(vk: u8, times: u32) -> bool {
    let script = format!(
        "Add-Type -Namespace W -Name K -MemberDefinition '[DllImport(\"user32.dll\")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);'; 1..{times} | ForEach-Object {{ [W.K]::keybd_event({vk},0,0,[UIntPtr]::Zero); [W.K]::keybd_event({vk},0,2,[UIntPtr]::Zero) }}; 'ok'"
    );
    ps(&script).await == "ok"
}

pub(super) async fn set_volume(percent: u32) -> bool {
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
    if has("nircmd") {
        let arg = if muted { "mutesndvolume" } else { "unmutesndvolume" };
        return Command::new("nircmd").arg(arg).status().await.is_ok();
    }
    keybd(0xAD, 2).await
}

pub(super) async fn media_state() -> MediaState {
    MediaState::default()
}

pub(super) async fn media_control(action: MediaAction) -> bool {
    let vk = match action {
        MediaAction::PlayPause => 0xB3,
        MediaAction::Next => 0xB0,
        MediaAction::Prev => 0xB1,
        MediaAction::Stop => 0xB2,
    };
    keybd(vk, 2).await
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
