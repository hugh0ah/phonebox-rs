//! LAN/Wi-Fi + Tailscale authorization and pairing, mirroring Lan.cs / UsbLink.cs.

use phonebox_security::eq_constant;
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct LanConfig {
    pub enabled: bool,
    pub port: u16,
    pub token: String,
    pub webhook_token: String,
}

impl LanConfig {
    pub fn from(value: &Value) -> Self {
        let section = value.get("lan");
        fn s(v: Option<&Value>, key: &str) -> String {
            v.and_then(|x| x.get(key)).and_then(Value::as_str).unwrap_or("").to_string()
        }
        Self {
            enabled: section.and_then(|x| x.get("enabled")).and_then(Value::as_bool).unwrap_or(false),
            port: section.and_then(|x| x.get("port")).and_then(Value::as_u64).unwrap_or(8766) as u16,
            token: s(section, "token"),
            webhook_token: s(section, "webhookToken"),
        }
    }
}

fn start(segment: &str, path: &str) -> bool {
    path == segment || path.starts_with(&format!("{segment}/"))
}

/// Exact allow-list from Lan.cs. Settings, tests and pairing stay local-only.
pub fn allowed_over_lan(path: &str) -> bool {
    path == "/api/controls/spotify/state" || start("/api/controls/spotify/action", path)
        || path == "/api/controls/plex/state" || start("/api/controls/plex/action", path)
        || path == "/api/controls/state" || path == "/api/controls/levels" || path == "/api/controls/listen"
        || start("/api/controls/radio-logo", path) || start("/api/controls/command", path) || start("/api/controls/obs", path)
        || start("/api/state", path) || start("/api/config", path) || start("/api/art", path)
        || start("/api/media", path) || start("/api/volume", path) || start("/api/quotas", path)
        || path == "/api/stocks" || path == "/api/stocks/minutes" || path == "/api/guba"
        || path == "/api/lyrics" || path == "/api/wallpaper" || path == "/api/llamaswap"
        || path == "/api/mqtt/status" || start("/api/mqtt/action", path)
        || start("/api/work", path) || start("/api/procs", path) || start("/api/run", path)
        || start("/api/apps", path) || start("/api/shortcuts/icon", path) || start("/api/console", path) || path == "/api/dictate"
        || path == "/api/steam/library" || path == "/api/steam/cover" || path == "/api/steam/launch"
        || start("/api/widget", path) || start("/api/calendar", path) || start("/api/feeds", path)
        || start("/api/photos", path) || path == "/api/camera" || path == "/api/spectrum"
        || start("/api/docker", path) || start("/api/obs", path) || start("/api/discord", path)
        || path == "/api/steam" || path == "/api/steam/avatar" || start("/api/batteries", path)
        || start("/api/ha/states", path) || start("/api/ha/toggle", path) || start("/api/approvals", path)
        || start("/api/rules/pause", path) || start("/api/phone/battery", path) || start("/api/stream", path)
        || start("/api/trackpad", path) || path == "/api/pair/claim" || path == "/api/wake/macs"
        || path == "/api/bridge/clipboard" || path == "/api/bridge/stream" || path == "/api/bridge/notification"
        || is_webhook(path)
}

pub fn is_webhook(path: &str) -> bool {
    start("/api/push", path) || start("/api/notify", path) || start("/api/goto", path) || start("/api/refresh", path)
}

pub fn is_pairing_claim(method: &str, path: &str) -> bool {
    method.eq_ignore_ascii_case("POST") && path == "/api/pair/claim"
}

/// USB is LAN plus two local-only discovery endpoints.
pub fn allowed_over_usb(method: &str, path: &str) -> bool {
    allowed_over_lan(path)
        || (method.eq_ignore_ascii_case("GET") && (path == "/api/pair" || path == "/api/proxy"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access { Denied, Phone, Webhook, PairingClaim }

/// Exact `Lan.Matches`: case-sensitive `Bearer ` prefix, no trimming, fixed-time compare.
pub fn bearer(authorization: Option<&str>, token: &str) -> bool {
    match authorization {
        Some(a) if a.starts_with("Bearer ") => !token.is_empty() && eq_constant(&a[7..], token),
        _ => false,
    }
}

/// Exact `PairingCodes.Check`: first 8 fingerprint chars, uppercased and grouped.
pub fn check_code(fingerprint: &str) -> String {
    let first: String = fingerprint.chars().take(8).flat_map(char::to_uppercase).collect();
    let bytes = first.as_bytes();
    let mut out = String::new();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && i % 4 == 0 { out.push(' '); }
        out.push(*b as char);
    }
    out
}

pub fn authorize(
    lan: &LanConfig,
    method: &str,
    path: &str,
    origin: &str,
    authorization: Option<&str>,
    query_token: Option<&str>,
) -> Access {
    if !lan.enabled || !origin.is_empty() || !allowed_over_lan(path) {
        return Access::Denied;
    }
    if is_pairing_claim(method, path) {
        return Access::PairingClaim;
    }
    // A hand-edited config with equal keys must not trust webhook senders as phones.
    let shared = eq_constant(&lan.token, &lan.webhook_token);
    if !shared && bearer(authorization, &lan.token) {
        return Access::Phone;
    }
    if is_webhook(path) {
        if bearer(authorization, &lan.webhook_token) {
            return Access::Webhook;
        }
        if query_token.map(|t| eq_constant(t, &lan.webhook_token)).unwrap_or(false) {
            return Access::Webhook;
        }
    }
    Access::Denied
}

struct Claim {
    code: String,
    expires: Instant,
    failures: u32,
}

pub struct Pairing {
    claims: Mutex<Vec<Claim>>,
    pub fingerprint: String,
    pub port: u16,
    pub host_label: String,
}

impl Pairing {
    pub fn new(fingerprint: String, port: u16, host_label: String) -> Self {
        Self { claims: Mutex::new(Vec::new()), fingerprint, port, host_label }
    }

    /// `PairingCodes.Link`: everything after `#`, nothing in the query.
    pub fn link(&self, code: &str, hosts: &[String]) -> String {
        let h = hosts.iter().map(|x| percent_encode(x)).collect::<Vec<_>>().join(",");
        format!(
            "https://ersinkoc.github.io/phonebox/pair/#v=1&pc={}&fp={}&port={}&h={}&c={}",
            percent_encode(&self.host_label), self.fingerprint, self.port, h, percent_encode(code)
        )
    }

    pub fn start(&self) -> String {
        let code = phonebox_security::random_token(16);
        self.claims.lock().unwrap().push(Claim {
            code: code.clone(),
            expires: Instant::now() + Duration::from_secs(300),
            failures: 0,
        });
        code
    }

    pub fn claim(&self, code: &str) -> bool {
        let mut claims = self.claims.lock().unwrap();
        claims.retain(|c| c.expires > Instant::now() && c.failures < 10);
        if let Some(idx) = claims.iter().position(|c| eq_constant(&c.code, code)) {
            let ok = claims[idx].expires > Instant::now();
            claims.remove(idx);
            return ok;
        }
        for c in claims.iter_mut() { c.failures += 1; }
        false
    }

    pub fn status(&self) -> usize { self.claims.lock().unwrap().len() }

    pub fn qr_svg(&self, code: &str, hosts: &[String]) -> Option<String> {
        let url = self.link(code, hosts);
        let qr = qrcode::QrCode::new(url.as_bytes()).ok()?;
        Some(qr.render::<qrcode::render::svg::Color>().quiet_zone(false).build())
    }

    /// The token issued after a successful claim.
    pub fn token(&self) -> String { phonebox_security::random_token(32) }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}
