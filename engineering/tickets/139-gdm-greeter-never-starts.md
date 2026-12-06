# Ticket 139 — Sometimes the login screen never appears after a (re)boot

**Blocked by:** none (a stuck boot with GDM debug logging on was recorded on 2026-12-06)

## Why

The owner reported on 2026-11-16 that the machine often stays on the boot
splash, especially after Restart, once for good (forced power-off).

## What was seen (read only, all 34 recorded boots since 2026-07-30)

- Every normal boot: `gdm.service` starts at about 6 s and opens the greeter
  session (`New session c1 of user gdm`, `gdm-wayland-session`) about 4 s
  later.
- Boots 2026-11-16 20:42 (31 s, then reset) and 20:43 (16 min, then forced
  off): `gdm.service` started, and no greeter session was ever opened —
  nothing from `gdm-launch-environment` or `gdm-wayland-session` at all.
  `gnome-remote-desktop` timed out asking GDM over D-Bus at 31 s.
- Better OS units (`better-touchpad-scroll@event5`, `better-hardware-restore`)
  ran the same way in the stuck boots and in the good one right after them.
- A hang before the journal is flushed leaves no boot record, so earlier
  stuck boots the owner remembers may simply not be recorded.
- `ucsi_acpi ... GET_CONNECTOR_STATUS failed (-110)` appears in the 20:43
  boot (ticket 101); a link is not established.

## Next step

- The owner chose the `zorin-logo-noend` splash on 2026-12-06 (Notes) and
  runs its commands themselves. Once they say it is done, check it is in
  force: `update-alternatives --query default.plymouth` shows `Value:
  /usr/share/plymouth/themes/zorin-logo-noend/zorin-logo-noend.plymouth`,
  and `lsinitramfs /boot/initrd.img-<version> | grep zorin-logo-noend` finds
  it in the initrd of every installed kernel.
- On each boot after the change, read the journal by boot ID: GDM's next
  debug line after "GdmManager: GDM starting to manage displays" (with
  debug logging on, "enumerating seats from logind") follows within a
  fraction of a second, not after the 3.5-3.7 s wait of the old splash, and
  systemd's "Received SIGRTMIN+21 from PID … (plymouthd)" comes right before
  it. A boot where that gap is back means the old theme is in force again.
- Keep the ticket open until the change is confirmed: either a run of clean
  boots long enough to make luck unlikely (3 of 34 boots stuck before it, so
  30 clean boots still leave about a 6 % chance), or a journal that shows the
  short gap together with a display change during the splash, the case that
  used to hang.
- Ask the owner whether an external monitor (DP-2 is connected now) was
  plugged in during the stuck boots of 2026-11-16 20:42, 20:43 and
  2026-12-06 14:31. The lost signal needs the displays of `card1` to change
  while the splash ends, and plugging or waking a monitor is one way.
- Ask the owner whether Ctrl+Alt+F3 reaches a text login when stuck.
- Turn GDM debug logging back off once the owner has chosen the fix and the
  ticket closes.

## Notes

- 2026-11-21 (read only): every boot since GDM debug logging came on (boot
  IDs `ea8d30f6`, `a7a3f9da`, `9ea9b8c6`) opened the greeter 3–4 s after
  `gdm.service` started. No stuck boot has happened with debug logging on, so
  the ticket still waits for one.
- `journalctl -b -N` offsets do not match `journalctl --list-boots` on this
  machine (the clock is unreliable: the current boot lists as starting on
  2026-10-12), so name a boot by its ID (`journalctl -b <boot-id>`), never by
  an offset.
- The login screen watch from ticket 140 is not installed here; it is not
  released yet.
- Boot `a7a3f9da`'s last journal line is `PM: suspend entry (s2idle)` with no
  resume after it. The cause is unknown.
- 2026-12-06 (read only): the first stuck boot with debug logging on,
  boot `7e17ec82ad474f17a454cfc122c522c2`, evidence in
  `better-os-evidence/139/` (`boot-1-login-path.txt` and the watch's record).
  GDM logged `GdmManager: GDM starting to manage displays` at 6.96 s and
  nothing after it. At 31.98 s `gnome-remote-desktop` timed out asking
  `org.gnome.DisplayManager` for its objects, so GDM's main loop was blocked.
  The watch (ticket 140) found no login screen at 37.5 s and stopped GDM;
  GDM ignored SIGTERM until systemd's 90 s stop timeout, and systemd then
  killed `gdm3` **and a `plymouth` process in GDM's cgroup (pid 1547)**.
  `plymouth-quit.service` then timed out as well (127.7 s to 147.9 s). The
  watch recorded `still_missing`.
- In the good boot right after it (boot `d1275ae1`), GDM also logs nothing
  for 3.9 s after "starting to manage displays", and its next line
  (`enumerating seats from logind`, 10.861 s) comes 1 ms after systemd
  receives `SIGRTMIN+21` from plymouthd (10.860 s), the signal plymouthd
  sends when it stops showing the splash. The stuck boot has no
  `SIGRTMIN+21` at all. So GDM waits for a `plymouth` command it ran, and in
  the stuck boot plymouthd never answered it. Root cause therefore sits in
  plymouthd giving the screen up (seat0 `CanGraphical` was true and `card1`
  was present, as in good boots); why plymouthd hangs is not known yet. That
  GDM's wait is a synchronous child is read from the journal timing and the
  killed `plymouth` child, not from GDM's source.
- Consequence for the watch: restarting GDM cannot help while plymouthd is
  stuck (the new GDM asks the same plymouthd), and GDM takes 90 s to die.
  The recovery to build is: when the login screen is missing and a
  `plymouth` client in the display manager's cgroup has been waiting, end
  plymouthd (SIGKILL, it ignores a quit it cannot serve) so GDM's command
  returns and GDM goes on by itself; only then, if the login screen is still
  missing, restart GDM with a short kill timeout. Ticket 267's login
  supervisor runs plymouth itself and must not wait on it without a
  deadline either.
- 2026-12-06, owner: not now ("先不要") to letting the watch end a stuck
  plymouthd before it restarts GDM. The watch keeps ADR 0033's one action;
  ask again only with new evidence or when the owner brings it up.

### 2026-12-06: Root cause (read only)

Sources: gdm3 `46.2-1ubuntu1~24.04.10+zorin1` (zorinos/patches PPA) and
plymouth `24.004.60-1ubuntu7.2` (Ubuntu noble-updates), both the installed
versions, downloaded with their `.dsc` and checked against its MD5 sums,
Debian patches applied. Excerpts of every line cited below, the per-boot
timelines, the script that made them, and the sysstat record are in
`better-os-evidence/139/2026-12-06-*` and `2026-11-16-sar-stuck-boot-e1ea8df0.txt`.
Paths are inside those source trees. Stuck boots are `dadcd6fd` (2026-11-16
20:42), `e1ea8df0` (20:43, 16 minutes), and `7e17ec82` (2026-12-06 14:31);
the other 31 recorded boots reached the login screen, except `53853f76`,
whose journal holds 7 s and says nothing about it.

**Verified: GDM's main loop waits on `plymouth deactivate` with no time
limit.** `gdm_manager_start()` (`daemon/gdm-manager.c:2660`) runs
`plymouth --ping` (line 154) and, when that succeeds, `plymouth deactivate`
(line 172), both through `g_spawn_command_line_sync`, which waits for the
child to exit. It is called from the bus-name callback in `daemon/main.c:431`,
on the main loop, and the package is built with `-Dplymouth=enabled`
(`debian/rules:19`). Nothing else runs on that loop until the child exits,
which is why `gnome-remote-desktop`'s D-Bus call timed out and why GDM never
ran its SIGTERM handler. GNOME's current `main` still does the same
(`daemon/gdm-manager.c:181` on 2026-12-06).

**Verified: the stuck child was `plymouth deactivate`, and plymouthd had
answered the ping.** The `plymouth` client gives up on `--ping` after 30 s
(`client/plymouth.c:46` and `:1185`) and exits 1, after which GDM would treat
plymouth as gone and carry on. In `7e17ec82` the child (pid 1547) was still
alive when systemd killed it at 127.7 s, about 120 s after GDM logged
"starting to manage displays" (6.96 s). The client could not have been stuck
connecting either: the socket is blocking, but plymouthd listens with a
`SOMAXCONN` backlog (`libply/ply-utils.c:233`). So the ping had returned,
plymouthd's event loop answered it between 6.96 s and 36.96 s, and the command
it never completed is `deactivate`.

**Verified: plymouthd answers `deactivate` only after its splash reports
idle, and with this theme that means after an end animation.** `on_deactivate`
(`main.c:1369`) pauses the device manager and asks the splash to become idle.
Only the idle callback (`on_boot_splash_idle`, `main.c:1343`) calls
`deactivate_splash`, which acknowledges GDM and, through
`detach_from_running_session`, sends systemd `SIGRTMIN+21` (`main.c:1789`,
`:1954`). The missing `SIGRTMIN+21` in all three stuck boots therefore means
the idle callback never ran. The default theme is `zorin-logo`
(`update-alternatives --query default.plymouth`), a `two-step` theme with
`[boot-up] UseEndAnimation=true`. For it, `become_idle`
(`plugins/splash/two-step/plugin.c:2177`) waits for every view's throbber to
reach its last frame and then for its 37-frame end animation, counting one
pull per view on one trigger (`start_end_animation`, `plugin.c:1485-1540`).
In good boots that wait is the time between GDM starting and
`SIGRTMIN+21`: 1.4-4.2 s, 3.5-3.7 s in most boots
(`2026-12-06-gdm-start-to-plymouth-deactivated.txt`).
`plymouth quit` waits on the same idle callback when a deactivate is pending
(`main.c:1476`), which is why `plymouth-quit.service` timed out too.

**Verified: plymouthd was not spinning and not stuck in the kernel.** In
`e1ea8df0`, the 16-minute stuck boot, sysstat's 21:00 sample (covering
20:50-21:00) shows 0.45 % CPU time (user and system) over 24 CPUs, where one
process in a busy loop alone would be about 4.2 %; no single CPU passed
4.4 %. Its one-minute load average was 0.18 and no task was blocked, while a
task stuck in uninterruptible sleep keeps the load average near 1. No stuck boot logs a hung task, though
`CONFIG_DETECT_HUNG_TASK=y` at 120 s and `e1ea8df0` ran 16 minutes, and none
logs an amdgpu or DRM error. This rules out upstream's infinite loop on an
incomplete terminal escape sequence (fixed in commit `45655f1`, present in
`libply-splash-core/ply-keyboard.c:317` of the installed version) for that
boot, and a DRM call hung in the kernel. plymouthd was asleep in its event
loop, waiting for an idle signal that never came. One case is not excluded:
an indefinite interruptible sleep in a system call, which neither the log nor
sysstat can tell from an idle event loop.

**Verified by reading, not yet seen happening: how the installed plymouth
loses the idle signal on this machine.** A view freed while its throbber or
end animation is still running takes its pull with it. `view_free`
(`plugin.c:291`) frees both through `ply_throbber_free` and
`ply_animation_free` (`libply-splash-graphics/ply-throbber.c:123`,
`ply-animation.c:114`), which stop them without pulling their stop triggers
(`ply_throbber_stop_now`, `ply-throbber.c:329`). The plugin's trigger then
waits forever for a pull that cannot come. A change event on `card1` whose
connectors changed frees every display of that card and makes them again
(`on_drm_udev_add_or_change`, `ply-device-manager.c:545-549`, and
`free_displays_for_renderer`, `:126-150`); `card1` is the only DRM card here,
and the laptop panel and `DP-2` are both on it. Once plymouthd handles the
deactivate it stops reading udev events (`ply_device_manager_pause`,
`ply-device-manager.c:1432`), so the change must arrive while an end
sequence that started earlier is still running. Boot progress starts one at
90 % (`on_boot_progress`, `plugin.c:2098`).

A second defect exists but needs a second display device, which this machine
does not have during boot: an end animation that has played once ignores the
next start, because `on_timeout` pulls its trigger without setting
`is_stopped` (`ply-animation.c:185-190`) and `ply_animation_start` returns at
once when `is_stopped` is false (`ply-animation.c:311`). It would hang a
deactivate if a display on another card were added after the animation had
played on an existing view. The only other candidate is simpledrm, which
plymouthd ignores until its device timeout (8 s, `main.c:2552-2553`), and
amdgpu was up at 5.7-6.2 s in all three stuck boots.

Whether a monitor or connector change happened at that moment in the stuck
boots is not known. `card1-DP-2` is connected today, so an external monitor
is in use on this machine. The journal timing does not separate stuck boots
from good ones: GDM started 0.25-0.83 s after amdgpu initialised in the stuck
boots, and between 1.0 s before and 4.1 s after it in the good ones. The good
boots whose wait was shorter than 3 s are those where GDM started 2.4 s or
more after amdgpu, or 0.8 s or more before it. That fits boot progress having
started the end sequence before the deactivate in those boots, which the
lost pull needs, but without a debug log it is an inference, not an
observation.

**Verified: no Better OS unit or file takes part.** Better OS ships no file in
plymouth, GDM, DRM or initramfs paths (`dpkg-query -L` of every installed
`better-*` package). Its only udev rule is `90-better-touchpad-scroll.rules`,
for touchpads. `better-hardware-restore` wrote the charge limit and exited
by 5.9 s, and the scroll service reported factor 1 and went idle by 6.1 s, so
it grabbed no device and made no input clone; both ran the same way in the
good boots. `better-greeter-watch` was not installed for the 2026-11-16 stuck
boots, and in `7e17ec82` it only waited until it restarted GDM at 37.5 s,
30 s after the hang began. No Better OS process takes part in the
GDM-plymouthd exchange.

**Settling which path it is.** Add `plymouth.debug` to the kernel command
line; plymouthd then writes `/var/log/plymouth-debug.log`. On the next stuck
boot, the lines between "boot progressed to end" or "starting end animation"
and "deactivation requested" show whether a pixel display was removed and
made again while the end sequence ran. A second clue after any stuck boot:
`/var/lib/plymouth/boot-duration` is rewritten when plymouthd handles
`plymouth quit` (`main.c:1453-1457`), so a modification time inside the stuck
boot shows its event loop was still running.

**Recommended fix: a boot-up splash without an end animation.** With
`UseEndAnimation=false`, `start_end_animation` stops the throbbers at once and
pulls the trigger itself (`plugin.c:1496-1512`), so `deactivate` waits for
nothing, and neither defect can hold it. It probably also brings the login
screen a few seconds sooner, since good boots spend 3.5-3.7 s in that wait;
that is inferred, not measured. The cost is cosmetic: the logo animation
stops instead of playing its outro. Two ways, both needing root. Run
`update-initramfs -u -k all` after either, because `/boot` holds initrds for
both 7.0.0-43 and 7.0.0-44 and `-u` alone rebuilds only the newest:

- Keep Zorin's look: copy `zorin-logo.plymouth` to
  `/usr/share/plymouth/themes/zorin-logo-noend/zorin-logo-noend.plymouth`
  with `Name=Zorin Logo (no end animation)` and `[boot-up]
  UseEndAnimation=false`, keeping `ImageDir=/usr/share/plymouth/themes/zorin-logo`.
  Then `update-alternatives --install
  /usr/share/plymouth/themes/default.plymouth default.plymouth <that file>
  210 --slave /usr/share/plymouth/themes/default.grub default.plymouth.grub
  /usr/share/plymouth/themes/zorin-logo/zorin-logo.grub`; at priority 210
  it outranks `zorin-logo` (200) while the alternative stays automatic. The
  initramfs hook copies the theme's `ImageDir` as well
  (`/usr/share/initramfs-tools/hooks/plymouth:27-32`, `:88`). A Zorin update
  of its theme does not reach the copy. To undo: `update-alternatives
  --remove default.plymouth <that file>`, delete the directory, and rebuild
  the initrds; `--set` back to `zorin-logo` instead would leave the
  alternative in manual mode with the copy still registered.
- No new file: the installed `bgrt` theme already sets
  `UseEndAnimation=false` (`/usr/share/plymouth/themes/bgrt/bgrt.plymouth:61`).
  `update-alternatives --set default.plymouth
  /usr/share/plymouth/themes/bgrt/bgrt.plymouth`. It shows the firmware logo
  with Ubuntu's spinner instead of Zorin's animation. To undo:
  `update-alternatives --auto default.plymouth` and rebuild the initrds.

Removing `splash` from the kernel command line would also avoid the wait,
since the text plugins have no idle step and plymouthd goes idle after 10 ms
(`libply-splash-core/ply-boot-splash.c:796-802`), at the cost of a text boot;
it is not recommended over the theme change.
Proving the fix by absence is slow: 3 of 34 recorded boots stuck, so even 30
clean boots leave about a 6 % chance it was luck. A debug log from one more
stuck boot first would name the path, at the cost of waiting for it.

**Upstream.** Both plymouth defects are still present in upstream `main`
(commit `56aff91`, 2026-12-04): `view_free` and `ply-animation.c`'s
`on_timeout` and `ply_animation_start` are unchanged since 24.004.60. They belong upstream at
`gitlab.freedesktop.org/plymouth/plymouth` and in Ubuntu's plymouth package,
and GDM's untimed `plymouth deactivate` in GNOME's GDM. Filing them is
outward posting and the owner's decision.

**Better OS.** No change is needed at the cause. The watch stays as the owner
decided. Ticket 267's login supervisor must still bound every plymouth call it
makes, since this hang would hold it the same way.

- 2026-12-06, owner: 「好，換掉」 to switching to a boot splash without an end
  animation. Chosen: keep Zorin's look with the `zorin-logo-noend` copy
  (`[boot-up] UseEndAnimation=false`, `ImageDir` still `zorin-logo`),
  registered as the `default.plymouth` alternative at priority 210 with the
  `zorin-logo.grub` slave, and the initrds rebuilt for every installed kernel
  (`update-initramfs -u -k all`). The owner runs the commands; no agent runs
  them. Not yet confirmed on the machine.
- 2026-12-06, owner: 「算了」 to reporting upstream. Nothing is filed. The
  plymouth defect is already plymouth/plymouth#346 with a fix proposed in
  !524; GDM's untimed `plymouth deactivate` has no upstream report, and
  `zorin-logo` is the only installed theme with `UseEndAnimation=true`
  (Ubuntu's `bgrt` and `spinner` set it false). Drafts for a #346 comment, a
  GDM issue and a Zorin report were written outside the repository; ask
  again only if the owner brings it up.
