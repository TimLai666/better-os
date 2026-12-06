# Ticket 325 — A Better OS boot splash, with no end animation to wait for

**Blocked by:** none

**Blocked:** on the owner: ADR 0047's three decisions (the record itself,
how the component is turned off without removing it, and the artwork), and
a real boot on the owner's machine.

## Why

The owner, 2026-12-06: make Better OS's own boot splash ("那你干脆就做一个
BetterOS 的启动画面就好了"), good looking and animated ("弄好看一点，最好也要有
动画"). Ticket 139 found that the login screen sometimes never appears
because GDM 46 waits for `plymouth deactivate`, and plymouth 24.004.60's
two-step plugin, with Zorin's `zorin-logo` theme (`[boot-up]
UseEndAnimation=true`), can lose the end of its end animation, so the
deactivate never returns. A splash with no end animation in any mode cannot
hold it. Once installed, this component is the long-term fix for ticket 139's
cause on that path; the hand-made `zorin-logo-noend` the owner may have
applied (priority 210) is outranked and comes back if this is removed.
Ticket 139 itself is not edited here (pull request 45 owns it).

## What to build

- `engineering/specs/boot-splash.md` and ADR 0047.
- A two-step theme (`packaging/boot-splash/better-os.plymouth`) with
  `UseEndAnimation=false` and `UseFirmwareBackground=false` in all seven
  modes; the mark, the password card, field, bullet, padlock and Caps Lock
  images as SVG sources (`packaging/boot-splash/art/`); the 60-frame
  animation (a light crossing the mark, a WinUI-style progress ring) and the
  PNGs made at package build by `crates/boot-splash-art`.
- The `better-boot-splash` package from `packaging/build-deb.sh`, its
  maintainer scripts (`packaging/maintainer/boot-splash.sh`: the
  `default.plymouth` alternative at 300, every initramfs rebuilt in a
  transient unit), `packaging/verify-deb.sh` checks, the manifest, the
  built-in catalogs, and the CI lists.
- Tests: the art crate, the maintainer script test on a scratch
  alternatives root, and the container check
  (`packaging/boot-splash/container/`) that installs and removes it through
  a daemon-like sandbox on a real systemd with two kernels and reads every
  initramfs.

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
- The owner has answered ADR 0047's decisions, and Disable either works or
  is not offered for this component.

## Notes

- 2026-12-06, built. The theme, the art crate, the package, the scripts and
  their tests, the manifest (placeholder checksums, as every unreleased
  component has), the catalogs (manager-core, launcher-platform), the CI
  steps, and the evidence in
  `/home/tim/Developer/better-os-evidence/boot-splash/`: `plymouth/` is the
  real plymouthd 24.004.60 with its X11 renderer (`plymouth-x11` from
  Ubuntu's archive, bound into a bubblewrap sandbox, never installed) in a
  Xephyr inside a headless sway, at scale 1 (1920x1080) and 2 (2880x1800),
  with the loop as a GIF from 30 real frames each; `composed/` is the art
  tool's own composition, the 60-frame loop at plymouth's 30 Hz; `theme/` is
  the generated images (95 KiB).
- The container check could not run on this machine (no Docker daemon); its
  first run is CI's.
- Disable does not stop the splash: the component has no units, and
  switching the alternative needs root. Until ADR 0047's decision 2 this is
  a known gap against AGENTS.md's rule that disabling keeps a component off.
- Two-step 24.004.60 has no HiDPI image lookup; at scale 2 the images are
  interpolated (spec, promise 7).
