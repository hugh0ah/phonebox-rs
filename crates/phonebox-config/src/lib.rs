//! Configuration store compatible with PhoneBox `config.json`.
//!
//! The whole document is kept as a `serde_json::Value` so that unknown and
//! user-customised sections survive a read-modify-write round trip untouched.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct Conflict;

pub const CONFLICT_MESSAGE: &str = "The settings were changed in another tab or window after this one loaded them. Reload the page to see them; the changes made here were not saved.";

/// Deep-merge `incoming` into `base`.
///
/// Objects merge key by key (unknown nested fields are never dropped), arrays
/// and scalars are replaced so that deleting a page or shortcut still works.
pub fn merge(base: &mut Value, incoming: &Value) {
    match (base, incoming) {
        (Value::Object(b), Value::Object(i)) => {
            for (key, value) in i {
                if let Some(existing) = b.get_mut(key) {
                    merge(existing, value);
                } else {
                    b.insert(key.clone(), value.clone());
                }
            }
        }
        (slot, value) => *slot = value.clone(),
    }
}

/// Accept the same JSONC syntax as the original agent: `//` comments and
/// trailing commas are skipped. Strings are left untouched (URLs may contain //).
pub fn strip_jsonc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    let mut comment = false;
    while let Some(c) = chars.next() {
        if comment {
            if c == '\n' { comment = false; out.push('\n'); }
            continue;
        }
        if in_string {
            out.push(c);
            if escaped { escaped = false; }
            else if c == '\\' { escaped = true; }
            else if c == '"' { in_string = false; }
            continue;
        }
        if c == '"' { in_string = true; out.push(c); continue; }
        if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            comment = true;
            continue;
        }
        if c == ',' {
            let mut ahead = chars.clone();
            while let Some(n) = ahead.peek() {
                if n.is_whitespace() { ahead.next(); } else { break; }
            }
            if matches!(ahead.peek(), Some('}') | Some(']')) { continue; }
        }
        out.push(c);
    }
    out
}

fn config_dir() -> PathBuf {
    if let Ok(p) = std::env::var("PHONEBOX_CONFIG_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("PhoneBox");
        }
    }
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".config").join("PhoneBox");
        }
    }
    #[cfg(not(unix))]
    {
        if let Ok(home) = std::env::var("USERPROFILE") {
            return PathBuf::from(home)
                .join("AppData")
                .join("Roaming")
                .join("PhoneBox");
        }
    }
    PathBuf::from("PhoneBox")
}

fn data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("PhoneBox");
        }
    }
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("PhoneBox");
        }
    }
    #[cfg(not(unix))]
    {
        if let Ok(home) = std::env::var("USERPROFILE") {
            return PathBuf::from(home)
                .join("AppData")
                .join("Local")
                .join("PhoneBox");
        }
    }
    PathBuf::from("PhoneBox")
}

pub fn paths() -> (PathBuf, PathBuf, PathBuf) {
    let dir = config_dir();
    (dir.join("config.json"), data_dir(), dir)
}

fn stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_else(|_| {
            SystemTime::now()
                .elapsed()
                .unwrap_or_default()
                .as_nanos()
                .to_string()
        })
}

fn file_stamp(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_else(stamp)
}

fn set_owner_only(_path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
}

pub struct ConfigStore {
    path: PathBuf,
    value: Mutex<Value>,
    version: Mutex<String>,
}

impl ConfigStore {
    pub fn load() -> Result<Self, String> {
        let (path, data, dir) = paths();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::create_dir_all(&data);
        let value = match fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                serde_json::from_str(&strip_jsonc(&text)).map_err(|e| format!("bad config: {e}"))?
            }
            Err(_) => json!({}),
        };
        let version = file_stamp(&path);
        Ok(Self {
            path,
            value: Mutex::new(value),
            version: Mutex::new(version),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> Value {
        self.value.lock().unwrap().clone()
    }

    pub fn version(&self) -> String {
        self.version.lock().unwrap().clone()
    }

    pub fn put(&self, value: Value, expected: Option<&str>) -> Result<String, Conflict> {
        let current = self.version();
        if let Some(expected) = expected {
            // Missing or unparseable headers are never a conflict in the original agent.
            if let (Ok(e), Ok(v)) = (expected.parse::<u128>(), current.parse::<u128>()) {
                if e != v { return Err(Conflict); }
            }
        }
        let mut merged = self.value.lock().unwrap().clone();
        merge(&mut merged, &value);
        self.write(merged, &current)
    }

    /// Replaces the whole document. The settings API merges so unknown keys in
    /// a patch survive; the tree editor sends the complete document and may
    /// delete keys, so it needs an exact write.
    pub fn replace(&self, value: Value, expected: Option<&str>) -> Result<String, Conflict> {
        if !value.is_object() { return Err(Conflict); }
        let current = self.version();
        if let Some(expected) = expected {
            if let (Ok(e), Ok(v)) = (expected.parse::<u128>(), current.parse::<u128>()) {
                if e != v { return Err(Conflict); }
            }
        }
        self.write(value, &current)
    }

    fn write(&self, value: Value, current: &str) -> Result<String, Conflict> {
        let bytes = serde_json::to_vec_pretty(&value).map_err(|_| Conflict)?;
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, &bytes).map_err(|_| Conflict)?;
        set_owner_only(&tmp);
        if self.path.exists() {
            let _ = fs::copy(&self.path, self.path.with_extension("bak"));
        }
        fs::rename(&tmp, &self.path).map_err(|_| Conflict)?;
        set_owner_only(&self.path);
        // Always move the version forward, even for writes within one clock tick.
        let next = current.parse::<u128>().unwrap_or(0).saturating_add(1);
        let version = std::cmp::max(file_stamp(&self.path).parse::<u128>().unwrap_or(0), next).to_string();
        *self.value.lock().unwrap() = value;
        *self.version.lock().unwrap() = version.clone();
        tracing::info!("settings saved");
        Ok(version)
    }

    /// Pick a top-level object field, creating it if missing.
    pub fn section_mut<'a>(value: &'a mut Value, name: &str) -> &'a mut Value {
        let obj = value.as_object_mut().expect("config root is an object");
        obj.entry(name).or_insert_with(|| json!({}))
    }
}

pub fn get_bool(value: &Value, section: &str, key: &str, default: bool) -> bool {
    value
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

pub fn get_u64(value: &Value, section: &str, key: &str, default: u64) -> u64 {
    value
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(default)
}

pub fn get_str<'a>(value: &'a Value, section: &str, key: &str, default: &'a str) -> &'a str {
    value
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(Value::as_str)
        .unwrap_or(default)
}
