# Ticket 325 — A Better OS boot splash, with no end animation to wait for

**Blocked by:** none

**Blocked:** on the owner: ADR 0048's two decisions (the record itself, and
rebuilds other packages run inside the daemon's sandbox), and a real boot on
the owner's machine.

## Why

The owner, 2026-12-06: make Better OS's own boot splash ("那你干脆就做一个
BetterOS 的启动画面就好了"), good looking and animated ("弄好看一点，最好也要有
动画"), more designed ("再改更有設計感"); on the first version, a glossy
tile over a ring: "很丑哎，你这个风格感觉很老气，很像几十年前的风格". Ticket
139 found that the login screen sometimes never appears because GDM 46 waits
for `plymouth deactivate`, and plymouth 24.004.60's two-step plugin, with
Zorin's `zorin-logo` theme (`[boot-up] UseEndAnimation=true`), can lose the
end of its end animation, so the deactivate never returns. A splash with no
end animation in any mode cannot hold it. Once installed, this component is
the long-term fix for ticket 139's cause on that path; the hand-made
`zorin-logo-noend` the owner may have applied (priority 210) is outranked
and comes back if this is removed. Ticket 139 itself is not edited here
(pull request 45 owns it).

## What to build

- `engineering/specs/boot-splash.md`, ADR 0048, and the design direction in
  `design/boot-splash/decisions.md` (reference, three directions, the
  choice).
- The two-step theme of the chosen direction, Steps
  (`packaging/boot-splash/directions/steps.plymouth`, named by `DEFAULT`),
  with `UseEndAnimation=false` and `UseFirmwareBackground=false` in all
  seven modes and one flat background. The wordmark, the empty padlock
  image, field, dot and Caps Lock as SVG sources
  (`packaging/boot-splash/art/`); the flat mark and its 60 frames as
  formulas in `crates/boot-splash-art`, which makes the PNGs at package
  build.
- The `better-boot-splash` package from `packaging/build-deb.sh`, its
  maintainer scripts (`packaging/maintainer/boot-splash.sh`: the
  `default.plymouth` alternative at 300, every initramfs rebuilt in a
  transient unit), `packaging/verify-deb.sh` checks, the manifest, the
  built-in catalogs, and the CI lists.
- Installed or removed, never disabled: the manifest's `remove_to_turn_off`,
  `manager-core`'s refusal, and the reason on the component's page in Better
  Manager.
- Tests: the art crate, better-core, manager-core and manager-gui, the
  maintainer script test on a scratch alternatives root, and the container
  check (`packaging/boot-splash/container/`) that installs and removes it
  through a daemon-like sandbox on a real systemd with two kernels and reads
  every initramfs.

## Done when

- Every check in the spec's "How to tell it is done" passes, the container
  check in CI on all four targets.
- On the owner's machine, after installing it from Better Manager: it shows
  at boot, shutdown and restart; `update-alternatives --query
  default.plymouth` selects it; `lsinitramfs` of every kernel's initrd lists
  `better-os`; and in the journal the gap between GDM's "GDM starting to
  manage displays" and plymouthd's `SIGRTMIN+21` is a fraction of a second
  (ticket 139's check). Removing it from Better Manager gives the previous
  splash back.
- The owner has answered ADR 0048's decisions.

## Notes

- 2026-12-06, first version built (the theme, the art crate, the package,
  the scripts and their tests, the manifest with placeholder checksums, the
  catalogs, the CI steps). The owner turned its look down as dated.
- 2026-12-06, second pass: the glossy tile is retired; three flat
  directions, each with its own mark whose motion is the mark itself
  (Trace, Steps, Pulse), one flat background, no card behind the field, a
  stroke-drawn grotesk wordmark. Disable is not offered
  (`remove_to_turn_off`). Evidence in
  `/home/tim/Developer/better-os-evidence/boot-splash/directions/`: per
  direction, the real plymouthd 24.004.60 with its X11 renderer
  (`plymouth-x11` from Ubuntu's archive, bound into a bubblewrap sandbox,
  never installed) in a Xephyr inside a headless sway, at scale 1
  (1920x1080) and 2 (2880x1800): boot, a message, the password, updates,
  shutdown and restart, and the boot loop as a GIF from 30 real frames; and
  the side-by-side sheet. The first version's renders are in
  `boot-splash/plymouth/` and `composed/`, kept for comparison.
- The container check could not run on this machine (no Docker daemon); its
  first run is CI's.
- Two-step 24.004.60 has no HiDPI image lookup; at scale 2 the images are
  interpolated (spec, promise 7). A vignette was tried and dropped: scaled
  to the panel, its 8-bit steps showed as rings.
- 2026-12-06, the owner chose Steps (「Steps」). It is the package's direction;
  Trace and Pulse were removed from the source and kept as renders in
  `/home/tim/Developer/better-os-evidence/boot-splash/directions/trace/` and
  `pulse/`. Polished: wider treads (the middle one was narrower than the
  dot), the dot centred on each tread's drawn top, hops that rise first and
  clear each riser's corner (a test checks every frame), the wordmark 36 px
  under the staircase and about as wide, no padlock so the password field
  is on the mark's centre line, and the title and bar placed for 1366x768
  too. Re-rendered in real plymouth: every mode (boot, message, password,
  updates, system upgrade, firmware upgrade, reset, shutdown, restart) at
  1920x1080 and 1366x768 scale 1 and 2880x1800 scale 2, in
  `/home/tim/Developer/better-os-evidence/boot-splash/directions/steps/`.
- 2026-12-06, review of pull request 48: a failed rebuild now fails only an
  install; on removal and abort paths it warns and the removal finishes. An
  upgrade that changes no theme file rebuilds nothing (a checksum in
  `/var/lib/better-os/boot-splash.sha256`, removed on purge). The rebuild
  runs in the fixed unit `better-boot-splash-initramfs`, and a second one
  waits for the first. The container check gained an unchanged-upgrade, a
  hand-chosen-removal and a failed-rebuild-removal case, and
  `check-fresh.sh` installs on an image without plymouth to show whether a
  module-less initramfs is left (the P1).
- **Open, waits for the owner (P1):** rebuilds that other packages run
  inside the daemon's sandbox (plymouth's postinst, initramfs-tools'
  trigger) can leave an initramfs without modules. Held with it:
  `plymouth-theme-spinner` (which ships `two-step.so` on 22.04 and 24.04)
  as a dependency, and a health check that fails without the module file.
