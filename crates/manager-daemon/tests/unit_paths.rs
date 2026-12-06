//! `/sys` is read-only to the daemon and to the boot-time restore (ADR 0029):
//! both units bind it read-only (`BindReadOnlyPaths=/sys`, the one form
//! systemd 255 does not drop beside the API file systems that
//! `ProtectKernelTunables=` and `ProtectControlGroups=` imply), keep
//! `ProtectKernelTunables=` for `/proc/sys`, and open nothing under `/sys`.
//! The daemon's unit also leaves `/usr/lib/modules` readable while taking
//! module loading away (ADR 0050).

const DAEMON: &str = include_str!("../../../packaging/daemon/better-manager-daemon.service");
const RESTORE: &str = include_str!("../../../packaging/daemon/better-hardware-restore.service");

fn values(unit: &str, key: &str) -> Vec<String> {
    unit.lines()
        .filter_map(|line| line.strip_prefix(&format!("{key}=")))
        .flat_map(|paths| paths.split_whitespace().map(str::to_string))
        .collect()
}

#[test]
fn both_units_keep_sys_read_only_and_open_nothing_under_it() {
    for unit in [DAEMON, RESTORE] {
        assert_eq!(values(unit, "BindReadOnlyPaths"), ["/sys"]);
        assert!(unit.lines().any(|l| l == "ProtectKernelTunables=yes"));
        assert!(values(unit, "ReadWritePaths").is_empty());
        assert!(values(unit, "BindPaths").is_empty());
    }
}

/// ADR 0050: the daemon and the dpkg runs it starts read `/usr/lib/modules`
/// (mkinitramfs writes an initramfs with no drivers when it cannot), cannot
/// write it (as under the hidden mount, a package that installs modules
/// fails at unpack), and still load and unload no module.
/// `ProtectKernelModules=` would hide the tree; its other two parts are
/// spelled out instead, with EPERM rather than the filter's default kill,
/// and nothing that would add `NoNewPrivileges` (ADR 0007): neither the
/// setting nor a user other than root, under which the filter implies it.
#[test]
fn the_daemon_sees_the_modules_tree_and_loads_no_module() {
    let lines: Vec<&str> = DAEMON.lines().collect();
    for absent in [
        "ProtectKernelModules=",
        "NoNewPrivileges=",
        "User=",
        "DynamicUser=",
        "ProtectSystem=",
    ] {
        assert!(!lines.iter().any(|l| l.starts_with(absent)), "{absent}");
    }
    assert_eq!(
        values(DAEMON, "ReadOnlyPaths"),
        ["-/usr/lib/modules", "-/lib/modules"]
    );
    assert!(lines.contains(&"CapabilityBoundingSet=~CAP_SYS_MODULE"));
    assert_eq!(values(DAEMON, "CapabilityBoundingSet"), ["~CAP_SYS_MODULE"]);
    // The one filter, so the error number below applies to it alone.
    assert_eq!(values(DAEMON, "SystemCallFilter"), ["~@module"]);
    assert_eq!(values(DAEMON, "SystemCallErrorNumber"), ["EPERM"]);
    for hidden in ["InaccessiblePaths", "TemporaryFileSystem"] {
        assert!(values(DAEMON, hidden).is_empty(), "{hidden}");
    }
}

#[test]
fn the_restore_unit_runs_the_daemon_once_after_the_bus() {
    assert!(RESTORE.lines().any(|l| l == "Type=oneshot"));
    assert!(
        RESTORE
            .lines()
            .any(|l| l == "ExecStart=/usr/libexec/better-manager-daemon --restore-hardware")
    );
    assert!(RESTORE.contains("dbus.service"));
}
