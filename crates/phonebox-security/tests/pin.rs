use phonebox_security::{eq_constant, load_or_create};

#[test]
fn certificate_pin_is_64_lowercase_hex_digits() {
    let dir = std::env::temp_dir().join(format!("phonebox-pin-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let cert = load_or_create(&dir).unwrap();
    assert_eq!(cert.fingerprint.len(), 64);
    assert_eq!(cert.fingerprint, cert.fingerprint.to_lowercase());
    assert!(hex::decode(&cert.fingerprint).is_ok(), "pin must be plain hex");
    assert!(cert.cert_pem.contains("BEGIN CERTIFICATE"));
    assert!(cert.key_pem.contains("PRIVATE KEY"));
    // Re-loading must keep the exact same pin.
    let again = load_or_create(&dir).unwrap();
    assert_eq!(cert.fingerprint, again.fingerprint);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn constant_time_compare_semantics() {
    assert!(eq_constant("abc123", "abc123"));
    assert!(!eq_constant("abc12", "abc123"));
    assert!(!eq_constant("abc1234", "abc123"));
    assert!(eq_constant("", "")); // raw compare; callers reject empty tokens
    assert!(eq_constant("a", "a"));
}
