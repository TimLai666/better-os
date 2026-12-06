# ADR 0048: Better OS's boot splash is its own component, chosen through the default.plymouth alternative

## Status

Proposed on 2026-12-06 (ticket 325), after the owner asked for a Better OS
boot splash that is good looking and animated. The direction is decided
(the owner chose Steps on 2026-12-06: 「Steps」); the record itself waits for
the owner on the two decisions at the end. ADR 0044's login path and ADR 0033's login
screen watch are unchanged.

## Context

Ticket 139 found why the login screen sometimes never appears: GDM 46 runs
`plymouth deactivate` synchronously on its main loop, and plymouth
24.004.60's two-step plugin answers it only after its end animation, which
the installed `zorin-logo` theme turns on in `[boot-up]`
(`UseEndAnimation=true`). A display change during that animation can lose the
signal it waits for, and the deactivate never returns. With
`UseEndAnimation=false` two-step stops its throbber at once and acknowledges
without waiting (`src/plugins/splash/two-step/plugin.c:1496-1512` in
24.004.60; the same code in 22.04's 0.9.5+git20211018).

Plymouth chooses its theme through the Debian alternative `default.plymouth`
(`/usr/share/plymouth/themes/default.plymouth`, with the slave
`default.plymouth.grub` for GRUB's background), and the initramfs hook
(`/usr/share/initramfs-tools/hooks/plymouth`) copies the selected theme into
every initramfs it builds. Ubuntu's themes register at 100 to 110, Zorin's
`zorin-logo` at 200, each from its package's postinst, and each rebuilds the
initramfs.

Better Manager installs packages from inside `better-manager-daemon.service`.
Its `ProtectKernelModules=yes` makes `/usr/lib/modules` inaccessible to
everything the daemon runs, dpkg's maintainer scripts included, so
`update-initramfs` run there finds no modules and builds an initramfs without
drivers.

## Decision

1. **Its own component.** `better-boot-splash` is a package of its own and a
   component in the catalog, installed and removed from Better Manager like
   the others. It is data only: a two-step theme file, a GRUB colour file,
   and PNG images. The login screen package (ADR 0044, ticket 265) is not
   its home, because the splash shows on every machine at every boot and
   shutdown, with GDM or with Better OS's login screen, and a person should
   be able to have one without the other. It is architecture-independent
   content packaged per release and architecture (`Architecture: amd64` or
   `arm64`, as `better-shell-adapter` is), so ADR 0002's asset names, the
   manifest's four variants, and `install.sh`'s tables stay as they are.
2. **The Debian mechanism, and nothing else.** Its postinst runs
   `update-alternatives --install` for `default.plymouth` at priority 300,
   with the `default.plymouth.grub` slave; its prerm runs
   `update-alternatives --remove`. 300 is above every candidate a Zorin OS or
   Ubuntu machine has (Ubuntu's 100 to 110, Zorin's 200) and above the
   hand-made `zorin-logo-noend` at 210 that ticket 139 suggested to the owner,
   so in automatic mode the Better OS splash is chosen, and removal gives the
   alternative back to the best remaining candidate. A choice made by hand
   (manual mode) is never changed, at install or at removal; removing the
   Better OS theme while it is the manual choice returns the alternative to
   automatic mode, which is what `update-alternatives --remove` does.
3. **Every initramfs, only when it changes.** The initramfs of every
   installed kernel is rebuilt (`update-initramfs -u -k all`, as plymouth's
   own postinst does) when configuring makes this theme the selected one,
   when it stays selected and its files changed (a checksum of the theme
   directory, kept in `/var/lib/better-os/boot-splash.sha256`, tells), and
   after a removal that took the selected theme away; never when the
   person's manual choice means nothing they boot changes. A failed
   rebuild fails an install, so it is rolled back; on removal and on
   dpkg's abort paths it is a warning naming the command to run, and the
   removal finishes, because `update-initramfs` replaces an image only once
   the new one is complete, so the old one still boots, while a removal
   that cannot finish leaves a package nobody can remove or roll back
   (decided 2026-12-06 under the one-action-undo rule).
4. **The rebuild runs outside the daemon's sandbox.** When systemd is
   running and this is not a chroot, the rebuild runs as a transient system
   unit (`systemd-run --wait --pipe`), always named
   `better-boot-splash-initramfs`, so two never run at once (a second waits
   for the first); it is PID 1's child, sees the whole file system, and
   finishes even if dpkg is killed; otherwise (a container without systemd, a chroot) it
   runs in place. This is a maintainer script choice, not a daemon change:
   `better-manager-daemon` gains no method, no polkit action, and no
   property, and any root maintainer script could already start a unit.
   Better OS's touchpad package does the same for its coldplug unit.
5. **No end animation, no firmware logo.** Every one of the seven modes
   writes `UseEndAnimation=false` (two-step defaults it to true in a mode
   that leaves it out) and `UseFirmwareBackground=false`. The animation is
   the throbber, which two-step stops at once.

## Options not taken

- **Part of the login screen package.** Couples a cosmetic, every-machine
  change to a root login path the owner adopts separately.
- **Writing `/etc/plymouth/plymouthd.conf` (`Theme=`).** Not the Debian
  mechanism; it bypasses the alternative, so the initramfs hook (which reads
  the alternative) and the person's own `update-alternatives --config`
  disagree with what boots.
- **A `script` module theme.** More motion is possible, but it is code in
  plymouth's script language, which AGENTS.md's language rule does not
  allow, and the two-step plugin is what every Ubuntu and Zorin theme uses.
- **A daemon method that rebuilds the initramfs.** Widens the privileged
  boundary for something a maintainer script can do itself.
- **The initramfs-tools trigger (`update-initramfs -u` deferred).** It
  rebuilds only the newest kernel's initramfs, and it would run inside the
  daemon's sandbox.

## Consequences

- One action installs it and one removes it, through Better Manager's
  existing component install; nothing else is needed. It takes effect at the
  next boot (`restart: reboot`).
- Installing it on a machine with several kernels takes as long as
  rebuilding each initramfs (an estimate of ten to thirty seconds each,
  not measured on the owner's machine).
- Plymouth's two-step draws every image at scale 1 and interpolates it on a
  scale-2 display (no `@2x` lookup exists in 24.004.60's
  `libply-splash-graphics`), so on a HiDPI panel the images are enlarged
  smoothly, not drawn at twice the pixels; the text is drawn at the display's
  scale.
- **Installed or removed, never disabled** (decided 2026-12-06 by the
  coordinator for the owner, on this record's recommendation). Better
  Manager's Disable flips the record and stops user units; this component
  has none, and making the splash stop showing needs root. So the manifest
  says `remove_to_turn_off: true` (a top-level field a released manager
  ignores), `manager-core` refuses Disable for it, and the component's page
  offers Remove and says why there is no Disable. No daemon method is added.
  A manager from before the field still shows Disable, which there changes
  only the record; the first manager that carries this component carries the
  field too.
- The look is Steps, which the owner chose on 2026-12-06 (「Steps」) from
  three directions (`design/boot-splash/decisions.md`): a two-step
  staircase with an accent dot that climbs it. It keeps every rule above.
  Trace and Pulse, not chosen, were removed from the source and are kept
  only as renders in `/home/tim/Developer/better-os-evidence/boot-splash/directions/`.

## Decisions for the owner

1. Accept this record: its own component, priority 300, the rebuild in a
   transient unit.
2. Rebuilds other packages run inside the daemon's sandbox (open,
   2026-12-06). When Better Manager installs this package on a machine
   without plymouth, apt installs plymouth inside
   `better-manager-daemon.service`, and plymouth's postinst and
   initramfs-tools' trigger run `update-initramfs` there, where
   `ProtectKernelModules=yes` hides `/usr/lib/modules`; an initramfs can be
   left without kernel modules. `packaging/boot-splash/container/check-fresh.sh`
   reproduces that install in CI. Adding `plymouth-theme-spinner` to Depends
   (it, not `plymouth`, ships `two-step.so` on 22.04 and 24.04) has the same
   effect, so it waits for this decision too. The daemon's unit is not
   changed here.

The direction was the second decision; the owner answered it on 2026-12-06
with 「Steps」, after turning the first version's glossy tile and ring down
as dated.
