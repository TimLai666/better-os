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

- GDM debug logging was turned on by the owner on 2026-11-16
  (`/etc/gdm3/custom.conf`, `[debug] Enable=true`). On the next stuck boot,
  read what GDM was waiting for (seat0 `CanGraphical`, the DRM device, logind)
  and fix at the cause; if a Better OS unit is involved, fix it there.
- Ask the owner whether Ctrl+Alt+F3 reaches a text login when stuck.
- Turn GDM debug logging back off once the cause is known.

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
