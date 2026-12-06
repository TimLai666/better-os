# Better Files GUI policy

The decisions ticket 34 had to make, and why. Issue #6 leaves each of these
open or asks for an explicit policy rather than a silent choice.

## View preferences are global, per user

One file holds the view mode, the sort key and direction, folders-first, the
item scale, the hidden-entry preference, and the language:

```
$XDG_CONFIG_HOME/better-os/files/view.json
```

Every tab is opened from it and every change is written back to it. There is no
per-folder store.

The reason is reversibility. `files_core::ViewPreferences` already lives on the
tab, so a per-folder rule can be added later by writing a different value into
one tab; nothing in the model or the file has to change. Shipping per-folder
first would have been the irreversible choice, because a directory-keyed store
has to decide eviction, what an unwritable or read-only directory does, and what
a moved or renamed directory inherits — and none of those is answerable before
there is a window to observe people using.

A missing file is the defaults. A corrupt file is the defaults plus a notice the
window shows once, rather than a silent revert of settings the user chose.

## Bookmarks live in the shared XDG file

Favorites are stored in:

```
$XDG_CONFIG_HOME/gtk-3.0/bookmarks
```

One URI per line, with an optional display label after a space. Nautilus, Nemo,
Thunar, and PCManFM read the same file, so a folder pinned in Better Files is
pinned in the session's other file managers too.

Three consequences are deliberate.

**Labels go in the shared file, not in a side-car.** The format has a place for
them, so there is no private store to drift out of step with the shared one.

**Foreign lines survive byte for byte.** A line this build does not understand —
an `sftp://` bookmark, a comment, a blank line, a scheme a newer GTK added — is
kept as the exact bytes it was read as, at the exact index it was read at.
Reordering swaps our bookmarks between the positions our bookmarks already
occupy, so a foreign line never moves and never disappears. This is the same
rule Better App Chooser applies to `mimeapps.list`, for the same reason: the
file belongs to the desktop, not to us.

**A missing target is a state, not a deletion.** A bookmark whose folder is gone
stays in the list, drawn as unavailable, and the file on disk is untouched. "The
disk is not plugged in right now" and "the user wants this gone" are different
sentences, and only the second one is an edit.

## Pinning: drag, and a context action beside it

Dropping a directory from the content area onto the Favorites section creates a
bookmark and never moves the directory. That is a real GPUI drag: the content
row carries a typed payload and the Favorites drop zone accepts it.

A pointer drag is not reachable from a keyboard or a screen reader, so the same
action is also a right-click on a content row, a click on the Favorites drop
zone (which pins the current location), and `Alt+Up` / `Alt+Down` / `Delete` on
a focused favourite for reorder and removal. Issue #6 asks for the drag *and*
for keyboard-accessible alternatives; both exist, and neither is a stand-in for
the other.

Dragging a favourite between two other favourites to reorder is modelled
(`BookmarkFile::move_to`) and reachable from the buttons and the keyboard. The
pointer reorder gesture inside the sidebar is not wired yet.

## The sidebar's order

Owner, 2026-11-16 (ticket 132). Top to bottom: the places (Home, the
person's folders, Recent, Trash), Favorites, Applications, Dropbox, each
plugin's section, Devices (This PC and the drives), the tailnet's machines.
The drives sit above the other computers. `sidebar::NAV_ORDER` is the one
place the order is written; the pane draws its groups in that order, and the
keyboard moves through them in the order they are drawn.

## The system drive is named after the running system

Owner, 2026-11-16 (ticket 138). The drive the running system lives on
(`DriveKind::System`, the one mounted at `/`) is called what the running
system calls itself: `NAME` in its os-release ("Zorin OS"), or `PRETTY_NAME`
when there is no `NAME`, whatever its filesystem label says. The file is read
only by `better_core::host` (`/etc/os-release`, and `/usr/lib/os-release`
when that is missing, as os-release(5) orders them). When neither names a
system, the drive is "System drive" / 「系統磁碟」, never a guessed
distribution. Every other drive keeps its label, or is named by its size;
another Linux install on another partition is not looked into.

**Its picture is its own system's** (owner's report of 2026-11-22, ticket
330). The running system's drive is drawn as a drive with the running
distribution's own logo above it: the icon its os-release names in `LOGO=`
(`zorin-logo` on Zorin OS, read only by `better_core::host`), looked up by
the shared icon theme rule (`better_core::icon_theme::distribution_logo`:
the theme's application directories and `pixmaps`, then its `places`). When
os-release names no logo, names a path rather than an icon, or no theme has
it, the drive is the neutral system drive: a drive under a small screen, no
company's mark. Both windows ask `better_ui::icon_set::system_logo` and draw
`Glyph::SystemDrive`, in Better Files' sidebar and This PC tiles and in
Better Manager's Drives section. No other drive is given a logo: a partition
holding another operating system (Windows beside Linux) is a plain internal
drive. No Better OS picture may carry another company's mark or a lookalike
of one; `icon_set::tests::no_object_carries_a_four_pane_window_mark` refuses
the four-pane window block that 0.2.16 to 0.2.17 drew on the system drive
and, in four colours, on the apps picture.

`drive_mounts::listing::Drive::naming` decides the name, so the sidebar, the
This PC tiles, the path bar's root crumb (which opens `/`), search's "in …"
at `/`, the drive's dialogs and notices, and Better Manager's Drives section
all say the same thing. A storage-service device that the drive listing also
has (`drives::is_device`: the same block or the same mount point, such as the
running system on an external SSD) is drawn as that drive, and its toasts and
confirmations use the drive's name too. No Properties view for a drive exists
yet; one built later takes its name from `Drive::naming`.

## Nothing the running system uses is ejected or formatted

Ticket 171. UDisks2 marks the drive the system runs from only when it is
internal, so a system installed on a USB drive, a live USB, or `/home` or
swap on an external disk is listed by the storage service like any stick.
Whether a drive may be ejected, unmounted, powered off, formatted, or have an
image written to it is decided in one place, `storage_platform::system_use`,
from the kernel's mount table (`/proc/self/mountinfo`), its swap list
(`/proc/swaps`), `/etc/fstab`, and `/sys` (device-mapper and RAID slaves,
a loop device's backing file, a device number's node), matched against
UDisks2's devices.

- **The rule is the right way round.** A drive is the person's only when
  everything of it that is mounted is mounted where removable media is
  mounted for a person: `/media/<name>/…` or `/run/media/<name>/…` where
  `<name>` is an account in the login range (`login.defs`' `UID_MIN` to
  `UID_MAX`, looked up through the system's account database), or Better
  OS's own `/mnt/better-os`. A bare `/media/backup` is the system's. A drive is **held** when any volume on it, or under an
  unlocked container, logical volume or loop file on it (an ISO booted with
  `iso-scan`, a snap), is mounted anywhere else (`/`, `/home/<anyone>`,
  `/srv`, `/opt`, `/nix`, `/var/lib/docker`, `/tmp`, a live medium), holds
  swap in use (a partition, or the filesystem a swap file is on), or is named
  by an `/etc/fstab` line outside Better OS's own block or by the `What=`
  of a mount or automount unit under `/etc/systemd/system`,
  `/run/systemd/system`, or the generators' `/run/systemd/generator`,
  `generator.early` and `generator.late` (a gpt-auto `/efi` or `/boot`
  automount that has not fired yet; units under `/mnt/better-os`, which
  systemd makes of Better OS's own fstab block, are not counted) (a quoted tag, `UUID="…"`, and the
  `/dev/disk/by-*` forms count the same). A ZFS dataset holds
  the drives UDisks2 reports as `zfs_member` of its pool; a bcachefs mount
  holds every member it names; a mount whose source UDisks2 does not know
  (`/dev/root`) is found by its device number. A btrfs filesystem across
  several drives holds all of them.
- A drive is **free** only when the mount table was read, every held mount
  and swap was traced to a drive, and this drive is not one of them.
  Anything else is **unknown**, and unknown is treated as held.
- **A disk and a filesystem are two answers** (ticket 330, owner's report of
  2026-11-22). Everything above is about the **disk**: whether it may be
  ejected, powered off, formatted or written an image to, which is refused
  when anything on it is held (`SystemDrives::of_drive`, the listing's
  `system_use`). Whether one **filesystem** may be unmounted, and whether its
  "Mount automatically" is the person's, asks only what the running system
  uses that filesystem for (`SystemDrives::of_volume`, the listing's
  `volume_use`): held when it is mounted outside a person's media folders
  (`/`, `/boot`, `/boot/efi`, `/usr`, `/var`, `/home`, …), is swap in use,
  is an unlocked container or LVM physical volume one of those is on, or is
  named by an fstab line outside Better OS's block; free otherwise, and
  unknown when something was not traced. Windows' partition on the disk Linux
  runs from is on a held disk and is itself free: it is never ejected or
  formatted from here, it can be unmounted, and its automatic mounting is the
  person's choice, as it was before 0.2.17. The EFI system partition,
  Microsoft's reserved partition and recovery partitions (Windows', a
  vendor's such as `MYASUS`) stay unlisted by their partition type
  (`HIDDEN_PARTITION_TYPES`) as before.
- Better Files' menu for a partition that is free on a held disk offers
  **Unmount** (when it is mounted where the desktop mounts on demand, not at
  `/` and not under `/mnt/better-os`, which its choice owns) and neither
  Eject nor Format, and says: "Something on the same disk is in the running
  system's use, so the disk can't be ejected or formatted." /
  「同一顆磁碟上有系統正在使用的東西，所以不能退出或格式化這顆磁碟。」, whatever
  holds the disk (the running system, a system folder, swap, another
  partition's fstab line, or a use that cannot be told). The rule for
  unmounting on its own is one predicate, `drive_mounts::choice::unmountable`,
  which Better Files' Unmount and the unmount after turning a drive off both
  ask.
  Format stays off for it: Better Files formats a device the storage service
  lists, and on a disk that holds the running system ticket 171 offers no
  Format at all; a person who means to erase Windows uses the disk tool
  that shows the whole partition table. An unmount that fails says "Couldn't
  unmount {drive}: {detail}" / 「無法卸載「{drive}」：{detail}」.
- Better Files' menu for a drive that is held or unknown offers neither
  Eject nor Format and says why in one line, which is also what a refusal
  says when a request was sent anyway: "This drive holds the running system,
  so it can't be ejected or formatted." /
  「這個磁碟上有正在執行的系統，所以不能退出或格式化。」; "This drive holds a
  folder the running system uses, …" / 「這個磁碟上有系統正在使用的資料夾，…」;
  "This drive holds swap the running system uses, …" /
  「這個磁碟上有系統正在使用的置換空間，…」; "The system's mount table
  (/etc/fstab) names this drive, …" / 「系統的掛載表（/etc/fstab）指定了這個
  磁碟，…」; and for unknown "Better Files can't tell whether the running
  system uses this drive, so it can't be ejected or formatted." /
  「無法確定系統是否正在使用這個磁碟，所以不能退出或格式化。」. Write to Drive
  does not list it.
- Better Files reads the rule itself, from its own drive scan, for its own
  rows and for the storage service's (by the UDisks2 drive object a report
  names). The storage service's reports carry no such field: a Better Files
  already released reads them strictly, and a field it does not know would
  make it drop the whole device list. Reports a client reads are no longer
  `deny_unknown_fields` from now on; requests the service reads still are.
  `crates/storage-service/tests/released_client.rs` reads this service's
  replies with v0.2.16's own types.
- The same rule refuses the request where it is carried out: Better Files'
  session, the storage service (`storage.system.running_system`,
  `storage.system.folder:<path>`, `storage.system.swap`,
  `storage.system.table`, `storage.system.unknown`), the direct UDisks2
  eject and unmount of a drive the storage service does not list, Better
  Manager's Drives section, and `manager-daemon`'s `SetMountAutomatically`
  (`system_drive`, which also locks the drive's "Mount automatically" choice
  in both windows). Unmounting and "Mount automatically" are refused by the
  filesystem's own use (ticket 330), in Better Files' direct UDisks2 unmount
  as in the daemon; Eject, power-off, Format and Write to Drive by the
  disk's. A window mounts or unmounts after a change only when
  the daemon made it.
- **The device confirmed is the device erased.** Format and Write to Drive
  carry the stable identity of the device the person confirmed. The dialog
  closes, saying "The drive was removed or replaced while this was open, so
  nothing was erased." / 「這個視窗開著時磁碟被拔除或換掉了，所以沒有清除任何
  東西。」, when its device goes or another device takes its object path; the
  session compares again before sending, and the service refuses
  (`storage.erase.device_changed`) when the device at that path is another
  one. A service older than the field is asked again without it, after the
  window's own comparison. The identity is read again from the device at
  the moment of action, not from what the service last heard.
- **A device that cannot be told from another is said to be so.** A
  device's identity is stable (a filesystem UUID, partition UUID, serial or
  WWN), weak (only its model, size and port) or volatile (only its kernel
  name). Decided 2026-11-21 (second review of ticket 171): a weak or
  volatile identity may still be formatted or written to, and the
  confirmation names it by what the person can check, label, size and model,
  with "Better Files can't tell this drive from another one like it. Check
  that it is {device} before you erase it." / 「Better Files 無法分辨這個磁碟
  和另一個相同的磁碟。清除之前，請確認它是{device}。」. When another connected
  device has the same identity, any erase is refused
  (`storage.erase.ambiguous`: "Another connected drive looks exactly like
  this one, so Better Files can't be sure which to erase. Unplug the other one
  and try again." / 「另一個已連接的磁碟和這個一模一樣，Better Files 無法確定
  要清除哪一個。請拔除另一個後再試一次。」).

Known limits: a swap file is traced to the drive its filesystem is on, and a
loop file whose backing file is gone leaves every other drive unknown.

## Devices without the storage service

Ticket 35 connected the Devices section to the storage layer, and
`engineering/specs/files-integration-policy.md` records how. What remains true from this
ticket is the fallback underneath it.

When neither the session service nor an in-process engine can produce device
states, the section is built from the mount table, which is what a session can
honestly report on its own: which filesystems are mounted, which look external,
and how much their identity is worth. A device whose identity is only a kernel
name is drawn with "identity valid for this connection only", because that is
what `storage_core::IdentityConfidence::Volatile` means.

Every device in that fallback reads as `DeviceStateKind::Unknown`, which never
reads as safe to unplug.

## Drives that are not mounted are not shown

Ticket 127, ADR 0032. Every drive the sidebar would list with a filesystem
UUID has a "Mount automatically" choice, in its context menu and in Better
Manager's System page (Drives), which read and change the same thing.

- **Defaults** (owner, 2026-11-15): the system drive is always on and cannot
  be changed; removable drives and discs are on; another internal partition
  is on only when the system mounts it at boot today, because of a line in
  `/etc/fstab` someone else wrote (then the choice is locked and says so) or
  because Better OS was asked to.
- **Only what the system mounted for itself is locked** (ticket 330): `/`,
  and a filesystem it uses as a system folder (`/home` on its own
  partition) or for swap. Another partition on the same disk is not, so
  Windows beside Linux keeps its switch. A locked row's words come from
  facts: "System drive · always mounted" / 「系統磁碟・一律掛載」 only for the
  drive at `/`; "Used by the system at {path} · always mounted" /
  「系統使用中（{path}）・一律掛載」 for a system folder; "Used by the running
  system" / 「正在執行的系統使用中」 for one that is not mounted. "Always
  mounted" is never said of a filesystem that is not mounted.
- **The sidebar and "This PC" list** a drive that is mounted, an internal
  drive that is on and did not mount (with the reason systemd gave and
  Retry), a removable drive that is on and not yet mounted ("Not mounted",
  mounts when clicked: the desktop mounts it on arrival), and a locked
  encrypted drive that is on. A drive that is off and not mounted is not
  listed.
- **"Show other drives"** in the window's `…` menu, the place Better Files
  keeps its settings, lists every drive, those that are off included, so one
  can be turned back on from its context menu. It is remembered with the
  other preferences.
- A drive with no filesystem UUID has no choice (the choice is kept by
  UUID); it is listed while mounted, and otherwise under "Show other
  drives", where it says "Not mounted" and mounts when clicked.
- Turning a removable drive on mounts it now through UDisks2; turning a
  drive off unmounts a mount UDisks2 made. A mount under `/mnt/better-os` is
  the daemon's, and the daemon unmounts it.
- A change that is refused, dismissed at the password prompt, or fails is
  said in the window with its reason; a dismissed prompt says nothing.

## Times are shown in local time

The modified and deleted columns format timestamps as `YYYY-MM-DD HH:MM` on the
local wall clock, through `better_core::local_time`, the one conversion every
Better OS program shares (ticket 146). It asks the C library, which reads `TZ`
and `/etc/localtime` and their daylight-saving rules, so each timestamp gets
the offset in force at it. On a machine with no readable zone the time is UTC
and ends in ` UTC`, never a guessed offset. A trash entry's `DeletionDate` is
the trashing person's local time, as the trash specification says and every
file manager writes it, so it is read and written in local time too.

One known effect: Better Files and Better Git 0.2.16 and older wrote that
stamp in UTC. An item they trashed now reads as if the stamp were local, so its
deleted time shows shifted by the machine's UTC offset (eight hours early in
Taipei). Nothing is lost and restore is unaffected, because the stamp only
orders and labels the item. The record carries nothing that tells an old stamp
from a new one, so no entry is guessed at and corrected.

## Opening a file is a typed intent, not a launch

`files_core::open_intent` decides what opening an entry means, as a closed enum
rather than a path: a directory navigates, an application launches through its
desktop id, a file opens with whatever its association resolves to. Ticket 35
connected the second and third to `app-catalog-platform` and Better App Chooser;
`engineering/specs/files-integration-policy.md` records how. There is still no second
launcher and no second association lookup in this crate, which is the property
the typed intent exists to keep.

## The GUI does not run as root

`better-files` reads its own effective uid from `/proc/self/status` before
opening a window and exits if it is 0. There is no code path that elevates, and
every filesystem change goes through the `files-operations` job engine as the
session user.

## Folder sizes (ticket 126)

A folder's Size cell, its row in the details panel, the preview's size line,
the grid tile's caption, and the status bar's total for a selection all show
the folder's total: the sum of the regular files beneath it, each hard-linked
file counted once, without following a symbolic link and without entering
another filesystem (`files_platform::folder_size`). A symbolic link adds
nothing; a folder's own directory blocks add nothing.

- **When.** Nothing is measured until the folder's listing is in, so the
  listing and its first frame are not slowed. The walks run on one thread of
  their own, one folder after another in the order the view lists them
  (`files_gui::folder_sizes`). Until a folder's answer arrives its cell says
  "Calculating…" / "計算中…".
- **Sorting.** A measured total is written into the model as the entry's size,
  so sorting by size uses it; a folder without a number sorts after every
  known size in both directions, and moves into place when its number arrives.
  Selection is by identity, so it stays on the same entries.
- **Bounds.** A folder with more than 1,000,000 entries, or still being walked
  20 seconds after it started, says "More than N items" / "超過 N 個項目", with N
  what was counted. One visit to a folder may look at 5,000,000 entries in 120
  seconds across all its folders; a folder never reached says "—" and why.
- **Leaving.** Leaving the folder cancels its walks between two entries and
  drops their answers.
- **What is not walked.** Folders on a network filesystem or a FUSE mount
  (`MountTable::reach`, from the mount table alone), and everything in the
  Trash, say "—" with the reason in a tooltip. "Show folder sizes" in the View
  menu turns all of it off (folders say "—", and the sizes are taken out of the
  model so a size sort is what it was); "Folder sizes on network locations"
  turns walking network and FUSE folders on. Both are stored with the other
  view settings (`folder_sizes`, `folder_sizes_on_network`). Better Files has
  no separate Settings window, so the View menu is where they live.
- **Unreadable.** A folder that cannot be listed says "Can't read" / "無法讀取",
  never 0. A folder with unreadable folders inside shows "≥ total" with how
  many could not be read in its tooltip, and sorts by the part it could read.
- **Cache.** An answer is kept for five minutes. The folder watcher forgets
  it sooner: a change the open folder's watch reports forgets the changed
  folder, the open folder, and every cached folder above it; and each measured
  folder of the visit (up to 256) has a watch of its own, so a file added
  directly inside it is seen while its total is on screen.

**Limit.** A change two or more levels inside a folder that is not open is not
seen by any watch (one inotify watch per folder in a tree would exhaust the
user's limit), so such a total can be up to five minutes old when the person
comes back to it. A change made between a walk finishing and that folder's own
watch being placed (a few milliseconds) is missed the same way.

## Application sizes

The Applications view (ticket 128) shows how much space each application
takes, in the Size column, its grid tile, the Properties panel, and the
application details panel. Every figure comes from a record the system
already keeps, read without privilege (`files_platform::app_size`):

| Where it came from | What the size is |
| --- | --- |
| A Flatpak (its entry resolves into `flatpak/app/<id>/…`, or it runs `flatpak`) | `flatpak info --show-size`, the app alone. The runtime named in the deployment's `metadata` is shared with other apps and not added; the panel names it. |
| A Snap (its entry is in snapd's desktop folder) | The current revision's `/var/lib/snapd/snaps/<name>_<rev>.snap`, the revision `/snap/<name>/current` points at. |
| An AppImage, or a program in the person's home | The program file's size. |
| Anything else | dpkg's `Installed-Size` of the package `dpkg-query -S` names as the desktop entry's owner. |

A Debian application is its package alone, and the note under its size says
so. Adding the dependencies only it uses was considered and not done: dpkg
records what a package depends on, not which of those nothing else needs,
and apt's "installed automatically" mark is not that either, so any total
would be a guess.

When there is no record, the cell is "—" and its tooltip, and the panels,
give the reason: no installed package owns the entry, more than one does,
the package records no size, Flatpak did not answer, the snap revision is
gone, the program file is gone, or dpkg could not be asked. No size is ever
filled in from a default.

The person's own data for an application is never part of its size. It is
shown as a separate "Data" figure only where its folder is known for
certain: a Flatpak's `~/.var/app/<id>` and a snap's `~/snap/<name>`. A native
application's `~/.config` folder has no recorded name, and guessing one
would count another program's files. The folder is measured by the same
walk as a folder's size (`files_platform::folder_size`, above): hard links
once, never across a filesystem. A data folder it cannot count in full
(more than 200,000 items, a part it cannot read, or longer than 20 seconds)
shows no Data figure rather than part of one.

Sizes never hold up the listing. The view lists at once, each row reading
"Calculating…" until its size is known; then one thread
(`files-application-sizes`) asks dpkg once for every package and `flatpak`
once per Flatpak, and the view is listed again in place, keeping selection
and scroll. Sizes are kept for ten minutes and forgotten when the catalog
changes. A size sort orders the known sizes and puts every row without one after
them in either direction, as it does a folder without a size.
