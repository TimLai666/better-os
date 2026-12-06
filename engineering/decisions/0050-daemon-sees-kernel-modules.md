# ADR 0050: The daemon sees the kernel modules tree and still loads no module

## Status

Accepted by the owner on 2026-12-06 ("好，讓它看得到": let it see them). It
amends the hardening list of
[ADR 0007](/engineering/decisions/0007-privileged-daemon-ipc.md), which
says a change needs a record of its own. Everything else in ADR 0007
stands.

## Context

ADR 0007 gave `better-manager-daemon.service` `ProtectKernelModules=yes`.
systemd.exec(5) describes three effects, the same in systemd 249 (Ubuntu
22.04) and 255 (Ubuntu 24.04):

1. `CAP_SYS_MODULE` leaves the unit's capability bounding set.
2. A system call filter makes `init_module`, `finit_module` and
   `delete_module` (the `@module` set) fail with `EPERM`
   (`apply_protect_kernel_modules`: `SCMP_ACT_ERRNO(EPERM)`, in
   `src/core/execute.c` at v249 and `src/core/exec-invoke.c` at v255).
3. `/usr/lib/modules` is made inaccessible (`protect_kernel_modules_table`
   in `src/core/namespace.c`, both versions; v249 adds `/lib/modules` on a
   split-`/usr` build, which Ubuntu is not).

The third effect reaches every process the daemon starts: apt, dpkg, the
maintainer scripts of every package it installs, and the triggers dpkg
runs at the end, `update-initramfs` among them. `mkinitramfs` does not fail
when it cannot read `/lib/modules/<release>`. On Ubuntu 24.04
(initramfs-tools 0.142ubuntu25.8, `/usr/sbin/mkinitramfs` lines 265 to
268) it prints `W: missing /lib/modules/<release>` and
`W: Ensure all necessary drivers are built into the linux image!` and goes
on to write an initramfs with no drivers. A package that rebuilds the
initramfs (plymouth and its themes, firmware, a kernel, cryptsetup's
initramfs hooks) installed through Better Manager could therefore leave a
machine whose root is on an encrypted or otherwise module-backed device
unable to boot, and say nothing about it.

The property had already broken one feature: the USB-C recovery's check
before a reload ran in the daemon, could never see `ucsi_acpi`, and refused
every reload (ticket 101, 0.2.17 on the owner's machine). That check moved
to the helper's unit. The independent review of PR 48, the Better OS boot
splash, which depends on `plymouth-theme-spinner`, found the general case.
ADR 0014 had already written that a repair of an interrupted kernel or
initramfs upgrade "can fail inside the sandbox", unverified.

## Decision

The daemon's unit drops `ProtectKernelModules=yes` and keeps the first two
effects by name:

```ini
CapabilityBoundingSet=~CAP_SYS_MODULE
SystemCallFilter=~@module
SystemCallErrorNumber=EPERM
```

- `SystemCallErrorNumber=EPERM`, because a deny list without it kills the
  caller (`apply_syscall_filter`: `scmp_act_kill_process()` when no error
  number is set). A maintainer script that runs `modprobe` now gets the
  same `EPERM` it got before and goes on. It is the unit's only
  `SystemCallFilter=`, so the error number applies to `@module` alone.
- No `NoNewPrivileges` follows. A system call filter implies it only when
  the process starting the service lacks `CAP_SYS_ADMIN`
  (`context_has_no_new_privileges`, both versions; checked before the
  bounding set takes effect at `execve`). The daemon runs as root and its
  bounding set keeps `CAP_SYS_ADMIN`, the same reason
  `RestrictNamespaces=`, `LockPersonality=` and the other filters it
  already had never brought it in. ADR 0007's reason not to set it
  (maintainer scripts run setuid helpers) stands.
- No other capability is removed, so nothing dpkg, apt or a maintainer
  script used is taken away. A script's `modprobe` or `insmod` failed
  before this record and fails the same way after it.
- `systemd-analyze security --offline=yes` (systemd 255) scores the unit
  6.2 before and after.

`/usr/lib/modules` is readable, never writable by anything but dpkg
itself, which could already write it (the unit has no `ProtectSystem=`).
Being able to read the modules tree gives a process nothing it could not
read on any Ubuntu machine without privilege; the files are
world-readable.

## Evidence

- `crates/manager-daemon/tests/unit_paths.rs` and
  `packaging/verify-deb.sh` hold the unit (in the tree and in the built
  package) to exactly these lines, with no `ProtectKernelModules=`, no
  `NoNewPrivileges=`, and one `SystemCallFilter=`.
- `packaging/hardware-unit/check.sh` section 7, in CI's Ubuntu 24.04
  container with systemd 255 as PID 1 and one kernel's modules installed
  in the image (never loaded: they are not the runner's kernel), starts
  units built from the installed unit's own `[Service]` lines and shows:
  `/lib/modules/<release>` listed and a module file read; `CAP_SYS_MODULE`
  absent from the bounding set and `CAP_SYS_ADMIN` present; `NoNewPrivs` 0;
  `init_module`, `finit_module` and `delete_module` returning `EPERM` with
  the caller still running; `delete_module` returning `EPERM` with only the
  filter in place, where a control unit without the filter and the
  bounding set gets the kernel's `ENOENT` (the module name exists nowhere,
  so the control unloads nothing); and `mkinitramfs` for that kernel
  writing an initramfs with drivers in it, where the same command with
  `ProtectKernelModules=yes` added back writes one with none.
- Only CI runs that check. No systemd 249 runs it: the container is Ubuntu
  24.04 on every leg of the matrix, so the 22.04 rule is read from the
  v249 source and manual, not run.

## What this does not change

- The USB-C recovery's module reload stays in its helper unit, the only
  unit with `CAP_SYS_MODULE` (ADR 0046), and its check before a reload
  stays there too, so the answer is about the unit that will load the
  file. ADR 0046's reason against reloading in the daemon's own unit (every
  maintainer script would inherit module loading) is still true.
- The other units that set `ProtectKernelModules=yes` (the boot-time
  hardware restore, the login screen watch, the login supervisor, the
  touchpad scroll pass-through, and the helper units) run no package
  scripts and keep it.
- `DevicePolicy=closed` stays. Whether hooks that look at block devices
  (cryptsetup's initramfs hook, `resume`, `grub-probe`) work under it is
  ADR 0014's open question and is not answered here.

## Alternatives

- **Keep `ProtectKernelModules=yes` and run package transactions in a
  separate unit without it.** Every maintainer script and trigger would
  move to a second sandbox to review, and the daemon's upgrade path (ADR
  0028) already depends on where dpkg runs.
- **`BindReadOnlyPaths=/usr/lib/modules` beside `ProtectKernelModules=yes`.**
  Relies on the order systemd applies its own inaccessible mount and a
  bind of the same path, which is not documented, and systemd 255 drops a
  duplicate mount entry in cases ADR 0029 ran into for `/sys`.
- **Leave it and tell people to run `update-initramfs -u` from a
  terminal.** The person cannot know it is needed until the machine does
  not boot.
