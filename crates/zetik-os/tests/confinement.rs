//! State paths and network drop-ins never escape their root or follow symlinks.

use std::os::unix::fs::symlink;
use std::path::Path;

use tempfile::tempdir;
use zetik_os::{
    ApplianceHost, FileApplianceHost, FileHostConfig, MAX_NETWORK_DROPIN_BYTES,
    MAX_UNIT_DROPIN_BYTES, OsError, confine_path, read_bounded, validate_file_name, write_atomic,
};

#[test]
fn confine_path_rejects_escapes() {
    let dir = tempdir().expect("tempdir");
    for bad in ["", "/etc/passwd", "../outside", "a/../../b", "./a"] {
        assert!(
            matches!(
                confine_path(dir.path(), Path::new(bad)),
                Err(OsError::PathEscape { .. })
            ),
            "{bad:?}"
        );
    }
    let ok = confine_path(dir.path(), Path::new("exports/today.zdr")).expect("nested path");
    assert_eq!(ok, dir.path().join("exports/today.zdr"));
}

#[test]
fn confine_path_refuses_symlinked_components() {
    let dir = tempdir().expect("tempdir");
    let outside = tempdir().expect("outside");
    symlink(outside.path(), dir.path().join("link")).expect("dir symlink");
    symlink(outside.path().join("f"), dir.path().join("file-link")).expect("file symlink");
    for bad in ["link", "link/inner.txt", "file-link"] {
        assert!(
            matches!(
                confine_path(dir.path(), Path::new(bad)),
                Err(OsError::SymlinkRefused { .. })
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn state_paths_are_confined_to_the_state_root() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    let path = host
        .state_path(Path::new("edge/edge.db"))
        .expect("state path");
    assert!(path.starts_with(host.state_root()));
    assert!(host.state_path(Path::new("../firmware/booted")).is_err());
    symlink("/etc", host.state_root().join("etc")).expect("symlink");
    assert!(matches!(
        host.state_path(Path::new("etc/shadow")),
        Err(OsError::SymlinkRefused { .. })
    ));
}

#[test]
fn file_names_are_allowlisted() {
    assert!(validate_file_name("10-eth0.network", &[".network"]).is_ok());
    for bad in [
        "",
        ".hidden.network",
        "a b.network",
        "a/b.network",
        "eth0.sh",
    ] {
        assert!(
            matches!(
                validate_file_name(bad, &[".network"]),
                Err(OsError::InvalidName { .. })
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn network_dropins_persist_across_host_reopen() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    let body = b"[Match]\nName=eth0\n\n[Network]\nAddress=192.168.10.5/24\n";
    host.write_network_dropin("10-eth0.network", body)
        .expect("write");
    host.write_network_dropin("20-vlan.netdev", b"[NetDev]\n")
        .expect("write");
    drop(host);

    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("reopen");
    assert_eq!(
        host.network_dropins().expect("list"),
        ["10-eth0.network", "20-vlan.netdev"]
    );
    assert_eq!(
        host.read_network_dropin("10-eth0.network").expect("read"),
        body
    );

    host.remove_network_dropin("20-vlan.netdev")
        .expect("remove");
    host.remove_network_dropin("20-vlan.netdev")
        .expect("remove twice is fine");
    assert_eq!(host.network_dropins().expect("list"), ["10-eth0.network"]);
}

#[test]
fn network_dropins_reject_bad_names_symlinks_and_oversize_bodies() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    for bad in ["../escape.network", "eth0.sh", ".eth0.network"] {
        assert!(
            matches!(
                host.write_network_dropin(bad, b"x"),
                Err(OsError::InvalidName { .. })
            ),
            "{bad:?}"
        );
    }

    let outside = tempdir().expect("outside");
    symlink(
        outside.path().join("target.network"),
        dir.path().join("network/30-link.network"),
    )
    .expect("symlink");
    assert!(matches!(
        host.write_network_dropin("30-link.network", b"x"),
        Err(OsError::SymlinkRefused { .. })
    ));
    assert!(!outside.path().join("target.network").exists());

    let limit = usize::try_from(MAX_NETWORK_DROPIN_BYTES).expect("limit fits usize");
    host.write_network_dropin("40-max.network", &vec![b'#'; limit])
        .expect("exactly the cap fits");
    assert!(matches!(
        host.write_network_dropin("41-over.network", &vec![b'#'; limit + 1]),
        Err(OsError::InputTooLarge { .. })
    ));
}

#[test]
fn unit_dropins_land_in_the_unit_dropin_directory_and_persist() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    let body = b"[Service]\nEnvironment=\"HTTP_PROXY=http://proxy.lan:3128\"\n";
    host.write_unit_dropin("zetik-edge.service", "90-zetik-proxy.conf", body)
        .expect("write");
    assert_eq!(
        std::fs::read(
            dir.path()
                .join("units/zetik-edge.service.d/90-zetik-proxy.conf")
        )
        .expect("on disk"),
        body
    );
    drop(host);

    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("reopen");
    assert_eq!(
        host.unit_dropins("zetik-edge.service").expect("list"),
        ["90-zetik-proxy.conf"]
    );
    assert_eq!(
        host.unit_dropins("zetik-tui.service").expect("list"),
        Vec::<String>::new()
    );
    assert_eq!(
        host.read_unit_dropin("zetik-edge.service", "90-zetik-proxy.conf")
            .expect("read"),
        body
    );
    host.remove_unit_dropin("zetik-edge.service", "90-zetik-proxy.conf")
        .expect("remove");
    host.remove_unit_dropin("zetik-edge.service", "90-zetik-proxy.conf")
        .expect("remove twice is fine");
    assert_eq!(
        host.unit_dropins("zetik-edge.service").expect("list"),
        Vec::<String>::new()
    );
}

#[test]
fn unit_dropins_reject_foreign_units_bad_names_symlinks_and_oversize_bodies() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    for unit in [
        "sshd.service",
        "zetik-edge.timer",
        "zetik-.service",
        "zetik-Edge.service",
        "../zetik-edge.service",
        "zetik-edge.service.d",
    ] {
        assert!(
            matches!(
                host.write_unit_dropin(unit, "10-x.conf", b"x"),
                Err(OsError::InvalidName { .. })
            ),
            "{unit:?}"
        );
    }
    for bad in ["../escape.conf", "10-x.service", ".10-x.conf"] {
        assert!(
            matches!(
                host.write_unit_dropin("zetik-edge.service", bad, b"x"),
                Err(OsError::InvalidName { .. })
            ),
            "{bad:?}"
        );
    }

    host.write_unit_dropin("zetik-edge.service", "10-seed.conf", b"x")
        .expect("seed");
    let outside = tempdir().expect("outside");
    symlink(
        outside.path().join("target.conf"),
        dir.path().join("units/zetik-edge.service.d/30-link.conf"),
    )
    .expect("symlink");
    assert!(matches!(
        host.write_unit_dropin("zetik-edge.service", "30-link.conf", b"x"),
        Err(OsError::SymlinkRefused { .. })
    ));
    assert!(!outside.path().join("target.conf").exists());

    let limit = usize::try_from(MAX_UNIT_DROPIN_BYTES).expect("limit fits usize");
    host.write_unit_dropin("zetik-edge.service", "40-max.conf", &vec![b'#'; limit])
        .expect("exactly the cap fits");
    assert!(matches!(
        host.write_unit_dropin("zetik-edge.service", "41-over.conf", &vec![b'#'; limit + 1]),
        Err(OsError::InputTooLarge { .. })
    ));
}

#[test]
fn bounded_reads_and_atomic_writes() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("record");
    write_atomic(&path, b"12345").expect("write");
    write_atomic(&path, b"1234").expect("overwrite");
    assert_eq!(read_bounded(&path, 4, "record").expect("read"), b"1234");
    write_atomic(&path, b"12345").expect("overwrite");
    assert!(matches!(
        read_bounded(&path, 4, "record"),
        Err(OsError::InputTooLarge { limit: 4, .. })
    ));
}
