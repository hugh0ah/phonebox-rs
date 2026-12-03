//! Minimal `adb` orchestration: device discovery, `adb reverse` lifecycle and
//! the USB key / certificate-pin exchange with the PhoneBox Android app.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub const APK_PACKAGE: &str = "net.oxog.phonebox.deskpanel";
pub const CONTENT_KEY: &str = "content://net.oxog.phonebox.deskpanel.usb/key";
pub const CONTENT_PIN: &str = "content://net.oxog.phonebox.deskpanel.usb/pin";

pub fn find_adb() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PHONEBOX_ADB") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(p) = which("adb") {
        return Some(p);
    }
    for candidate in [
        "/usr/bin/adb",
        "/usr/local/bin/adb",
        "/usr/lib/android-sdk/platform-tools/adb",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for suffix in [
            "Android/Sdk/platform-tools/adb",
            ".local/share/Android/Sdk/platform-tools/adb",
        ] {
            let p = PathBuf::from(&home).join(suffix);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        for suffix in [
            "AppData/Local/Android/Sdk/platform-tools/adb.exe",
            "AppData/Local/Android/Sdk/platform-tools/adb",
            "Android/Sdk/platform-tools/adb.exe",
        ] {
            let p = PathBuf::from(&profile).join(suffix);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").ok()?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

async fn run_checked(args: &[&str]) -> Result<String, String> {
    let Some(adb) = find_adb() else {
        return Err("adb not found".into());
    };
    let mut command = Command::new(adb);
    command
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    // adb can block for ever on a wedged device; the USB loop must keep
    // running so the reverse rule and the key are retried.
    match tokio::time::timeout(Duration::from_secs(8), command.output()).await {
        // A non-zero exit is a failure even when stdout is empty (adb says
        // "error: ..." on stderr): treating it as an empty device list would
        // drop the USB key and turn the phone's next request into a 401.
        Ok(Ok(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(Ok(o)) => {
            let message = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Err(format!("adb {args:?}: {message}"))
        }
        Ok(Err(e)) => Err(format!("adb {args:?}: {e}")),
        Err(_) => Err(format!("adb {args:?}: timed out")),
    }
}

async fn run(args: &[&str]) -> String {
    match run_checked(args).await {
        Ok(out) => out,
        Err(e) => {
            tracing::debug!("{e}");
            String::new()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub model: String,
    /// `adb devices -l` numbers each connection (`transport_id:3`). A phone
    /// unplugged and plugged in again keeps its serial but gets a new id.
    pub transport_id: Option<u32>,
}

pub fn parse_devices(text: &str) -> Vec<Device> {
    let mut list = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 || parts[1] != "device" {
            continue;
        }
        let model = parts
            .iter()
            .find_map(|p| p.strip_prefix("model:"))
            .unwrap_or("")
            .to_string();
        let transport_id = parts
            .iter()
            .find_map(|p| p.strip_prefix("transport_id:"))
            .and_then(|value| value.parse().ok());
        list.push(Device {
            serial: parts[0].to_string(),
            model,
            transport_id,
        });
    }
    list
}

/// Attached transports adb cannot talk to yet (`offline`, `unauthorized`).
/// They keep their key: the phone is still plugged in, adbd just detached.
pub fn parse_pending_devices(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            (parts.len() >= 2 && (parts[1] == "offline" || parts[1] == "unauthorized"))
                .then(|| parts[0].to_string())
        })
        .collect()
}

/// `adb devices -l`, keeping the difference between "no phone attached"
/// (`Ok(vec![])`) and "adb could not answer" (`Err`). The caller must not
/// drop the USB key on the latter: a transient adb failure would otherwise
/// turn into a 401 and the phone would look disconnected.
pub async fn try_devices() -> Result<Vec<Device>, String> {
    Ok(try_devices_report().await?.0)
}

/// The same listing plus the serials stuck in `offline`/`unauthorized`, so the
/// USB loop can try to revive them instead of treating them as unplugged.
pub async fn try_devices_report() -> Result<(Vec<Device>, Vec<String>), String> {
    let text = run_checked(&["devices", "-l"]).await?;
    Ok((parse_devices(&text), parse_pending_devices(&text)))
}

/// Asks adb to re-attach every offline transport. Safe to repeat: adb ignores
/// a reconnect when nothing is offline.
pub async fn reconnect_offline() -> bool {
    run_checked(&["reconnect", "offline"]).await.is_ok()
}

/// The Android API level, asked once per connection: adbd on Android 5 and 6
/// breaks on `reverse --list` and re-attaches the phone.
pub async fn sdk_level(serial: &str) -> Option<u32> {
    let text = run(&[
        "-s",
        serial,
        "shell",
        "getprop",
        "ro.build.version.sdk",
    ])
    .await;
    text.trim().parse().ok()
}

pub async fn devices() -> Vec<Device> {
    try_devices().await.unwrap_or_default()
}

pub async fn dumpsys_package(serial: &str) -> String {
    run(&["-s", serial, "shell", "dumpsys", "package", APK_PACKAGE]).await
}

pub async fn is_installed(serial: &str) -> bool {
    let text = run(&["-s", serial, "shell", "pm", "list", "packages", APK_PACKAGE]).await;
    text.contains(APK_PACKAGE)
}

/// A `reverse --list` line is `<transport> <phone> <computer>`, e.g.
/// `10AFA10A tcp:8765 tcp:60436`.
pub fn reverse_rule_uses(line: &str, from: &str) -> bool {
    let parts: Vec<&str> = line.split_whitespace().collect();
    parts.len() >= 2 && parts[parts.len() - 2] == from
}

pub fn reverse_rule_points_at(line: &str, from: &str, to: &str) -> bool {
    let parts: Vec<&str> = line.split_whitespace().collect();
    parts.len() >= 2 && parts[parts.len() - 2] == from && parts[parts.len() - 1] == to
}

/// Keeps the tunnel in place. Removing and re-adding it every few seconds
/// (the old loop did that) tears down the phone's open SSE connection, so
/// only a missing or stale rule is touched.
pub async fn add_reverse(serial: &str, phone_port: u16, pc_port: u16) -> bool {
    let from = format!("tcp:{phone_port}");
    let to = format!("tcp:{pc_port}");
    run_checked(&["-s", serial, "reverse", &from, &to])
        .await
        .is_ok()
}

pub async fn ensure_reverse(serial: &str, phone_port: u16, pc_port: u16) -> bool {
    let from = format!("tcp:{phone_port}");
    let to = format!("tcp:{pc_port}");
    // A failed listing is not an empty one: adding on top of a rule that may
    // already be there would restart the tunnel (and the phone's stream).
    let Some(list) = reverse_list(serial).await else {
        tracing::debug!("{serial}: could not list adb reverse rules");
        return false;
    };
    if list.iter().any(|line| reverse_rule_points_at(line, &from, &to)) {
        return true;
    }
    if list.iter().any(|line| reverse_rule_uses(line, &from)) {
        let _ = run(&["-s", serial, "reverse", "--remove", &from]).await;
    }
    add_reverse(serial, phone_port, pc_port).await
}

pub async fn reverse_list(serial: &str) -> Option<Vec<String>> {
    let text = run_checked(&["-s", serial, "reverse", "--list"]).await.ok()?;
    Some(
        text.lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect(),
    )
}

/// Read the 32–128 char bearer key exposed by the app's content provider.
pub async fn read_usb_key(serial: &str) -> Option<String> {
    let query = run(&[
        "-s",
        serial,
        "shell",
        "content",
        "query",
        "--uri",
        CONTENT_KEY,
    ])
    .await;
    for token in query.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            if k.eq_ignore_ascii_case("key") && (32..=128).contains(&v.len()) {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Write the certificate fingerprint into the app so it can pin this agent.
pub async fn pin_certificate(serial: &str, fingerprint: &str) -> bool {
    let bind = format!("fp:s:{fingerprint}");
    let text = run(&[
        "-s",
        serial,
        "shell",
        "content",
        "insert",
        "--uri",
        CONTENT_PIN,
        "--bind",
        &bind,
    ])
    .await;
    !text.contains("Error")
}

pub async fn wake_and_open(serial: &str) {
    run(&["-s", serial, "shell", "input", "keyevent", "KEYCODE_WAKEUP"]).await;
    run(&["-s", serial, "shell", "wm", "dismiss-keyguard"]).await;
    let component = format!("{APK_PACKAGE}/.MainActivity");
    run(&["-s", serial, "shell", "am", "start", "-n", &component]).await;
}

pub async fn keep_awake(serial: &str, enabled: bool) {
    let value = if enabled { "7" } else { "0" };
    run(&[
        "-s",
        serial,
        "shell",
        "settings",
        "put",
        "global",
        "stay_on_while_plugged_in",
        value,
    ])
    .await;
}

pub async fn install_apk(serial: &str, path: &std::path::Path) -> Result<(), String> {
    let p = path.to_string_lossy();
    let out = run(&["-s", serial, "install", "-r", &p]).await;
    if out.contains("Success") {
        Ok(())
    } else {
        Err(out.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_list_lines_match_only_the_same_phone_port() {
        let line = "10AFA10A7N0024Y tcp:8765 tcp:60436";
        assert!(reverse_rule_uses(line, "tcp:8765"));
        assert!(reverse_rule_points_at(line, "tcp:8765", "tcp:60436"));
        assert!(!reverse_rule_points_at(line, "tcp:8765", "tcp:9999"));
        assert!(!reverse_rule_uses(line, "tcp:8766"));
    }

    #[test]
    fn reverse_rule_parser_accepts_tabs_and_extra_spaces() {
        let line = "serial\t tcp:8765   tcp:1234";
        assert!(reverse_rule_points_at(line, "tcp:8765", "tcp:1234"));
    }

    #[test]
    fn devices_parser_keeps_only_ready_phones_and_their_transport() {
        let text = "List of devices attached\n\
                    R58M12345\tdevice product:beyond1 model:SM_G973F device:beyond1 transport_id:3\n\
                    R58M99999\toffline transport_id:4\n\
                    emulator-5554\tdevice transport_id:5\n";
        let list = parse_devices(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].serial, "R58M12345");
        assert_eq!(list[0].model, "SM_G973F");
        assert_eq!(list[0].transport_id, Some(3));
        assert_eq!(list[1].serial, "emulator-5554");
        assert_eq!(list[1].transport_id, Some(5));
    }

    #[test]
    fn devices_parser_works_without_transport_ids() {
        let list = parse_devices("List of devices attached\n10AFA10A device usb:1-1\n");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].transport_id, None);
        assert_eq!(list[0].model, "");
    }

    #[test]
    fn pending_parser_reports_offline_and_unauthorized_transports() {
        let text = "List of devices attached\n\
                    HYF0218C28000715\toffline transport_id:1\n\
                    R58M99999\tunauthorized usb:1-2\n\
                    R58M12345\tdevice transport_id:3\n";
        let pending = parse_pending_devices(text);
        assert_eq!(pending, vec!["HYF0218C28000715", "R58M99999"]);
    }
}
