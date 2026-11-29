//! Minimal `adb` orchestration: device discovery, `adb reverse` lifecycle and
//! the USB key / certificate-pin exchange with the PhoneBox Android app.

use std::path::PathBuf;
use std::process::Stdio;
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

async fn run(args: &[&str]) -> String {
    let Some(adb) = find_adb() else {
        return String::new();
    };
    let out = Command::new(adb)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(e) => {
            tracing::debug!("adb {args:?}: {e}");
            String::new()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub model: String,
}

pub async fn devices() -> Vec<Device> {
    let text = run(&["devices", "-l"]).await;
    let mut list = Vec::new();
    for line in text.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        if state != "device" {
            continue;
        }
        let model = parts
            .find(|p| p.starts_with("model:"))
            .map(|p| p.trim_start_matches("model:").to_string())
            .unwrap_or_default();
        list.push(Device {
            serial: serial.to_string(),
            model,
        });
    }
    list
}

pub async fn dumpsys_package(serial: &str) -> String {
    run(&["-s", serial, "shell", "dumpsys", "package", APK_PACKAGE]).await
}

pub async fn is_installed(serial: &str) -> bool {
    let text = run(&["-s", serial, "shell", "pm", "list", "packages", APK_PACKAGE]).await;
    text.contains(APK_PACKAGE)
}

pub async fn ensure_reverse(serial: &str, phone_port: u16, pc_port: u16) -> bool {
    let from = format!("tcp:{phone_port}");
    let to = format!("tcp:{pc_port}");
    let _ = run(&["-s", serial, "reverse", "--remove", &from]).await;
    run(&["-s", serial, "reverse", &from, &to])
        .await
        .trim()
        .is_empty()
}

pub async fn reverse_list(serial: &str) -> Vec<String> {
    run(&["-s", serial, "reverse", "--list"])
        .await
        .lines()
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .collect()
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
