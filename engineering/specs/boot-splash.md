# The Better OS boot splash

What `better-boot-splash` promises, what it leaves out, and how to tell it is
done. Why it is its own component and how it is switched on is
[ADR 0048](/engineering/decisions/0048-better-os-boot-splash.md); the work is
ticket 325. Ticket 139 is why it must never wait for an end animation.

## What the person sees

On black, the Better OS mark: a 136-pixel tile in DESIGN.md's two accent
blues (`#60cdff`, the dark appearance's accent, to `#005fb8`, the light
one's), lit from the top left, holding two rising chevrons. Under it, a white
progress ring like WinUI's indeterminate ProgressRing: the arc's head runs
ahead and its tail catches up while the whole turns a quarter, once every two
seconds. In the first 1.2 seconds of each loop a soft band of light crosses
the tile from its top-left corner and leaves; then it rests.

| Moment | What is drawn |
| --- | --- |
| Booting, shutting down, restarting | the mark, the light, the ring; a boot message, if any, centred under the ring |
| Disk password | the mark; under it a card (`#2b2b2b`, 8 px corners) with a padlock and a light field with the accent edge of a focused field, dots for what is typed, Caps Lock under it when on, the prompt under the card |
| Updates, system upgrade, firmware upgrade, reset | the mark; "Installing Updates..." (or the mode's title) and "Do not turn off your computer" under it; a 280 by 4 px bar in the dark accent on `#333333`, with "N% complete" |

Every text is plymouth's: messages and prompts come from the system, titles
from the theme file, in plymouth's label font (the initramfs carries Ubuntu's
font when it is installed, `/usr/share/initramfs-tools/hooks/plymouth`). The
titles are English: plymouth translates them only from its own catalog.

## Promises

1. **No wait plymouth can lose.** Every mode in `better-os.plymouth`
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
   `animate_at_time`, `on_timeout`), and loops until stopped. The theme has
   60 frames, one per tick. Plymouth draws no faster than 30 per second
   whatever the panel's rate. Both ends of the arc travel exactly one turn
   per loop and the light is gone before the loop ends, so the last frame
   leads into the first.
3. **The light falls on the mark.** The mark is `watermark.png`, drawn in
   every state, and each frame is a column of the same size (136 by 244)
   that is clear except for the light over the tile and the ring at the
   bottom. With both alignments at 0.5, two-step places the watermark
   (`view_load`, `plugin.c:688-693`) and the throbber
   (`view_start_progress_animation`, `plugin.c:951-958`) at the same pixel.
   When the throbber stops, or a password is asked for, the mark stays.
4. **No firmware logo.** `UseFirmwareBackground=false` in every mode, so the
   ACPI BGRT image is never loaded (`plugin.c:1352-1358`) and the screen is
   black from the moment the splash shows. The vendor's logo, which the
   firmware draws before Linux starts, gives way to the Better OS mark; on a
   machine without a BGRT image it looks the same. No `bgrt-fallback.png`
   ships.
5. **The password card never sits under a message.** Two-step writes a
   message under the throbber (`MessageBelowAnimation`, `plugin.c:2231-2234`) and
   has no way to take it down, so the card sits lower
   (`DialogVerticalAlignment=.74`). On a screen shorter than about 900
   logical pixels a long-lived message can still touch the card's top edge.
6. **The field shows a question's text.** For a question (not a password)
   plymouth draws the typed text in black and two-step does not change the
   colour (`ply-entry.c:96`), so the field is light (`#fbfbfb`).
7. **Scale.** The images are drawn for scale 1. Two-step 24.004.60 has no
   `@2x` lookup: every image is loaded at device scale 1 and interpolated on
   a scale-2 display
   (`ply_pixel_buffer_fill_with_argb32_data_at_opacity_with_clip_and_scale`).
   The art is made of smooth shapes with no hairline, so it enlarges
   cleanly; text is drawn at the display's scale. Plymouth chooses scale 2
   only when the panel is dense enough (`get_device_scale`, Ubuntu's patches
   0016 and 0017).
8. **Small.** The 66 images are 95 KiB in all (each is copied into every
   initramfs); a test fails above 160 KiB.
9. **Reproducible.** The SVG sources are in `packaging/boot-splash/art/`;
   the frames are a formula in `crates/boot-splash-art`
   (`frame_svg`). `packaging/build-deb.sh` runs `better-boot-splash-art
   theme` to make the PNGs; no PNG is checked in. The output reads no font
   and writes no time, so the same source makes the same bytes (a test).
10. **Original artwork.** Every image is drawn for this project and is
    GPL-3.0-or-later like the repository; no third-party asset, so
    `docs/third-party-licenses.md` gains nothing for it.

## Install and removal

Through Better Manager, like every component: one action installs it, one
removes it, and both go through `better-manager-daemon` and apt with no new
method. The package's maintainer scripts (`packaging/maintainer/boot-splash.sh`):

- **Install and upgrade** register `/usr/share/plymouth/themes/better-os/better-os.plymouth`
  as a `default.plymouth` candidate at priority 300 with the
  `default.plymouth.grub` slave (`better-os.grub`, black, as Zorin's), and,
  when it is then the selected theme, rebuild the initramfs of every kernel
  (`update-initramfs -u -k all`).
- **Removal** takes the candidate out; update-alternatives goes back to the
  best remaining one in automatic mode (Zorin OS: `zorin-logo` at 200, or a
  hand-made `zorin-logo-noend` at 210; Ubuntu: `bgrt` at 110), and, when the
  Better OS theme had been the selected one, every initramfs is rebuilt.
- **A choice made by hand** (`update-alternatives --set` or `--config`,
  manual mode) is never changed, and nothing is rebuilt for it. Removing the
  Better OS theme while it is the manual choice returns the alternative to
  automatic mode.
- **The rebuild runs in a transient system unit** when systemd runs and
  this is not a chroot, so it is outside the daemon's
  `ProtectKernelModules=yes` and the initramfs keeps its modules. A failed
  rebuild fails the script; a failed removal is undone by `postinst
  abort-remove`, which registers the theme again and rebuilds.
- GRUB's own configuration is not regenerated: the slave file is the black
  background Zorin's theme also names, and it reaches GRUB at the next
  `update-grub` the system runs.

**Off without removal is not built.** Better Manager's Disable records the
component off, but the splash keeps showing until it is removed: making it
stop needs root, and the daemon has no method for it (ADR 0048, decision 2
for the owner).

## How to tell it is done

- `cargo test -p boot-splash-art`: no mode has an end animation, an omitted
  key would count as on, every image two-step looks up is made at the right
  size, the loop has no jump, the light passes once and rests, the light is
  clipped to the drawn tile, frames are clear outside the mark and the ring,
  output is byte for byte reproducible and under 160 KiB.
- `packaging/tests/boot-splash.test.sh`: the maintainer scripts against the
  real update-alternatives on a scratch root: a fresh install outranks 200
  and 210 and rebuilds once in a transient unit; an upgrade rebuilds; removal
  gives the 210 theme back and rebuilds; a manual choice survives install
  and removal with no rebuild; without systemd or in a chroot the rebuild
  runs in place; a failed rebuild fails postinst and prerm, and abort-remove
  restores; with no update-initramfs it registers and says so.
- `packaging/verify-deb.sh`: the package holds exactly the theme, the grub
  file, 66 PNG images (60 frames the watermark's size), and the notices;
  every mode turns the end animation off; the scripts register at 300,
  remove, and rebuild every initramfs through `systemd-run`.
- `packaging/boot-splash/container/run.sh` (CI, Ubuntu 22.04 and 24.04, amd64
  and arm64): on a real systemd with two kernels, apt installs and removes the
  package from inside a unit sandboxed like `better-manager-daemon.service`;
  every initramfs then boots the Better OS theme with no end animation and
  keeps its modules, removal restores the stand-in at 210 and each
  initramfs's exact theme listing, and a manual choice survives with no
  rebuild.
- Rendered by the real plymouthd 24.004.60 with its X11 renderer
  (`plymouth-x11` from Ubuntu's archive, never installed: bound into a
  bubblewrap sandbox in a Xephyr inside a headless sway) at scale 1
  (1920 by 1080) and 2 (2880 by 1800): boot with its loop, a message, the
  disk password, updates, shutdown, and restart, in
  `/home/tim/Developer/better-os-evidence/boot-splash/plymouth/`.
- Owed on the owner's machine: a real boot, the password prompt of an
  encrypted disk if there is one, a shutdown, and the gap between GDM's
  "starting to manage displays" and plymouthd's `SIGRTMIN+21` (ticket 139).
