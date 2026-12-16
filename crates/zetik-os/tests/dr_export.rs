//! `.zdr` export to a directory and to a mock S3 Object Lock server with `SigV4`.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use tempfile::tempdir;
use zetik_crypto::{compute_hmac_sha256, compute_sha256};
use zetik_os::{
    DrError, DrExportLocation, DrExportTarget, OsError, S3ObjectLockTarget, export_zdr,
    export_zdr_to_dir, zdr_archive_name,
};

/// 2026-12-12T10:00:00.000Z
const NOW_MS: i64 = 1_797_069_600_000;
const ACCESS_KEY: &str = "AKIDEXAMPLE";
const SECRET: &str = "wJalrXUtnFEMI-test-secret";
const REGION: &str = "eu-west-3";
const BUCKET: &str = "zetik-dr";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[test]
fn archive_name_is_derived_from_the_creation_time() {
    assert_eq!(zdr_archive_name(NOW_MS), "zetik-dr-20261212T100000Z.zdr");
}

#[test]
fn directory_export_writes_and_verifies_the_archive() {
    let dir = tempdir().expect("tempdir");
    let archive = b"ZTK\x01DR\0\0 sealed bytes".to_vec();
    let target = DrExportTarget::Directory(dir.path().to_path_buf());
    let receipt =
        export_zdr(&target, "zetik-dr-20261212T100000Z.zdr", &archive, NOW_MS).expect("export");
    let expected = dir.path().join("zetik-dr-20261212T100000Z.zdr");
    assert_eq!(receipt.location, DrExportLocation::File(expected.clone()));
    assert_eq!(receipt.bytes, 21);
    assert_eq!(fs::read(&expected).expect("read"), archive);
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .expect("list")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(leftovers.len(), 1, "no partial file stays behind");
}

#[test]
fn directory_export_never_replaces_an_existing_archive() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("a.zdr"), b"old").expect("seed");
    let err = export_zdr_to_dir(dir.path(), "a.zdr", b"new").expect_err("must refuse");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");
    assert_eq!(fs::read(dir.path().join("a.zdr")).expect("read"), b"old");
}

#[test]
fn directory_export_refuses_escaping_names() {
    let dir = tempdir().expect("tempdir");
    for name in ["../escape.zdr", "sub/x.zdr", ".hidden.zdr", "plain.txt", ""] {
        let err = export_zdr_to_dir(dir.path(), name, b"x").expect_err(name);
        assert!(
            matches!(err, DrError::Os(OsError::InvalidName { .. })),
            "{name}: {err:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn directory_export_refuses_symlinked_directory_and_destination() {
    let dir = tempdir().expect("tempdir");
    let outside = tempdir().expect("outside");
    let link = dir.path().join("mnt");
    std::os::unix::fs::symlink(outside.path(), &link).expect("symlink dir");
    let err = export_zdr_to_dir(&link, "a.zdr", b"x").expect_err("symlinked dir");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );

    let victim = outside.path().join("victim");
    fs::write(&victim, b"keep").expect("victim");
    std::os::unix::fs::symlink(&victim, dir.path().join("b.zdr")).expect("symlink file");
    let err = export_zdr_to_dir(dir.path(), "b.zdr", b"x").expect_err("symlinked dest");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );
    assert_eq!(fs::read(&victim).expect("read"), b"keep");

    std::os::unix::fs::symlink(&victim, dir.path().join("c.zdr.partial")).expect("symlink tmp");
    let err = export_zdr_to_dir(dir.path(), "c.zdr", b"x").expect_err("symlinked temp");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );
    assert_eq!(fs::read(&victim).expect("read"), b"keep");
}

/// A request as the mock S3 server received it.
struct Captured {
    request_line: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    signature_valid: bool,
}

/// Recomputes AWS `SigV4` from the received request, independently of the client.
fn verify_sigv4(method: &str, uri: &str, headers: &BTreeMap<String, String>, secret: &str) -> bool {
    let Some(auth) = headers.get("authorization") else {
        return false;
    };
    let Some(rest) = auth.strip_prefix("AWS4-HMAC-SHA256 ") else {
        return false;
    };
    let mut fields = BTreeMap::new();
    for part in rest.split(", ") {
        if let Some((k, v)) = part.split_once('=') {
            fields.insert(k, v);
        }
    }
    let (Some(credential), Some(signed), Some(signature)) = (
        fields.get("Credential"),
        fields.get("SignedHeaders"),
        fields.get("Signature"),
    ) else {
        return false;
    };
    let mut cred = credential.splitn(2, '/');
    let _access = cred.next();
    let scope = cred.next().unwrap_or_default();
    let mut scope_parts = scope.split('/');
    let date = scope_parts.next().unwrap_or_default();
    let region = scope_parts.next().unwrap_or_default();
    let mut canonical_headers = String::new();
    for name in signed.split(';') {
        let value = headers.get(name).map_or("", String::as_str);
        canonical_headers.push_str(name);
        canonical_headers.push(':');
        canonical_headers.push_str(value.trim());
        canonical_headers.push('\n');
    }
    let payload_hash = headers
        .get("x-amz-content-sha256")
        .map_or("", String::as_str);
    let canonical = format!("{method}\n{uri}\n\n{canonical_headers}\n{signed}\n{payload_hash}");
    let amz_date = headers.get("x-amz-date").map_or("", String::as_str);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&compute_sha256(canonical.as_bytes()))
    );
    let k = compute_hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k = compute_hmac_sha256(&k, region.as_bytes());
    let k = compute_hmac_sha256(&k, b"s3");
    let k = compute_hmac_sha256(&k, b"aws4_request");
    hex(&compute_hmac_sha256(&k, to_sign.as_bytes())) == *signature
}

/// Serves one request on 127.0.0.1; answers 200 when the signature is valid, else 403.
fn spawn_mock_s3() -> (String, mpsc::Receiver<Captured>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut request_line = String::new();
        reader.read_line(&mut request_line).expect("line");
        let request_line = request_line.trim_end().to_owned();
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("header");
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').expect("header colon");
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
        let len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0_u8; len];
        reader.read_exact(&mut body).expect("body");
        let mut parts = request_line.split(' ');
        let method = parts.next().unwrap_or_default().to_owned();
        let uri = parts.next().unwrap_or_default().to_owned();
        let signature_valid = verify_sigv4(&method, &uri, &headers, SECRET);
        let reply: &[u8] = if signature_valid {
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
        } else {
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 24\r\n\r\nSignatureDoesNotMatch..."
        };
        let mut writer = stream;
        writer.write_all(reply).expect("reply");
        let _ = tx.send(Captured {
            request_line,
            headers,
            body,
            signature_valid,
        });
    });
    (format!("http://{addr}"), rx)
}

#[test]
fn s3_export_sends_a_valid_sigv4_object_lock_put() {
    let (endpoint, rx) = spawn_mock_s3();
    let target = S3ObjectLockTarget::new(&endpoint, BUCKET, REGION, ACCESS_KEY, SECRET)
        .expect("target")
        .allow_plain_http()
        .with_key_prefix("site-a")
        .expect("prefix");
    let archive = b"sealed zdr payload".to_vec();
    let receipt = export_zdr(
        &DrExportTarget::S3(target),
        "zetik-dr-20261212T100000Z.zdr",
        &archive,
        NOW_MS,
    )
    .expect("export");
    assert_eq!(
        receipt.location,
        DrExportLocation::S3Object {
            bucket: BUCKET.to_owned(),
            key: "site-a/zetik-dr-20261212T100000Z.zdr".to_owned(),
            retain_until: "2027-03-12T10:00:00.000Z".to_owned(),
        }
    );

    let got = rx.recv().expect("captured");
    assert!(got.signature_valid, "mock server rejected the signature");
    assert_eq!(
        got.request_line,
        "PUT /zetik-dr/site-a/zetik-dr-20261212T100000Z.zdr HTTP/1.1"
    );
    assert_eq!(got.body, archive);
    let h = &got.headers;
    assert_eq!(h["x-amz-date"], "20261212T100000Z");
    assert_eq!(h["x-amz-object-lock-mode"], "COMPLIANCE");
    assert_eq!(
        h["x-amz-object-lock-retain-until-date"],
        "2027-03-12T10:00:00.000Z"
    );
    assert_eq!(h["x-amz-content-sha256"], hex(&compute_sha256(&archive)));
    assert_eq!(
        h["x-amz-checksum-sha256"],
        BASE64.encode(compute_sha256(&archive))
    );
    let auth = &h["authorization"];
    assert!(
        auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261212/eu-west-3/s3/aws4_request, \
             SignedHeaders=host;x-amz-checksum-sha256;x-amz-content-sha256;x-amz-date;\
             x-amz-object-lock-mode;x-amz-object-lock-retain-until-date, Signature="
        ),
        "{auth}"
    );
}

#[test]
fn s3_export_over_plain_http_is_refused_without_an_explicit_opt_in() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let endpoint = format!("http://{}", listener.local_addr().expect("addr"));
    let target =
        S3ObjectLockTarget::new(&endpoint, BUCKET, REGION, ACCESS_KEY, SECRET).expect("target");
    assert!(!target.plain_http_allowed());

    let err = export_zdr(&DrExportTarget::S3(target), "a.zdr", b"x", NOW_MS)
        .expect_err("plain HTTP needs an opt-in");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");
    assert_eq!(
        listener.accept().map(|_| ()).map_err(|e| e.kind()),
        Err(std::io::ErrorKind::WouldBlock),
        "no byte may leave before the opt-in"
    );
}

#[test]
fn s3_export_with_a_wrong_secret_is_rejected_by_the_server() {
    let (endpoint, rx) = spawn_mock_s3();
    let target = S3ObjectLockTarget::new(&endpoint, BUCKET, REGION, ACCESS_KEY, "not-the-secret")
        .expect("target")
        .allow_plain_http();
    let err = target
        .put_object_locked("a.zdr", b"x", NOW_MS)
        .expect_err("403 must fail");
    match err {
        DrError::S3 { reason } => assert!(reason.contains("HTTP 403"), "{reason}"),
        other => panic!("unexpected {other:?}"),
    }
    assert!(!rx.recv().expect("captured").signature_valid);
}

#[test]
fn s3_target_validates_configuration_and_redacts_the_secret() {
    let ok = S3ObjectLockTarget::new("http://127.0.0.1:9000", BUCKET, REGION, ACCESS_KEY, SECRET)
        .expect("target")
        .allow_plain_http();
    let debug = format!("{ok:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("[REDACTED]"), "{debug}");

    let https =
        S3ObjectLockTarget::new("https://s3.example:443", BUCKET, REGION, ACCESS_KEY, SECRET);
    assert!(matches!(https, Err(DrError::Refused { .. })), "{https:?}");
    for (endpoint, bucket, region, key) in [
        ("ftp://h:1", BUCKET, REGION, ACCESS_KEY),
        ("http://nohost", BUCKET, REGION, ACCESS_KEY),
        ("http://h:99999", BUCKET, REGION, ACCESS_KEY),
        ("http://h/x:1", BUCKET, REGION, ACCESS_KEY),
        ("http://h:1", "Bad_Bucket", REGION, ACCESS_KEY),
        ("http://h:1", BUCKET, "eu west", ACCESS_KEY),
        ("http://h:1", BUCKET, REGION, "AK/ID"),
    ] {
        let res = S3ObjectLockTarget::new(endpoint, bucket, region, key, SECRET);
        assert!(
            matches!(res, Err(DrError::S3 { .. })),
            "{endpoint} {bucket}: {res:?}"
        );
    }
    assert!(ok.clone().with_retain_days(0).is_err());
    assert!(ok.clone().with_retain_days(3_651).is_err());
    assert!(ok.clone().with_retain_days(3_650).is_ok());
    assert!(ok.clone().with_key_prefix("../up").is_err());
    let err = ok
        .put_object_locked("../x.zdr", b"x", NOW_MS)
        .expect_err("bad name");
    assert!(
        matches!(err, DrError::Os(OsError::InvalidName { .. })),
        "{err:?}"
    );
}

/// Reads one request head and body, then answers with `reply` verbatim.
fn spawn_raw_server(reply: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut len = 0_usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("line");
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().expect("len");
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0_u8; len];
        reader.read_exact(&mut body).expect("body");
        let mut writer = stream;
        let _ = writer.write_all(&reply);
    });
    format!("http://{addr}")
}

#[test]
fn s3_response_is_capped() {
    let head = b"HTTP/1.1 200 OK\r\n\r\n";
    let cap = usize::try_from(zetik_os::MAX_S3_RESPONSE_BYTES).expect("cap");
    let mut at_cap = head.to_vec();
    at_cap.resize(cap, b'a');
    let endpoint = spawn_raw_server(at_cap);
    let target = S3ObjectLockTarget::new(&endpoint, BUCKET, REGION, ACCESS_KEY, SECRET)
        .expect("target")
        .allow_plain_http();
    target
        .put_object_locked("a.zdr", b"x", NOW_MS)
        .expect("cap is accepted");

    let mut over = head.to_vec();
    over.resize(cap + 1, b'a');
    let endpoint = spawn_raw_server(over);
    let target = S3ObjectLockTarget::new(&endpoint, BUCKET, REGION, ACCESS_KEY, SECRET)
        .expect("target")
        .allow_plain_http();
    let err = target
        .put_object_locked("a.zdr", b"x", NOW_MS)
        .expect_err("over cap");
    assert!(
        matches!(err, DrError::Os(OsError::InputTooLarge { .. })),
        "{err:?}"
    );
}
