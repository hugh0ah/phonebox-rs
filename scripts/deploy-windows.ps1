# Stop, replace and restart the PhoneBox Rust agent on Windows.
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$src = Join-Path $repo 'target\release\phonebox-agent.exe'
$dst = Join-Path $env:LOCALAPPDATA 'PhoneBox\app\PhoneBoxAgent.exe'
$cfg = Join-Path $env:APPDATA 'PhoneBox\config.json'

if (-not (Test-Path $src)) { throw "Build first: cargo build --release --workspace" }

Get-Process -Name PhoneBoxAgent -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2
# Keep the binary that was deployed until now (not the one being installed).
if (Test-Path $dst) { Copy-Item $dst "$dst.old" -Force }
Copy-Item $src $dst -Force

Start-Process -FilePath $dst -ArgumentList @('--config', $cfg, '--port', '8765') -WindowStyle Hidden
Start-Sleep -Seconds 4

try {
  $info = Invoke-RestMethod 'http://127.0.0.1:8765/api/info' -TimeoutSec 10
  "agent=$($info.version) connected=$($info.connected) devices=$($info.devices -join ',')"
} catch { throw "Agent did not answer on 127.0.0.1:8765: $($_.Exception.Message)" }

$lan = Get-NetTCPConnection -State Listen -LocalPort 8766 -ErrorAction SilentlyContinue
if ($lan) { "LANListener=$($lan[0].LocalAddress):8766" } else { "LANListener=disabled" }
