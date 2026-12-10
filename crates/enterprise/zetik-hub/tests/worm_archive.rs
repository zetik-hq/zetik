//! Integration tests for pure-Rust `SigV4` S3 Object Lock WORM archiving and outbox recovery.

use std::env;

use zetik_hub::{
    DEFAULT_WORM_RETENTION_DAYS, HubError, ObjectLockMode, S3WormClient, S3WormConfig,
    S3WormFakeHandle, WormDeploymentProfile,
};

#[tokio::test]
async fn s3_worm_client_signs_sigv4_and_enforces_compliance_immutability() {
    let fake = S3WormFakeHandle::start(
        "eu-west-1",
        "zetik-worm-prod",
        "AKIAZETIKTEST0001",
        "super-secret-s3-signing-key-2026",
    )
    .await
    .expect("in-process S3 Object Lock fake should start");

    let cfg = S3WormConfig::production(
        fake.endpoint_url(),
        "eu-west-1",
        "zetik-worm-prod",
        "AKIAZETIKTEST0001",
        "super-secret-s3-signing-key-2026",
    );
    assert_eq!(cfg.object_lock_mode, ObjectLockMode::Compliance);
    assert_eq!(cfg.retention_days, DEFAULT_WORM_RETENTION_DAYS);

    // Redacted Debug must never leak S3 secret access key.
    let cfg_dbg = format!("{cfg:?}");
    assert!(!cfg_dbg.contains("super-secret-s3-signing-key-2026"));
    assert!(cfg_dbg.contains("[REDACTED]"));

    let client = S3WormClient::new(cfg).expect("production COMPLIANCE config should validate");

    // HeadBucket succeeds with valid SigV4 signature.
    client
        .head_bucket()
        .await
        .expect("HeadBucket should succeed on configured bucket");

    // PutObject writes immutable COMPLIANCE object and GetObject returns exact bytes + headers.
    let payload = b"sealed-ledger-segment-bytes-v1".to_vec();
    let put = client
        .put_object(
            "tenants/ten_1/segments/seg-0001.zst",
            "application/zstd",
            payload.clone(),
        )
        .await
        .expect("PutObject should succeed with SigV4 + Object Lock headers");
    assert_eq!(put.retention_mode, ObjectLockMode::Compliance);
    assert_eq!(put.key, "tenants/ten_1/segments/seg-0001.zst");

    let got = client
        .get_object("tenants/ten_1/segments/seg-0001.zst")
        .await
        .expect("GetObject should retrieve archived payload");
    assert_eq!(got.body, payload);
    assert_eq!(got.retention_mode, Some(ObjectLockMode::Compliance));
    assert_eq!(got.retain_until.as_deref(), Some(put.retain_until.as_str()));

    // COMPLIANCE immutability: overwriting an existing COMPLIANCE object is rejected.
    let overwrite_err = client
        .put_object(
            "tenants/ten_1/segments/seg-0001.zst",
            "application/zstd",
            b"tampered-bytes".to_vec(),
        )
        .await
        .expect_err("overwriting COMPLIANCE object must be rejected");
    assert!(matches!(overwrite_err, HubError::Unauthorized(_)));

    // COMPLIANCE immutability: shortening retention via PutObjectRetention is rejected.
    let shorten_err = client
        .put_object_retention(
            "tenants/ten_1/segments/seg-0001.zst",
            ObjectLockMode::Compliance,
            "2026-01-01T00:00:00Z",
        )
        .await
        .expect_err("shortening COMPLIANCE retention must be rejected");
    assert!(matches!(shorten_err, HubError::Unauthorized(_)));

    // Extending COMPLIANCE retention further into the future succeeds.
    client
        .put_object_retention(
            "tenants/ten_1/segments/seg-0001.zst",
            ObjectLockMode::Compliance,
            "2099-12-31T23:59:59Z",
        )
        .await
        .expect("extending COMPLIANCE retention should succeed");

    // Wrong signing key is rejected by SigV4 verification.
    let bad_cfg = S3WormConfig::production(
        fake.endpoint_url(),
        "eu-west-1",
        "zetik-worm-prod",
        "AKIAZETIKTEST0001",
        "wrong-secret-key",
    );
    let bad_client = S3WormClient::new(bad_cfg).expect("bad key config syntax is valid");
    let sig_err = bad_client
        .head_bucket()
        .await
        .expect_err("invalid SigV4 signature must be rejected");
    assert!(matches!(sig_err, HubError::Unauthorized(_)));

    fake.shutdown().await;
}

#[tokio::test]
async fn governance_mode_requires_explicit_non_production_profile() {
    let fake = S3WormFakeHandle::start("us-east-1", "zetik-staging", "AKIASTAGE", "stage-secret")
        .await
        .expect("fake S3 server should start");

    let mut prod_cfg = S3WormConfig::production(
        fake.endpoint_url(),
        "us-east-1",
        "zetik-staging",
        "AKIASTAGE",
        "stage-secret",
    );
    prod_cfg.object_lock_mode = ObjectLockMode::Governance;
    let err = S3WormClient::new(prod_cfg.clone())
        .expect_err("GOVERNANCE must be rejected in Production profile");
    assert!(matches!(err, HubError::InvalidInput(_)));

    prod_cfg.deployment_profile = WormDeploymentProfile::NonProduction;
    let staging_client = S3WormClient::new(prod_cfg)
        .expect("GOVERNANCE should be permitted when NonProduction is explicitly configured");

    let put = staging_client
        .put_object(
            "staging/test.bin",
            "application/octet-stream",
            b"ok".to_vec(),
        )
        .await
        .expect("GOVERNANCE PutObject should succeed in NonProduction profile");
    assert_eq!(put.retention_mode, ObjectLockMode::Governance);

    fake.shutdown().await;
}

#[test]
fn https_s3_endpoint_rejects_missing_ca_pem() {
    let cfg = S3WormConfig::production(
        "https://s3.eu-west-1.example.invalid",
        "eu-west-1",
        "zetik-worm-strict",
        "AKIASTRICT",
        "strict-secret",
    );
    let err = S3WormClient::new(cfg)
        .expect_err("HTTPS S3 endpoint without ca_pem must fail closed with TLS error");
    assert!(
        matches!(err, HubError::Tls(_)),
        "expected HubError::Tls, got {err:?}"
    );
}

#[tokio::test]
#[ignore = "requires external MinIO instance with Object Lock enabled (ZETIK_MINIO_ENDPOINT)"]
async fn minio_object_lock_compatibility() {
    let endpoint =
        env::var("ZETIK_MINIO_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:9000".to_owned());
    let region = env::var("ZETIK_MINIO_REGION").unwrap_or_else(|_| "us-east-1".to_owned());
    let bucket = env::var("ZETIK_MINIO_BUCKET").unwrap_or_else(|_| "zetik-worm-test".to_owned());
    let access_key = env::var("ZETIK_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".to_owned());
    let secret_key = env::var("ZETIK_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".to_owned());

    let mut cfg = S3WormConfig::production(endpoint, region, bucket, access_key, secret_key);
    cfg.deployment_profile = WormDeploymentProfile::NonProduction;
    cfg.object_lock_mode = ObjectLockMode::Governance;
    cfg.retention_days = 1;

    let client = S3WormClient::new(cfg).expect("MinIO config should validate");
    client
        .head_bucket()
        .await
        .expect("MinIO bucket should exist");

    let key = format!("minio-compat/test-{}.bin", std::process::id());
    let payload = b"zetik-minio-object-lock-check".to_vec();
    client
        .put_object(&key, "application/octet-stream", payload.clone())
        .await
        .expect("MinIO PutObject with Object Lock should succeed");
    let got = client
        .get_object(&key)
        .await
        .expect("MinIO GetObject should succeed");
    assert_eq!(got.body, payload);
}
