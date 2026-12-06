# The Better OS boot splash

What `better-boot-splash` promises, what it leaves out, and how to tell it is
done. Why it is its own component and how it is switched on is
[ADR 0048](/engineering/decisions/0048-better-os-boot-splash.md); the
design direction, the reference it was drawn from, and the three directions
the owner chose from are in
[`design/boot-splash/decisions.md`](/design/boot-splash/decisions.md); the
work is ticket 325. Ticket 139 is why it must never wait for an end
animation.

## What the person sees

**Steps**, the direction the owner chose on 2026-12-06 (their word:
「Steps」) from three (Trace, Steps, Pulse; the other two are kept only as
renders in `/home/tim/Developer/better-os-evidence/boot-splash/directions/`).
On one flat cool near-black (`#0b0e14`), with a great deal of empty screen:
a two-step staircase drawn in one white line with square-cut ends and
mitred corners, 128 px, and on its top tread a dot in DESIGN.md's dark
accent (`#60cdff`); under it the wordmark "Better OS" drawn as strokes, at
85% white. Every two seconds the dot fades in on the lowest tread, jumps
to the middle one and then to the top (each jump rises quickly and travels
with a smooth start and stop, over an arc that clears the riser's corner,
0.48 s), rests on top, and fades out.

| Moment | What is drawn |
| --- | --- |
| Booting, shutting down, restarting | the staircase with the climbing dot, the wordmark; a boot message, if any, centred under them |
| Disk password | the still mark (the dot on top) and the wordmark; lower, a quiet outlined field (no card, no padlock) on the same centre line, white dots for what is typed, Caps Lock under it when on, the prompt under the field |
| Updates, system upgrade, firmware upgrade, reset | the still mark and the wordmark; "Installing Updates..." (or the mode's title) and "Do not turn off your computer" under them; a 240 by 3 px accent bar on a dark track (`#1c2330`), with "N% complete" |

Every text is plymouth's: messages and prompts come from the system, titles
from the theme file, in plymouth's label font (the initramfs carries Ubuntu's
font when it is installed, `/usr/share/initramfs-tools/hooks/plymouth`). The
titles are English: plymouth translates them only from its own catalog.

## Promises

1. **No wait plymouth can lose.** Every mode of the theme
   (`boot-up`, `shutdown`, `reboot`, `updates`, `system-upgrade`,
   `firmware-upgrade`, `system-reset`) says `UseEndAnimation=false`;
   two-step defaults a mode that leaves it out to true
   (`plugin.c:1162-1167`). The only animation is the throbber. In 24.004.60,
   `become_idle` (`plugin.c:2177`) calls `start_end_animation`, which with
   the end animation off hides the bar, stops each throbber with no trigger
   (`ply_throbber_stop (view->throbber, NULL)`, which stops it at once:
   `ply-throbber.c`, `ply_throbber_stop` and `ply_throbber_stop_now`) and
   pulls the idle trigger itself (`plugin.c:1496-1512`). Boot progress never
   starts an end sequence (`on_boot_progress`, `plugin.c:2098`, checks
   `use_end_animation` first), and the `animation-` and `startup-animation-`
   sequences are never loaded (`view_load_end_animation` returns at once,
   `plugin.c:319-320`). So `plymouth deactivate` and `plymouth quit` are
   answered as soon as plymouthd reads them. Ubuntu 22.04's plymouth
   0.9.5+git20211018 has the same code; it has no `system-reset` mode and
   ignores that group.
2. **The loop.** Two-step's throbber shows frame
   `n × (t mod 2 s) ÷ 2 s` of its `throbber-*.png` frames (loaded in version
   order), on a timer of 30 per second (`ply-throbber.c:53-58`,
   `animate_at_time`, `on_timeout`), and loops until stopped. The theme has 60
   frames, one per tick; plymouth draws no faster than 30 per second
   whatever the panel's rate. The dot is clear at both ends of the loop,
   so the last frame leads into the first.
3. **The mark moves itself.** The mark and wordmark are `watermark.png`,
   drawn in every state; each frame is a column of the same size. With both
   alignments at 0.5, two-step places the watermark (`view_load`,
   `plugin.c:688-693`) and the throbber (`view_start_progress_animation`,
   `plugin.c:951-958`) at the same pixel. A frame covers the mark's box with
   the background colour and draws the mark at that moment, so the dot can
   leave the top tread; outside the mark's box a frame is clear,
   so the wordmark and messages show through. That holds only on one flat
   colour: the theme's `BackgroundStartColor` equals its
   `BackgroundEndColor` (plymouth paints a gradient only when they differ,
   `view_load`) and no `background.png` ships. When the throbber stops,
   or a password is asked for, the still mark stays.
4. **No firmware logo.** `UseFirmwareBackground=false` in every mode, so the
   ACPI BGRT image is never loaded (`plugin.c:1352-1358`). The vendor's
   logo, which the firmware draws before Linux starts, gives way to the
   Better OS mark; on a machine without a BGRT image it looks the same. No
   `bgrt-fallback.png` ships.
5. **The password field never sits under a message.** Two-step writes a
   message under the throbber (`MessageBelowAnimation`, `plugin.c:2231-2234`)
   and has no way to take it down, so the field sits lower
   (`DialogVerticalAlignment=.7`). It was checked at 1920 by 1080, 1440 by
   900 (2880 by 1800 at scale 2) and 1366 by 768; on a shorter screen a
   long-lived message can come close to the field.
   **The field is centred under the mark.** Two-step centres the padlock
   image and the field together (`view_show_prompt`) and will not show a
   splash without a padlock image (`show_splash_screen`), so `lock.png` is
   one clear pixel wide and the field stands on the mark's centre line.
6. **A typed question is hard to read.** For a question (not a password)
   plymouth draws the typed text in black and two-step does not change the
   colour (`ply-entry.c:96`); the field is dark, so such text is dark on
   dark. Disk passwords are dots, which are white. No Ubuntu or Zorin boot
   step asks a question through plymouth that this project knows of; the
   first version's light field (legible, but out of place) was traded for
   this.
7. **Scale.** The images are drawn for scale 1. Two-step 24.004.60 has no
   `@2x` lookup: every image is loaded at device scale 1 and interpolated on
   a scale-2 display
   (`ply_pixel_buffer_fill_with_argb32_data_at_opacity_with_clip_and_scale`).
   The mark is lines and a dot of 5 or more pixels with no hairline, so
   they enlarge cleanly; text is drawn at the display's scale. Plymouth
   chooses scale 2 only when the panel is dense enough (`get_device_scale`,
   Ubuntu's patches 0016 and 0017).
8. **Small.** The 65 images, 64 KiB, are copied into every initramfs; a
   test fails above 160 KiB.
9. **Reproducible.** The still sources are in `packaging/boot-splash/art/`
   (the wordmark, the empty padlock image, the field, the typed dot, Caps
   Lock); the mark and its frames are formulas in `crates/boot-splash-art`
   (`directions.rs`). `packaging/build-deb.sh` runs `better-boot-splash-art
   theme` to make the theme file and the PNGs; no PNG is checked in. The
   output reads no font and writes no time, so the same source makes the
   same bytes (a test).
10. **Original artwork.** Every image, the wordmark's letterforms included,
    is drawn for this project and is GPL-3.0-or-later like the repository;
    no font or third-party asset, so `docs/third-party-licenses.md` gains
    nothing for it.

## Install and removal

Through Better Manager, like every component: one action installs it, one
removes it, and both go through `better-manager-daemon` and apt with no new
method. The package's maintainer scripts (`packaging/maintainer/boot-splash.sh`):

- **Install and upgrade** register `/usr/share/plymouth/themes/better-os/better-os.plymouth`
  as a `default.plymouth` candidate at priority 300 with the
  `default.plymouth.grub` slave (`better-os.grub`, black, as Zorin's), and
  rebuild the initramfs of every kernel (`update-initramfs -u -k all`) only
  when what it carries changes: when configuring makes this theme the
  selected one, or when it stays selected and its files changed. A checksum
  of the theme directory, written to `/var/lib/better-os/boot-splash.sha256`
  after each rebuild that carried the theme, tells the two apart, so an
  upgrade that changes no theme file rebuilds nothing.
- **Removal** takes the candidate out; update-alternatives goes back to the
  best remaining one in automatic mode (Zorin OS: `zorin-logo` at 200, or a
  hand-made `zorin-logo-noend` at 210; Ubuntu: `bgrt` at 110), and, when the
  Better OS theme had been the selected one, every initramfs is rebuilt. The
  checksum goes with it, and purge deletes it too.
- **A choice made by hand** (`update-alternatives --set` or `--config`,
  manual mode) is never changed, and nothing is rebuilt for it. Removing the
  Better OS theme while it is the manual choice returns the alternative to
  automatic mode.
- **A failed rebuild** (decided 2026-12-06 under the one-action-undo rule)
  fails an install (`postinst configure`), so Better Manager rolls the
  install back. On removal and on dpkg's abort paths it is a warning that
  names the command to run (`sudo update-initramfs -u -k all`), and the
  removal finishes: `update-initramfs` writes the new image beside the old
  one and renames it only when it is complete (`generate_initramfs` in
  `/usr/sbin/update-initramfs`), so the old initramfs stays in place and
  boots (initramfs-tools 0.142ubuntu25.8, lines 142-151),
  while a removal that failed would leave the
  package half-configured and impossible to remove or roll back.
- **The rebuild runs in a transient system unit** named
  `better-boot-splash-initramfs.service`, when systemd runs and this is not
  a chroot, so it is outside the daemon's `ProtectKernelModules=yes` and the
  initramfs keeps its modules. The fixed name means two never run at once:
  while one runs, the script waits for it (up to 15 minutes) and then starts
  its own. If dpkg is killed while the unit runs, the unit runs to the end on
  its own (it belongs to PID 1), is unloaded, and `dpkg --configure -a`
  runs the script again. In a chroot or a container without systemd the
  rebuild runs in place.
- GRUB's own configuration is not regenerated: the slave file is the black
  background Zorin's theme also names, and it reaches GRUB at the next
  `update-grub` the system runs.

**Open (P1, the owner decides):** this package's own rebuild runs outside
the daemon's sandbox, but other packages' do not. When Better Manager
installs it on a machine without plymouth, apt installs plymouth (and
whatever else is missing) from inside `better-manager-daemon.service`;
plymouth's postinst runs `update-initramfs -u -k all` and initramfs-tools'
trigger runs `update-initramfs -u` there, where `/usr/lib/modules` is
hidden, and either can leave an initramfs without kernel modules.
`packaging/boot-splash/container/check-fresh.sh` reproduces that install and
counts the modules in every initramfs (CI only). Two related findings wait
with it: `two-step.so` is shipped by `plymouth-theme-spinner` on 22.04 and
24.04, not by `plymouth`, so without it the initramfs hook skips the theme
and the boot falls back to text; the package should depend on it and its
health check should fail without the module file, but adding the dependency
brings another rebuild inside the daemon's sandbox, so both changes wait for
the P1 decision.

**Installed or removed, never disabled** (decided 2026-12-06, ADR 0048).
Making the splash stop showing means switching the alternative and
rebuilding every initramfs, which needs root, and only the package's own
maintainer scripts have it; the daemon gains no method for it. So the
manifest says `remove_to_turn_off: true`, `manager-core` refuses Disable for
it (`ManagerError::RemoveToTurnOff`), and the component's page in Better
Manager shows no Disable but a disabled card that says why: "This component
can't be disabled. It changes how the computer starts, which needs
administrator rights only its installation has, so it is either installed or
removed. Remove it to go back to how this computer was before." (zh-TW:
「這個元件無法停用。它改變的是電腦開機的方式，這需要只有安裝時才有的系統
管理員權限，所以它只有安裝和移除兩種狀態。移除它，就會回到這台電腦原本的
樣子。」). Remove is one action and leaves the machine as it was. A manager
from before the field ignores it and still offers Disable, which there
changes only the record; the first manager that carries this component
also carries the field.

## How to tell it is done

- `cargo test -p boot-splash-art`: the default is Steps; no mode has an end
  animation, and an omitted key would count as on; the theme names its
  directory and places the mark and frames at one pixel; the background
  under the mark is one flat colour with no image; every image two-step looks
  up is made at the column's size, with no card; the dot rests over the
  middle of each tread, touching it, and never cuts a riser while it jumps;
  the loop ends where it starts and no frame jumps; frames draw only the
  mark's box; the mark has no gradient, filter or shadow; output is byte
  for byte reproducible and under 160 KiB.
- `cargo test -p better-core`, `-p manager-core`, `-p manager-gui`: the
  manifest field defaults to false and round-trips; Disable is refused for
  the boot splash and Remove is planned; the page's reason exists in both
  locales.
- `packaging/tests/boot-splash.test.sh`: the maintainer scripts against the
  real update-alternatives on a scratch root: a fresh install outranks 200
  and 210 and rebuilds once in the named transient unit and records the
  checksum; an upgrade with the same theme rebuilds nothing and one that
  changed it rebuilds once; removal gives the 210 theme back, rebuilds and
  forgets the checksum; a manual choice survives install and removal with no
  rebuild; without systemd or in a chroot the rebuild runs in place; a failed
  rebuild fails an install but only warns on removal and on abort-remove;
  a rebuild already running is waited for, and one that never ends fails an
  install and warns on removal; purge removes the checksum; with no
  update-initramfs it registers and says so.
- `packaging/verify-deb.sh`: the package holds only the theme file (the
  default direction's, byte for byte), the grub file, the five stills, the
  60 frames the watermark's size, and the notices; the background is one
  colour; every mode turns the end animation off; the scripts register at
  300, remove, and rebuild every initramfs through `systemd-run`.
- `packaging/boot-splash/container/run.sh` (CI, Ubuntu 22.04 and 24.04, amd64
  and arm64): on a real systemd with two kernels, apt installs and removes the
  package from inside a unit sandboxed like `better-manager-daemon.service`;
  every initramfs then boots the Better OS theme with no end animation and
  keeps its modules, removal restores the stand-in at 210 and each
  initramfs's exact theme listing, and a manual choice survives with no
  rebuild; an unchanged reinstall rebuilds nothing; removing a hand-chosen
  Better OS theme falls back to the stand-in automatically; a removal whose
  rebuild fails still removes the package, warns, and leaves the previous
  initramfs intact. `check-fresh.sh`, on an image without plymouth, installs
  through the same sandbox and reports whether any initramfs was left
  without kernel modules (the open P1; reported, not enforced).
- Rendered by the real plymouthd 24.004.60 with its X11 renderer
  (`plymouth-x11` from Ubuntu's archive, never installed: bound into a
  bubblewrap sandbox in a Xephyr inside a headless sway) at scale 1
  (1920 by 1080 and 1366 by 768) and 2 (2880 by 1800): boot with its loop, a
  message, the disk password, updates, system upgrade, firmware upgrade,
  reset, shutdown, and restart, in
  `/home/tim/Developer/better-os-evidence/boot-splash/directions/steps/`;
  Trace and Pulse, not chosen, beside it with the side-by-side sheet.
- Owed on the owner's machine: a real boot, the password prompt of an
  encrypted disk if there is one, a shutdown, and the gap between GDM's
  "starting to manage displays" and plymouthd's `SIGRTMIN+21` (ticket 139).
