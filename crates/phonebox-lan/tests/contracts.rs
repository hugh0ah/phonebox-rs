use phonebox_lan::{allowed_over_lan, allowed_over_usb, authorize, bearer, check_code, is_pairing_claim, is_webhook, Access, LanConfig, Pairing};

#[test]
fn lan_allow_list_matches_the_original_vectors() {
    let allowed = [
        "/api/state", "/api/stream", "/api/run/terminal", "/api/apps", "/api/apps/open",
        "/api/feeds", "/api/feeds/open", "/api/photos", "/api/photos/0123456789abcdef",
        "/api/steam", "/api/steam/avatar", "/api/steam/library", "/api/steam/cover",
        "/api/steam/launch", "/api/lyrics", "/api/llamaswap", "/api/push/temperature",
        "/api/pair/claim", "/api/shortcuts/icon", "/api/config", "/api/work", "/api/media",
        "/api/volume/0", "/api/controls/state", "/api/bridge/stream",
    ];
    for path in allowed {
        assert!(allowed_over_lan(path), "should be allowed: {path}");
    }
    let denied = [
        "/api/steam/other", "/api/steam/library/x", "/api/steam/games", "/api/lyrics/search",
        "/api/settings", "/api/pair", "/api/pair/start", "/api/pair/cancel", "/api/pair/status",
        "/api/pair/claim/x", "/api/shortcuts/test", "/api/settings/shortcut-icon",
        "/api/claude/hook", "/api/codex/hook", "/api/obs-test", "/api/ha/test", "/api/phones",
        "/api/rules/test", "/panel/main.js", "/", "/api/info", "/api/latency",
    ];
    for path in denied {
        assert!(!allowed_over_lan(path), "must stay local-only: {path}");
    }
    assert!(is_webhook("/api/push/ci"));
    assert!(is_webhook("/api/notify"));
    assert!(!is_webhook("/api/state"));
    assert!(is_pairing_claim("POST", "/api/pair/claim"));
    assert!(!is_pairing_claim("GET", "/api/pair/claim"));
}

#[test]
fn usb_adds_only_get_pair_and_proxy() {
    assert!(allowed_over_usb("GET", "/api/pair"));
    assert!(allowed_over_usb("GET", "/api/proxy"));
    assert!(!allowed_over_usb("POST", "/api/proxy"));
    assert!(!allowed_over_usb("GET", "/api/settings"));
    assert!(!allowed_over_usb("PUT", "/api/settings"));
    assert!(!allowed_over_usb("GET", "/api/info"));
    assert!(allowed_over_usb("GET", "/api/state"));
    assert!(allowed_over_usb("POST", "/api/run/sc1"));
}

#[test]
fn bearer_is_exact_case_sensitive_and_not_trimmed() {
    let key = "k3Y_0123456789abcdefghijklmnopqrstuvwxyzABCD";
    assert!(bearer(Some("Bearer abc123"), "abc123"));
    assert!(!bearer(Some("Bearer abc12"), "abc123"));
    assert!(!bearer(Some("abc123"), "abc123"));
    assert!(!bearer(None, "abc123"));
    assert!(!bearer(Some("bearer abc123"), "abc123"));
    assert!(!bearer(Some("Bearer "), "abc123"));
    assert!(bearer(Some(&format!("Bearer {key}")), key));
}

#[test]
fn check_code_is_first_eight_hex_chars_uppercase_and_grouped() {
    let fp = format!("ab12cd34{}", "0".repeat(56));
    assert_eq!(check_code(&fp), "AB12 CD34");
}

#[test]
fn pairing_link_keeps_everything_in_the_fragment() {
    let p = Pairing::new("ab12".into(), 8766, "Desk PC & co".into());
    let link = p.link("CODE_x-1", &["192.168.1.10".into(), "100.64.0.7".into()]);
    assert_eq!(link, "https://ersinkoc.github.io/phonebox/pair/#v=1&pc=Desk%20PC%20%26%20co&fp=ab12&port=8766&h=192.168.1.10,100.64.0.7&c=CODE_x-1");
    let qr = p.qr_svg("CODE_x-1", &["192.168.1.10".into()]).unwrap();
    assert!(qr.starts_with('<') && qr.contains("svg"));
}

#[test]
fn authorization_tiers_and_shared_keys() {
    let lan = LanConfig { enabled: true, port: 8766, token: "phone-tok".into(), webhook_token: "hook-tok".into() };
    assert_eq!(authorize(&lan, "GET", "/api/state", "", Some("Bearer phone-tok"), None), Access::Phone);
    assert_eq!(authorize(&lan, "POST", "/api/push/ci", "", None, Some("hook-tok")), Access::Webhook);
    assert_eq!(authorize(&lan, "GET", "/api/state", "", Some("Bearer hook-tok"), None), Access::Denied);
    assert_eq!(authorize(&lan, "POST", "/api/pair/claim", "", None, None), Access::PairingClaim);
    assert_eq!(authorize(&lan, "GET", "/api/state", "https://evil.example", Some("Bearer phone-tok"), None), Access::Denied);

    let shared = LanConfig { enabled: true, port: 8766, token: "same-tok".into(), webhook_token: "same-tok".into() };
    assert_eq!(authorize(&shared, "GET", "/api/state", "", Some("Bearer same-tok"), None), Access::Denied);
    assert_eq!(authorize(&shared, "POST", "/api/push/ci", "", Some("Bearer same-tok"), None), Access::Webhook);

    let off = LanConfig { enabled: false, port: 8766, token: "phone-tok".into(), webhook_token: "hook-tok".into() };
    assert_eq!(authorize(&off, "GET", "/api/state", "", Some("Bearer phone-tok"), None), Access::Denied);
}
