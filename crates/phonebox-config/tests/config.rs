use phonebox_config::{strip_jsonc, ConfigStore, CONFLICT_MESSAGE};
use serde_json::{json, Value};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn isolated_store(name: &str) -> (ConfigStore, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("phonebox-config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let config_dir = root.join("config");
    std::fs::create_dir_all(config_dir.join("data")).unwrap();
    std::env::set_var("PHONEBOX_CONFIG_DIR", &config_dir);
    std::env::set_var("XDG_DATA_HOME", root.join("data"));
    let file = config_dir.join("config.json");
    (ConfigStore::load().unwrap(), file)
}

#[test]
fn version_header_missing_equal_stale_and_exact_message() {
    let _g = ENV_LOCK.lock().unwrap();
    let (store, _) = isolated_store("version");
    let v1 = store.version();
    assert!(v1.parse::<u128>().unwrap() > (1u128 << 53), "version must exceed 2^53");

    let first = json!({ "night": { "start": "01:00" } });
    assert!(store.put(first.clone(), None).is_ok(), "missing header never conflicts");
    let v2 = store.version();
    assert_ne!(v1, v2);

    assert!(store.put(json!({ "night": { "start": "02:00" } }), Some(&v2)).is_ok(), "equal header saves");
    let v3 = store.version();
    assert_ne!(v2, v3, "every write advances the version");

    let err = store.put(json!({ "night": { "start": "03:00" } }), Some(&v1)).unwrap_err();
    assert_eq!(format!("{err:?}"), "Conflict");
    assert_eq!(CONFLICT_MESSAGE, "The settings were changed in another tab or window after this one loaded them. Reload the page to see them; the changes made here were not saved.");

    // Unparseable headers are treated as absent.
    assert!(store.put(json!({ "night": { "start": "04:00" } }), Some("not-a-number")).is_ok());
    assert_eq!(store.get()["night"]["start"], "04:00");
}

#[test]
fn emoji_and_unicode_survive_without_bom() {
    let _g = ENV_LOCK.lock().unwrap();
    let (store, file) = isolated_store("utf8");
    let icons = ["⌨️", "⚙️", "✂️", "✳️", "🏠", "DB", "İş", "â custom", "λ"];
    let mut cfg = json!({
        "pages": [{ "id": "home", "icon": "🏠", "title": "Türkçe — 日本語" }],
        "shortcuts": [{ "id": "terminal", "label": "Français", "icon": "⌨️", "cmd": "private-command" }]
    });
    for icon in icons {
        cfg["extra"][icon] = json!(icon);
    }
    store.put(cfg, None).unwrap();

    let bytes = std::fs::read(&file).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "no UTF-8 BOM");
    let text = String::from_utf8(bytes.clone()).unwrap();
    for icon in icons {
        assert!(text.contains(icon), "literal icon must be readable: {icon}");
    }
    let loaded = store.get();
    assert_eq!(loaded["pages"][0]["title"], "Türkçe — 日本語");
    assert_eq!(loaded["shortcuts"][0]["label"], "Français");
    assert_eq!(loaded["pages"][0]["icon"], "🏠");
    assert_eq!(loaded["shortcuts"][0]["icon"], "⌨️");
    let latin1: String = bytes.iter().map(|b| *b as char).collect();
    assert!(latin1.contains("⌨️") || latin1.contains("â"),
        "bytes decoded as Latin1 must not contain '?' replacements");
    assert!(!String::from_utf8_lossy(&bytes).contains("??"));
}

#[test]
fn saving_partial_settings_never_drops_backup_structure() {
    let _g = ENV_LOCK.lock().unwrap();
    let backup_path = r"C:\Users\alvarezherrera\Documents\proyecto\phonebox-config-backup-20261129-235056\config.json";
    let text = std::fs::read_to_string(backup_path).unwrap();
    let backup: Value = serde_json::from_str(&text).unwrap();
    let (store, _) = isolated_store("merge");
    store.put(backup.clone(), None).unwrap();

    // A settings page (or script) saves only one nested setting.
    let mut partial = json!({});
    partial["opencode"]["sessions"] = json!(true);
    partial["controls"]["plexPlayerUrl"] = json!("http://127.0.0.1:32501");
    store.put(partial, None).unwrap();

    let after = store.get();
    assert_eq!(after["controls"]["plexPlayerUrl"], "http://127.0.0.1:32501", "explicit change must apply");
    assert_eq!(after["controls"]["allowListening"], backup["controls"]["allowListening"], "nested unknown field kept");
    assert_eq!(after["controls"]["allowPower"], backup["controls"]["allowPower"]);
    assert_eq!(after["controls"]["actions"], backup["controls"]["actions"]);
    assert_eq!(after["controls"]["profiles"], backup["controls"]["profiles"]);
    assert_eq!(after["pages"], backup["pages"], "pages/layout preserved");
    assert_eq!(after["shortcuts"], backup["shortcuts"], "buttons preserved");
    assert_eq!(after["display"], backup["display"]);
    assert_eq!(after["rules"], backup["rules"]);
}

#[test]
fn comments_trailing_commas_and_urls_are_parsed() {
    let jsonc = r#"{
      // a comment
      "weather": { "city": "Tallinn", "url": "https://example.com/a//b", },
      "night": { "start": "01:00", },
    }"#;
    let stripped = strip_jsonc(jsonc);
    let v: Value = serde_json::from_str(&stripped).unwrap();
    assert_eq!(v["weather"]["url"], "https://example.com/a//b");
    assert_eq!(v["night"]["start"], "01:00");
}
