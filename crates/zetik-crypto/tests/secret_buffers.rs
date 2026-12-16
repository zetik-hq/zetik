//! Owned secret buffers: content access and redacted `Debug`.

// Rust guideline compliant 2026-12-12

use zetik_crypto::{SecretBytes, SecretString};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<SecretBytes>();
    assert_send_sync::<SecretString>();
};

#[test]
fn secret_bytes_expose_content_but_never_print_it() {
    let mut secret = SecretBytes::zeroed(4);
    assert_eq!(secret.as_slice(), &[0, 0, 0, 0]);
    secret
        .as_mut_slice()
        .copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(secret.as_slice(), &[0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(secret.len(), 4);
    assert!(!secret.is_empty());
    assert!(SecretBytes::new(Vec::new()).is_empty());

    let printed = format!("{secret:?}");
    assert_eq!(printed, "SecretBytes([REDACTED; 4])");
    assert!(!printed.contains("222"), "decimal 0xde must not leak");
}

#[test]
fn secret_string_exposes_content_but_never_prints_it() {
    let secret = SecretString::new("hunter2-not-a-real-secret".to_owned());
    assert_eq!(secret.as_str(), "hunter2-not-a-real-secret");
    let printed = format!("{secret:?}");
    assert_eq!(printed, "SecretString([REDACTED])");
    assert!(!printed.contains("hunter2"));
}
