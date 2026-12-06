//! Ticket 330: what each window's drive listing makes of whole machines,
//! through the one rule (`storage_platform::system_use`), the listing and
//! the "Mount automatically" choice. UDisks2's answer is written out by hand;
//! nothing here mounts or reads the machine.

use std::path::PathBuf;

use drive_mounts::choice::{self, AutoMount, Locked, SystemFiles};
use drive_mounts::fstab::Fstab;
use drive_mounts::listing::{Drive, DriveKind, SystemUse, drives_with_system};
use drive_mounts::rules::Rules;
use storage_platform::model::{BlockInfo, DeviceAddress, DriveInfo, PlatformDevice};
use storage_platform::system_use::{People, SystemDrives, SystemSource, SystemSources};

const EFI: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const MICROSOFT_RESERVED: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
const MICROSOFT_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
const WINDOWS_RECOVERY: &str = "de94bba4-06d1-4d40-a16a-bfd50179d6ac";
const LINUX_DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const LINUX_LVM: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";

/// One partition of an internal disk: (object, node, filesystem, label,
/// partition type, mounted at).
fn partition(
    drive: &str,
    object: &str,
    node: &str,
    filesystem: Option<&str>,
    label: Option<&str>,
    kind: &str,
    mounted: &[&str],
) -> PlatformDevice {
    PlatformDevice {
        address: DeviceAddress {
            object_path: object.into(),
            device_path: node.into(),
        },
        block: BlockInfo {
            device_path: node.into(),
            id_type: filesystem.map(str::to_string),
            id_uuid: filesystem.map(|_| format!("{}-uuid", node.trim_start_matches("/dev/"))),
            id_label: label.map(str::to_string),
            partition_type: Some(kind.into()),
            partition_number: Some(1),
            mount_points: mounted.iter().map(PathBuf::from).collect(),
            size: 300 << 30,
            ..BlockInfo::default()
        },
        drive: Some(DriveInfo {
            object_path: drive.into(),
            connection_bus: String::new(),
            ..DriveInfo::default()
        }),
        mount_point: mounted.first().map(PathBuf::from),
    }
}

/// A device-mapper volume (LUKS cleartext, LVM logical volume): no drive of
/// its own.
fn mapped(
    object: &str,
    node: &str,
    link: &str,
    backing: Option<&str>,
    mounted: &[&str],
) -> PlatformDevice {
    PlatformDevice {
        address: DeviceAddress {
            object_path: object.into(),
            device_path: node.into(),
        },
        block: BlockInfo {
            device_path: node.into(),
            id_type: Some("ext4".into()),
            id_uuid: Some(format!("{object}-uuid")),
            symlinks: vec![link.into()],
            crypto_backing: backing.map(str::to_string),
            mount_points: mounted.iter().map(PathBuf::from).collect(),
            size: 200 << 30,
            ..BlockInfo::default()
        },
        drive: None,
        mount_point: mounted.first().map(PathBuf::from),
    }
}

/// What the kernel's tables say, each source already traced to its nodes
/// as `SystemSources::read` does through `/sys`.
fn sources(held: &[(SystemUse, &[&str])], fstab: &str) -> SystemSources {
    SystemSources {
        sources: held
            .iter()
            .map(|(held, nodes)| SystemSource {
                held: held.clone(),
                nodes: nodes.iter().map(|node| node.to_string()).collect(),
                zfs_pool: None,
            })
            .collect(),
        fstab: storage_platform::system_use::parse_fstab(fstab),
        people: People::Listed(vec!["tim".into()]),
    }
}

fn files(fstab: &str) -> SystemFiles {
    SystemFiles {
        fstab: Fstab::parse(fstab).map_err(|e| e.to_string()),
        rules: Rules::parse("").map_err(|e| e.to_string()),
    }
}

fn listing(
    devices: &[PlatformDevice],
    root: &str,
    read: &SystemSources,
    fstab: &str,
) -> Vec<Drive> {
    let system = SystemDrives::find(devices, Some(read));
    let mut drives = drives_with_system(devices, Some(root), &system);
    choice::apply(&mut drives, &files(fstab));
    drives
}

fn find<'a>(drives: &'a [Drive], node: &str) -> &'a Drive {
    drives
        .iter()
        .find(|drive| drive.device_path.as_deref() == Some(node))
        .unwrap_or_else(|| panic!("{node} is not listed: {drives:#?}"))
}

fn open(on: bool) -> AutoMount {
    AutoMount {
        on,
        locked: None,
        failure: None,
    }
}

fn locked_system() -> Option<AutoMount> {
    Some(AutoMount {
        on: true,
        locked: Some(Locked::SystemDrive),
        failure: None,
    })
}

const OWNER_FSTAB: &str = "# / was on /dev/nvme0n1p6 during installation\nUUID=286dc6c1-b9fb-49d7-b812-729edc52c73b /               ext4    errors=remount-ro 0       1\nUUID=5227-E38C  /boot/efi       vfat    umask=0077      0       1\n/swapfile                                 none            swap    sw              0       0\n";

/// The owner's machine on 2026-11-22 (`lsblk`): one NVMe disk with the
/// EFI partition at `/boot/efi`, Microsoft's reserved partition, Windows
/// (`OS`, NTFS) mounted on demand at `/media/tim/OS`, Windows' recovery
/// partition, Zorin OS at `/`, and ASUS's `MYASUS` recovery partition; swap
/// is a file on `/`.
fn dual_boot(windows_mounted: bool) -> Vec<PlatformDevice> {
    let disk = "/d/nvme";
    let windows_at: &[&str] = if windows_mounted {
        &["/media/tim/OS"]
    } else {
        &[]
    };
    vec![
        partition(
            disk,
            "/b/p1",
            "/dev/nvme0n1p1",
            Some("vfat"),
            Some("SYSTEM"),
            EFI,
            &["/boot/efi"],
        ),
        partition(
            disk,
            "/b/p2",
            "/dev/nvme0n1p2",
            None,
            None,
            MICROSOFT_RESERVED,
            &[],
        ),
        partition(
            disk,
            "/b/p3",
            "/dev/nvme0n1p3",
            Some("ntfs"),
            Some("OS"),
            MICROSOFT_DATA,
            windows_at,
        ),
        partition(
            disk,
            "/b/p4",
            "/dev/nvme0n1p4",
            Some("ntfs"),
            None,
            WINDOWS_RECOVERY,
            &[],
        ),
        partition(
            disk,
            "/b/p5",
            "/dev/nvme0n1p5",
            Some("ext4"),
            None,
            LINUX_DATA,
            &["/"],
        ),
        partition(
            disk,
            "/b/p6",
            "/dev/nvme0n1p6",
            Some("vfat"),
            Some("MYASUS"),
            WINDOWS_RECOVERY,
            &[],
        ),
    ]
}

fn dual_boot_sources(windows_mounted: bool) -> SystemSources {
    // `/media/tim/OS` is the person's and is no source at all.
    let _ = windows_mounted;
    sources(
        &[
            (SystemUse::RunningSystem, &["/dev/nvme0n1p5"]),
            (
                SystemUse::SystemFolder {
                    path: "/boot/efi".into(),
                },
                &["/dev/nvme0n1p1"],
            ),
            // The swap file, traced to the filesystem it is on.
            (SystemUse::Swap, &["/dev/nvme0n1p5"]),
        ],
        OWNER_FSTAB,
    )
}

#[test]
fn dual_boot_on_one_disk_lists_two_drives_and_windows_is_the_person_s() {
    for mounted in [true, false] {
        let devices = dual_boot(mounted);
        let drives = listing(
            &devices,
            "/dev/nvme0n1p5",
            &dual_boot_sources(mounted),
            OWNER_FSTAB,
        );
        // EFI, Microsoft reserved, both recovery partitions: unlisted.
        let listed: Vec<&str> = drives
            .iter()
            .filter_map(|drive| drive.device_path.as_deref())
            .collect();
        assert_eq!(
            listed,
            ["/dev/nvme0n1p3", "/dev/nvme0n1p5"],
            "mounted {mounted}"
        );
        let zorin = find(&drives, "/dev/nvme0n1p5");
        assert_eq!(zorin.kind, DriveKind::System);
        assert_eq!(zorin.auto_mount, locked_system());
        let windows = find(&drives, "/dev/nvme0n1p3");
        assert_eq!(windows.kind, DriveKind::Internal);
        // The disk holds the running system: never ejected or formatted.
        assert_eq!(windows.system_use, SystemUse::RunningSystem);
        assert!(!windows.ejectable);
        // The partition does not: the choice is the person's, off as the
        // owner left it on 2026-11-16 (no Better OS block in fstab).
        assert_eq!(windows.volume_use, SystemUse::Free);
        assert_eq!(windows.auto_mount, Some(open(false)));
        let follow = choice::follow_up(windows, false);
        if mounted {
            assert_eq!(follow, choice::FollowUp::Unmount);
        } else {
            assert_eq!(follow, choice::FollowUp::Nothing);
        }
    }
}

#[test]
fn a_separate_home_is_locked_and_another_partition_beside_it_is_not() {
    let disk = "/d/nvme";
    let devices = vec![
        partition(
            disk,
            "/b/p1",
            "/dev/nvme0n1p1",
            Some("vfat"),
            None,
            EFI,
            &["/boot/efi"],
        ),
        partition(
            disk,
            "/b/p2",
            "/dev/nvme0n1p2",
            Some("ext4"),
            None,
            LINUX_DATA,
            &["/"],
        ),
        partition(
            disk,
            "/b/p3",
            "/dev/nvme0n1p3",
            Some("ext4"),
            Some("home"),
            LINUX_DATA,
            &["/home"],
        ),
        partition(
            disk,
            "/b/p4",
            "/dev/nvme0n1p4",
            Some("ext4"),
            Some("Data"),
            LINUX_DATA,
            &[],
        ),
    ];
    let read = sources(
        &[
            (SystemUse::RunningSystem, &["/dev/nvme0n1p2"]),
            (
                SystemUse::SystemFolder {
                    path: "/home".into(),
                },
                &["/dev/nvme0n1p3"],
            ),
            (
                SystemUse::SystemFolder {
                    path: "/boot/efi".into(),
                },
                &["/dev/nvme0n1p1"],
            ),
        ],
        "",
    );
    let drives = listing(&devices, "/dev/nvme0n1p2", &read, "");
    let home = find(&drives, "/dev/nvme0n1p3");
    assert_eq!(
        home.volume_use,
        SystemUse::SystemFolder {
            path: "/home".into()
        }
    );
    assert_eq!(home.auto_mount, locked_system());
    assert_eq!(choice::follow_up(home, false), choice::FollowUp::Nothing);
    let data = find(&drives, "/dev/nvme0n1p4");
    assert_eq!(data.volume_use, SystemUse::Free);
    assert_eq!(data.auto_mount, Some(open(false)));
}

#[test]
fn an_encrypted_root_is_the_system_drive_and_windows_beside_it_is_not() {
    let disk = "/d/nvme";
    let mut container = partition(
        disk,
        "/b/p3",
        "/dev/nvme0n1p3",
        Some("crypto_LUKS"),
        None,
        LINUX_DATA,
        &[],
    );
    container.block.id_uuid = Some("luks-uuid".into());
    let devices = vec![
        partition(
            disk,
            "/b/p1",
            "/dev/nvme0n1p1",
            Some("vfat"),
            None,
            EFI,
            &["/boot/efi"],
        ),
        partition(
            disk,
            "/b/p2",
            "/dev/nvme0n1p2",
            Some("ext4"),
            None,
            LINUX_DATA,
            &["/boot"],
        ),
        container,
        mapped(
            "/b/dm0",
            "/dev/dm-0",
            "/dev/mapper/luks-1234",
            Some("/b/p3"),
            &["/"],
        ),
        partition(
            disk,
            "/b/p4",
            "/dev/nvme0n1p4",
            Some("ntfs"),
            Some("Windows"),
            MICROSOFT_DATA,
            &[],
        ),
    ];
    let read = sources(
        &[
            (
                SystemUse::RunningSystem,
                &["/dev/mapper/luks-1234", "/dev/dm-0", "/dev/nvme0n1p3"],
            ),
            (
                SystemUse::SystemFolder {
                    path: "/boot".into(),
                },
                &["/dev/nvme0n1p2"],
            ),
            (
                SystemUse::SystemFolder {
                    path: "/boot/efi".into(),
                },
                &["/dev/nvme0n1p1"],
            ),
        ],
        "",
    );
    let drives = listing(&devices, "/dev/mapper/luks-1234", &read, "");
    let root = find(&drives, "/dev/dm-0");
    assert_eq!(root.kind, DriveKind::System);
    assert_eq!(root.auto_mount, locked_system());
    // The unlocked container is shown as its volume, not twice.
    assert!(
        drives
            .iter()
            .all(|drive| drive.device_path.as_deref() != Some("/dev/nvme0n1p3"))
    );
    let windows = find(&drives, "/dev/nvme0n1p4");
    assert_eq!(windows.system_use, SystemUse::RunningSystem);
    assert_eq!(windows.volume_use, SystemUse::Free);
    assert_eq!(windows.auto_mount, Some(open(false)));
}

#[test]
fn an_lvm_root_leaves_a_partition_beside_its_physical_volume_free() {
    let disk = "/d/nvme";
    let devices = vec![
        partition(
            disk,
            "/b/p3",
            "/dev/nvme0n1p3",
            Some("LVM2_member"),
            None,
            LINUX_LVM,
            &[],
        ),
        mapped("/b/dm1", "/dev/dm-1", "/dev/mapper/vg-root", None, &["/"]),
        partition(
            disk,
            "/b/p4",
            "/dev/nvme0n1p4",
            Some("ntfs"),
            Some("Windows"),
            MICROSOFT_DATA,
            &[],
        ),
    ];
    let read = sources(
        &[(
            SystemUse::RunningSystem,
            &["/dev/mapper/vg-root", "/dev/dm-1", "/dev/nvme0n1p3"],
        )],
        "",
    );
    let drives = listing(&devices, "/dev/mapper/vg-root", &read, "");
    assert_eq!(find(&drives, "/dev/dm-1").kind, DriveKind::System);
    let windows = find(&drives, "/dev/nvme0n1p4");
    assert_eq!(windows.system_use, SystemUse::RunningSystem);
    assert_eq!(windows.volume_use, SystemUse::Free);
    assert_eq!(windows.auto_mount, Some(open(false)));
}

#[test]
fn a_second_internal_disk_is_free_as_a_disk_and_as_a_volume() {
    let devices = vec![
        partition(
            "/d/nvme",
            "/b/p2",
            "/dev/nvme0n1p2",
            Some("ext4"),
            None,
            LINUX_DATA,
            &["/"],
        ),
        partition(
            "/d/sata",
            "/b/sda1",
            "/dev/sda1",
            Some("ntfs"),
            Some("Games"),
            MICROSOFT_DATA,
            &[],
        ),
    ];
    let read = sources(&[(SystemUse::RunningSystem, &["/dev/nvme0n1p2"])], "");
    let drives = listing(&devices, "/dev/nvme0n1p2", &read, "");
    let games = find(&drives, "/dev/sda1");
    assert_eq!(games.system_use, SystemUse::Free);
    assert_eq!(games.volume_use, SystemUse::Free);
    assert_eq!(games.auto_mount, Some(open(false)));
}

/// Better Manager's and Better Files' sandboxes draw the owner's layout
/// from this fixture: Windows' disk is held, its partition is free.
#[test]
fn the_dual_boot_fixture_reads_the_disk_and_the_partition_apart() {
    let dir = std::env::temp_dir().join(format!("drive-mounts-layouts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drives.json");
    std::fs::write(
        &path,
        r#"[{"label":null,"kind":"system","mount_point":"/","size":288000000000,"uuid":"AA"},
           {"label":"OS","kind":"internal","mount_point":null,"size":733000000000,"uuid":"01D9",
            "system_use":"running_system","volume_use":"free"},
           {"label":"Old","kind":"removable","mount_point":"/media/me/Old","system_use":"/home","uuid":"BB"}]"#,
    )
    .unwrap();
    let drives = drive_mounts::listing::fixture_drives(&path);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(drives[1].system_use, SystemUse::RunningSystem);
    assert_eq!(drives[1].volume_use, SystemUse::Free);
    assert_eq!(choice::setting(&drives[1], &files("")), Some(open(false)));
    // A fixture that names one use means both, as before ticket 330.
    assert_eq!(
        drives[2].volume_use,
        SystemUse::SystemFolder {
            path: "/home".into()
        }
    );
}
