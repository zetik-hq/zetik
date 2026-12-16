//! The network and proxy configurator validates input before writing drop-ins.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::os::unix::fs::symlink;

use tempfile::{TempDir, tempdir};
use zetik_os::{
    AddressingMode, ApplianceHost, FileApplianceHost, FileHostConfig, MAX_DNS_SERVERS,
    MAX_NETWORK_FIELD_BYTES, NetworkForm, OsError, PROXY_DROPIN_NAME, PROXY_UNIT,
    apply_network_form, network_dropin_name, write_atomic,
};

fn host() -> (TempDir, FileApplianceHost) {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    (dir, host)
}

fn static_form() -> NetworkForm {
    NetworkForm {
        interface: "eth0".to_owned(),
        mode: AddressingMode::Static,
        address: "192.168.10.5/24".to_owned(),
        gateway: "192.168.10.1".to_owned(),
        dns: "192.168.10.2, 2001:db8::53".to_owned(),
        proxy: "http://proxy.factory.example:3128".to_owned(),
    }
}

fn invalid_reason(result: Result<impl std::fmt::Debug, OsError>) -> (&'static str, String) {
    match result {
        Err(OsError::InvalidValue { what, reason }) => (what, reason),
        other => panic!("expected InvalidValue, got {other:?}"),
    }
}

fn seed_existing(host: &FileApplianceHost) {
    host.write_network_dropin(
        &network_dropin_name("eth0").expect("name"),
        b"# operator v1\n",
    )
    .expect("seed network");
    host.write_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME, b"# operator proxy v1\n")
        .expect("seed proxy");
}

fn assert_untouched(host: &FileApplianceHost) {
    assert_eq!(
        host.read_network_dropin(&network_dropin_name("eth0").expect("name"))
            .expect("read network"),
        b"# operator v1\n"
    );
    assert_eq!(
        host.read_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME)
            .expect("read proxy"),
        b"# operator proxy v1\n"
    );
}

#[test]
fn static_settings_write_network_and_proxy_dropins() {
    let (_dir, host) = host();
    let settings = apply_network_form(&host, &static_form()).expect("apply");
    assert_eq!(settings.interface(), "eth0");

    let network = host
        .read_network_dropin("10-zetik-eth0.network")
        .expect("network drop-in");
    assert_eq!(
        String::from_utf8(network).expect("utf8"),
        "# Managed by zetik-tui.\n[Match]\nName=eth0\n\n[Network]\n\
         Address=192.168.10.5/24\nGateway=192.168.10.1\n\
         DNS=192.168.10.2\nDNS=2001:db8::53\n"
    );
    let proxy = host
        .read_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME)
        .expect("proxy drop-in");
    assert_eq!(
        host.network_dropins().expect("list"),
        ["10-zetik-eth0.network"],
        "networkd ignores service drop-ins; the proxy belongs to {PROXY_UNIT}"
    );
    assert_eq!(PROXY_UNIT, "zetik-edge.service");
    assert_eq!(
        String::from_utf8(proxy).expect("utf8"),
        "# Managed by zetik-tui.\n[Service]\n\
         Environment=\"HTTP_PROXY=http://proxy.factory.example:3128\"\n\
         Environment=\"HTTPS_PROXY=http://proxy.factory.example:3128\"\n\
         Environment=\"NO_PROXY=localhost,127.0.0.1,::1\"\n"
    );
}

#[test]
fn dhcp_without_proxy_removes_a_stale_proxy_dropin() {
    let (_dir, host) = host();
    seed_existing(&host);
    let form = NetworkForm {
        interface: "eth0".to_owned(),
        mode: AddressingMode::Dhcp,
        address: String::new(),
        gateway: String::new(),
        dns: String::new(),
        proxy: String::new(),
    };
    apply_network_form(&host, &form).expect("apply");
    assert_eq!(
        String::from_utf8(
            host.read_network_dropin("10-zetik-eth0.network")
                .expect("read")
        )
        .expect("utf8"),
        "# Managed by zetik-tui.\n[Match]\nName=eth0\n\n[Network]\nDHCP=yes\n"
    );
    assert_eq!(
        host.network_dropins().expect("list"),
        ["10-zetik-eth0.network"]
    );
    assert_eq!(
        host.unit_dropins(PROXY_UNIT).expect("list"),
        Vec::<String>::new()
    );
}

#[test]
fn dhcp_with_static_dns_ignores_lease_dns() {
    let (_dir, host) = host();
    let form = NetworkForm {
        mode: AddressingMode::Dhcp,
        address: String::new(),
        gateway: String::new(),
        dns: "9.9.9.9".to_owned(),
        proxy: String::new(),
        ..static_form()
    };
    apply_network_form(&host, &form).expect("apply");
    assert_eq!(
        String::from_utf8(
            host.read_network_dropin("10-zetik-eth0.network")
                .expect("read")
        )
        .expect("utf8"),
        "# Managed by zetik-tui.\n[Match]\nName=eth0\n\n[Network]\nDHCP=yes\nDNS=9.9.9.9\n\n\
         [DHCPv4]\nUseDNS=no\n\n[IPv6AcceptRA]\nUseDNS=no\n"
    );
}

#[test]
fn ipv6_static_settings_accept_a_link_local_gateway() {
    let (_dir, host) = host();
    let form = NetworkForm {
        address: "2001:db8:10::5/64".to_owned(),
        gateway: "fe80::1".to_owned(),
        dns: String::new(),
        proxy: "http://[2001:db8::3128]:8080".to_owned(),
        ..static_form()
    };
    apply_network_form(&host, &form).expect("apply");
    let network = String::from_utf8(
        host.read_network_dropin("10-zetik-eth0.network")
            .expect("read"),
    )
    .expect("utf8");
    assert!(network.contains("Address=2001:db8:10::5/64\nGateway=fe80::1\n"));
    let proxy = String::from_utf8(
        host.read_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME)
            .expect("read"),
    )
    .expect("utf8");
    assert!(proxy.contains("HTTP_PROXY=http://[2001:db8::3128]:8080\""));
}

#[test]
#[expect(clippy::too_many_lines, reason = "one table of rejected inputs")]
fn invalid_inputs_are_rejected_with_actionable_errors_and_leave_dropins_untouched() {
    let cases: Vec<(NetworkForm, &str, &str)> = vec![
        (
            NetworkForm {
                address: "192.168.10.300/24".to_owned(),
                ..static_form()
            },
            "address",
            "CIDR",
        ),
        (
            NetworkForm {
                address: "192.168.10.5".to_owned(),
                ..static_form()
            },
            "address",
            "prefix length",
        ),
        (
            NetworkForm {
                address: "192.168.10.5/33".to_owned(),
                ..static_form()
            },
            "address",
            "1 to 32",
        ),
        (
            NetworkForm {
                address: "192.168.10.0/24".to_owned(),
                ..static_form()
            },
            "address",
            "network address",
        ),
        (
            NetworkForm {
                address: "127.0.0.5/8".to_owned(),
                ..static_form()
            },
            "address",
            "loopback",
        ),
        (
            NetworkForm {
                gateway: "10.0.0.1".to_owned(),
                ..static_form()
            },
            "gateway",
            "outside 192.168.10.0/24",
        ),
        (
            NetworkForm {
                gateway: "2001:db8::1".to_owned(),
                ..static_form()
            },
            "gateway",
            "same IP family",
        ),
        (
            NetworkForm {
                gateway: String::new(),
                ..static_form()
            },
            "gateway",
            "required",
        ),
        (
            NetworkForm {
                dns: "192.168.10.2, dns.example".to_owned(),
                ..static_form()
            },
            "dns",
            "dns.example",
        ),
        (
            NetworkForm {
                proxy: "https://proxy.example:3128".to_owned(),
                ..static_form()
            },
            "proxy",
            "http://",
        ),
        (
            NetworkForm {
                proxy: "http://proxy.example".to_owned(),
                ..static_form()
            },
            "proxy",
            "port",
        ),
        (
            NetworkForm {
                proxy: "http://proxy.example:0".to_owned(),
                ..static_form()
            },
            "proxy",
            "1 to 65535",
        ),
        (
            NetworkForm {
                proxy: "http://proxy.example:3128/path".to_owned(),
                ..static_form()
            },
            "proxy",
            "path",
        ),
        (
            NetworkForm {
                proxy: "http://bad_host!:3128".to_owned(),
                ..static_form()
            },
            "proxy",
            "host",
        ),
        (
            NetworkForm {
                interface: "eth0;reboot".to_owned(),
                ..static_form()
            },
            "interface",
            "letters",
        ),
        (
            NetworkForm {
                interface: "a-very-long-interface".to_owned(),
                ..static_form()
            },
            "interface",
            "15",
        ),
    ];
    for (form, field, hint) in cases {
        let (_dir, host) = host();
        seed_existing(&host);
        let (what, reason) = invalid_reason(apply_network_form(&host, &form));
        assert_eq!(what, field, "{form:?}");
        assert!(reason.contains(hint), "{field}: {reason:?} lacks {hint:?}");
        assert_untouched(&host);
    }
}

#[test]
fn proxy_credentials_are_refused_without_echoing_them() {
    let (_dir, host) = host();
    seed_existing(&host);
    let form = NetworkForm {
        proxy: "http://operator:hunter2-secret@proxy.example:3128".to_owned(),
        ..static_form()
    };
    let (what, reason) = invalid_reason(apply_network_form(&host, &form));
    assert_eq!(what, "proxy");
    assert!(reason.contains("credentials"), "{reason}");
    assert!(!reason.contains("hunter2-secret"), "{reason}");
    assert!(!format!("{form:?}").contains("hunter2-secret"));
    assert_untouched(&host);
}

#[test]
fn dns_server_count_is_capped() {
    let (_dir, host) = host();
    let at_cap: Vec<String> = (1..=MAX_DNS_SERVERS)
        .map(|i| format!("10.0.0.{i}"))
        .collect();
    let form = NetworkForm {
        dns: at_cap.join(" "),
        ..static_form()
    };
    apply_network_form(&host, &form).expect("exactly the cap fits");

    let over: Vec<String> = (1..=MAX_DNS_SERVERS + 1)
        .map(|i| format!("10.0.0.{i}"))
        .collect();
    let form = NetworkForm {
        dns: over.join(" "),
        ..static_form()
    };
    let (what, reason) = invalid_reason(apply_network_form(&host, &form));
    assert_eq!(what, "dns");
    assert!(reason.contains(&MAX_DNS_SERVERS.to_string()), "{reason}");
}

#[test]
fn field_length_is_capped() {
    let (_dir, host) = host();
    let at_cap = format!("http://{}:3128", "p".repeat(MAX_NETWORK_FIELD_BYTES - 12));
    assert_eq!(at_cap.len(), MAX_NETWORK_FIELD_BYTES);
    let form = NetworkForm {
        proxy: at_cap,
        ..static_form()
    };
    let (what, reason) = invalid_reason(apply_network_form(&host, &form));
    assert_eq!(what, "proxy");
    assert!(
        reason.contains("host"),
        "label length, not field cap: {reason}"
    );

    let form = NetworkForm {
        proxy: "p".repeat(MAX_NETWORK_FIELD_BYTES + 1),
        ..static_form()
    };
    let (what, reason) = invalid_reason(apply_network_form(&host, &form));
    assert_eq!(what, "proxy");
    assert!(
        reason.contains(&MAX_NETWORK_FIELD_BYTES.to_string()),
        "{reason}"
    );
}

#[test]
fn a_symlinked_proxy_dropin_aborts_before_any_write() {
    let (dir, host) = host();
    host.write_network_dropin("10-zetik-eth0.network", b"# operator v1\n")
        .expect("seed");
    let outside = tempdir().expect("outside");
    let unit_dir = dir.path().join("units").join(format!("{PROXY_UNIT}.d"));
    std::fs::create_dir_all(&unit_dir).expect("unit drop-in dir");
    symlink(
        outside.path().join("stolen.conf"),
        unit_dir.join(PROXY_DROPIN_NAME),
    )
    .expect("symlink");

    let err = apply_network_form(&host, &static_form()).expect_err("must refuse");
    assert!(matches!(err, OsError::SymlinkRefused { .. }), "{err:?}");
    assert_eq!(
        host.read_network_dropin("10-zetik-eth0.network")
            .expect("read"),
        b"# operator v1\n"
    );
    assert!(!outside.path().join("stolen.conf").exists());
}

#[test]
fn atomic_writes_do_not_follow_a_planted_temp_symlink() {
    let dir = tempdir().expect("tempdir");
    let outside = tempdir().expect("outside");
    let victim = outside.path().join("victim");
    std::fs::write(&victim, b"original").expect("victim");
    symlink(&victim, dir.path().join(".record.tmp")).expect("planted temp");

    write_atomic(&dir.path().join("record"), b"new").expect("write");
    assert_eq!(std::fs::read(&victim).expect("victim"), b"original");
    assert_eq!(
        std::fs::read(dir.path().join("record")).expect("record"),
        b"new"
    );
}
