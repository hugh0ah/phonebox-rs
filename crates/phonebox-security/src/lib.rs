//! TLS certificate generation and wire-compatible authentication helpers.
//!
//! The Android app pins SHA-256 of the leaf certificate DER. Keeping the same
//! algorithm (ECDSA P-256) and storing the PEM/key in the agent data directory
//! lets an unmodified PhoneBox APK talk to this Rust agent.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const AGENT_VERSION: &str = "0.9.32";

#[derive(Clone, Debug)]
pub struct AgentCertificate {
    pub cert_pem: String,
    pub key_pem: String,
    pub fingerprint: String,
}

fn owner_only(_path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
}

/// Generate (or load) the self-signed certificate used by both the USB and LAN listeners.
pub fn load_or_create(data_dir: &Path) -> Result<AgentCertificate, String> {
    let cert_path: PathBuf = data_dir.join("lan-cert.pem");
    let key_path: PathBuf = data_dir.join("lan-key.pem");
    let fp_path: PathBuf = data_dir.join("lan-fp.txt");

    if cert_path.exists() && key_path.exists() && fp_path.exists() {
        return Ok(AgentCertificate {
            cert_pem: fs::read_to_string(&cert_path).map_err(|e| e.to_string())?,
            key_pem: fs::read_to_string(&key_path).map_err(|e| e.to_string())?,
            fingerprint: fs::read_to_string(&fp_path)
                .map_err(|e| e.to_string())?
                .trim()
                .to_string(),
        });
    }

    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "phonebox".to_string());
    let cn = format!("PhoneBox agent ({host})");

    let mut params =
        rcgen::CertificateParams::new(vec![cn.clone()]).map_err(|e| format!("cert params: {e}"))?;
    params.is_ca = rcgen::IsCa::NoCa;
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("key: {e}"))?;
    let now = time_now();
    params.not_before = time_from_epoch(now - 3600);
    params.not_after = time_from_epoch(now + 20 * 365 * 24 * 3600);
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("self signed: {e}"))?;

    let cert_pem = cert.pem();
    let key_pem = key.serialize_pem();
    let der = cert.der();
    let fingerprint = hex::encode(Sha256::digest(der.as_ref()));

    fs::write(&cert_path, &cert_pem).map_err(|e| e.to_string())?;
    fs::write(&key_path, &key_pem).map_err(|e| e.to_string())?;
    fs::write(&fp_path, &fingerprint).map_err(|e| e.to_string())?;
    owner_only(&cert_path);
    owner_only(&key_path);
    owner_only(&fp_path);

    tracing::info!("generated PhoneBox certificate {cn} ({fingerprint})");
    Ok(AgentCertificate {
        cert_pem,
        key_pem,
        fingerprint,
    })
}

fn time_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn time_from_epoch(secs: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(secs)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

/// Constant-time comparison of bearer tokens and pinned hashes.
pub fn eq_constant(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

pub fn random_token(bytes: usize) -> String {
    use base64::Engine;
    let mut buf = vec![0u8; bytes];
    let _ = getrandom::getrandom(&mut buf);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}
