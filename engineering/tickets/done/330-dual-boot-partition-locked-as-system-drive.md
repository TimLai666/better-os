# Ticket 330 — Windows beside Linux is locked as the system drive, and the system drive wears Microsoft's logo

**Blocked by:** none

## Why

The owner's report on 0.2.17 (2026-11-22), with a screenshot of Better
Manager's System page, section 磁碟: two rows, "Zorin OS · 系統磁碟・一律掛載"
and "OS · 系統磁碟・一律掛載", both switches greyed out. "Why can this not be
changed any more? And now it is only mounted when I click it in Better
Files." The machine has one NVMe disk: the EFI partition at `/boot/efi`,
Microsoft's reserved partition, `nvme0n1p3` (NTFS, `OS`, Windows' system,
mounted on demand by UDisks2 at `/media/<account>/OS`), Windows' recovery
partition, `nvme0n1p5` (ext4, `/`, Zorin OS) and ASUS's `MYASUS` recovery
partition; swap is a file on `/`.

A second report the same day: in Better Files' 本機 (This PC) view the tile
"Zorin OS" is drawn with a drive under a four-pane Windows-style logo, while
Windows' own partition has the plain drive. "Why does Zorin OS's system drive
use Microsoft's picture?"

### Root cause, drives

Ticket 171 made `storage_platform::system_use::SystemDrives` the one rule for
what the running system holds, and it answers per **UDisks2 drive object**,
the whole disk (`SystemDrives::hold` marked `drive_object_of(device)`;
`of_device` returned the disk's answer). `drive_mounts::listing` put that
answer in `Drive::system_use` for every partition, and
`drive_mounts::choice::setting` locked "Mount automatically" with
`Locked::SystemDrive` for any partition whose `system_use` was not `Free`,
`Unknown` or `SystemTable`. `nvme0n1p5` at `/` holds the disk, so
`nvme0n1p3` got `RunningSystem` and was locked; Better Manager's description
printed "系統磁碟・一律掛載" for every `Locked::SystemDrive`, mounted or not.
`manager-daemon`'s `SetMountAutomatically` refused it the same way
(`system_drive`), and Better Files' direct UDisks2 unmount (the window's
follow-up when a drive is turned off) refused by the disk too. The test
`a_drive_holding_the_running_system_keeps_its_choice_and_its_mount` wrote
the mistake down as intended ("a second partition of the system disk").

The rule mixed two questions. Whether a **disk** may be ejected, powered off
or formatted is refused when anything on it is the system's: ticket 171 is
right about that. Whether one **filesystem** may be unmounted, and whether
its automatic mounting is the person's, depends only on what the system uses
that filesystem for.

What this machine's files hold (read 2026-11-22): `/etc/fstab` has the
installer's three lines (`/`, `/boot/efi`, `/swapfile`) and no Better OS
block; `/etc/udev/rules.d/90-better-os-drives.rules` does not exist. The
journal shows the owner turned Windows' partition on at 20:13:04 on
2026-11-16 (polkit `org.betteros.manager.drive-mounting`, a daemon reload,
`/etc/fstab` written) and off at 20:13:12 (a second reload, `/etc/fstab`
written again, the window unmounting `/media/<account>/OS` through UDisks2),
on 0.2.16. So the last choice was off and 0.2.17 dropped nothing; what 0.2.17
took away is the switch.

### Root cause, icon

`crates/better-ui/assets/icons/object/system-drive.svg` (ticket 147) drew the
drive under four blue squares in a two-by-two block, `M7.5 3h4.2v4.2H7.5z…`,
which is Microsoft's window mark. `files-gui::icons::drive_icon` gives it to
`DriveKind::System`. The apps picture (`apps.svg`) was four rounded tiles in
blue, orange, green and red in the same block, a lookalike of the four-colour
mark.

## What to build

- `SystemDrives` answers per volume as well as per disk: `of_volume`, held
  when the volume (or a volume unlocked from it, or traced to it through
  device-mapper slaves) is mounted outside a person's media folders, is swap
  in use, or is named by an fstab line outside Better OS's block. The listing
  carries both (`system_use` for the disk, `volume_use` for the filesystem).
- "Mount automatically" is locked only by `volume_use`
  (`SystemUse::keeps_mounted`), in both windows and in the daemon. Unmounting
  (the follow-up after turning a drive off, Better Files' Unmount, the direct
  UDisks2 unmount) asks `volume_use`; Eject, power-off, Format and Write to
  Drive keep asking the disk.
- Better Files offers Unmount for a mounted filesystem with no Eject whose
  volume is free and which is not at `/` or under `/mnt/better-os`, and says
  for a free partition on a held disk "This partition is on the same disk as
  the running system, so the disk can't be ejected or formatted." Format
  stays off there.
- Better Manager's words come from facts: "System drive · always mounted"
  only for the drive at `/`, "Used by the system at {path} · always mounted"
  for a system folder, "Used by the running system" for one not mounted.
- The system drive's picture is the running distribution's own logo (os-release
  `LOGO=`, looked up through `better_core::icon_theme`) over a plain drive, or
  a neutral system drive (a drive under a small screen); no picture carries
  another company's mark, and a test refuses the four-pane block.
- Spec first: `engineering/specs/files-gui-policy.md`.

## Done when

- Tests through the existing seams, no real mount: this machine's layout (dual
  boot on one disk), a separate `/home`, an encrypted root (LUKS on a
  partition, the mapped device at `/`), LVM, and a second internal disk, in
  `storage-platform` and `drive-mounts`; the menus in `files-gui`; the
  descriptions in `manager-gui`; the daemon's refusal; the logo lookup on
  Zorin, Ubuntu and a system naming no logo; the four-pane check.
- Screenshots of Better Manager's Drives section and Better Files' This PC
  and menu with a dual-boot fixture, light and dark, English and zh-TW, in a
  sandbox with fixture drives only, under
  `/home/tim/Developer/better-os-evidence/drives-dual-boot/`.
- How the owner's own machine looks after the next release is the owner's to
  confirm: the release notes of the version that carries this name the fix,
  and ticket 330 is cited there so the owner's check can answer it.

## Notes

- 2026-12-06, delivered. The rule is `SystemDrives::of_volume` beside
  `of_drive` (`crates/storage-platform/src/system_use.rs`), carried as
  `Drive::volume_use` (`drive-mounts`), and `SystemUse::keeps_mounted` is the
  one test for a locked choice in `drive_mounts::choice::setting` and
  `manager-daemon`'s `DriveChange::apply`. Better Files' Unmount is
  `context_menu::unmountable` and `Session::unmount_drive`; its direct
  UDisks2 unmount refuses by the volume (`Reach::Volume`), Eject by the disk.
  The disk rule of ticket 171 is unchanged: the dual-boot disk is still never
  ejected, powered off or formatted.
- The system drive's picture: `Glyph::SystemDrive`, `icon_set::system_drive`
  and `icon_set::system_logo` in `better-ui`, `distribution_logo` in
  `better_core::icon_theme`, `host::running_system_logo`. New neutral
  `system-drive.svg`, new `system-drive-base.svg`, redrawn `apps.svg` (a
  three-by-three grid in two colours). All first-party drawings, no
  attribution needed; none ships as a file of its own, so `verify-deb.sh`'s
  first-100-bytes rule does not apply, and the set's own test requires
  `<svg` first anyway.
- Vendor marks checked across `crates/better-ui/assets/icons` (90 objects,
  60 action files), `packaging/icons` (seven application icons and the
  awake status icons) and `crates/screenshot-gui/assets/icons`: the two
  above were the only ones. `view-grid` (an action mask, one tone, the
  usual grid-view symbol) and Better Launcher's icon (three tiles and a
  magnifier) were judged not to be marks.
- Screenshots, sandbox only (wayhand's headless sway, a private session bus
  whose only service directory is empty, sandbox `HOME`, fixture drives and
  fixture fstab, a stand-in `gsettings`, `tailscale` and `ibus-daemon`):
  `/home/tim/Developer/better-os-evidence/drives-dual-boot/`. Better
  Manager's Drives section and Better Files' This PC and Windows menu, light
  and dark, English and zh-TW, plus zoomed system-drive icons and the neutral
  icon with no logo found. The logo drawn is the machine's own Zorin OS logo
  (os-release is not redirected in a sandbox); the fixture's drives are not
  the machine's.
- 2026-12-06, review fixes (PR 44): Better Manager names the place the
  system uses a locked partition from `volume_use` (`/srv/data` for one
  bound there from `/media/…`), never from its first mount; Better Files says
  "Something on the same disk is in the running system's use…" for any free
  partition on a disk held or unknown for another reason (an fstab line of
  another partition included), not the disk's own reason; "may this be
  unmounted on its own" is one predicate, `drive_mounts::choice::unmountable`,
  which never takes `/`; mount units the generators wrote this boot
  (`/run/systemd/generator`, `.early`, `.late`, systemd.generator(7)) count
  as the system's table, except those under `/mnt/better-os`; the four-square
  check's comment says what it cannot see. Tests for each.
- Limits: the logo is read once per process, so an icon theme changed while
  a window is open shows after it restarts. Ubuntu's real `LOGO=` value and
  where Yaru keeps it were not observed on an Ubuntu machine; the test uses a
  fixture theme. How the owner's own machine looks is confirmed only after
  the next release (see Done when).
