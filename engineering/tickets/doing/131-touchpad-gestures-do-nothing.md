# Ticket 131 — Touchpad gestures do nothing on the owner's machine

**Blocked by:** none

## Why

The owner reported on 2026-11-16 that none of the touchpad gestures work,
after installing 0.2.16 (better-touchpad, better-shell-adapter and
better-manager-daemon 0.2.16).

## What was seen (read only, 2026-11-16)

- `touchpad-adapter@betteros.org` is in `org.gnome.shell enabled-extensions`;
  `disable-user-extensions` is false.
- `better-touchpad-gestures.service` is enabled and active.
- Its log before 0.2.16, every start: "safe mode is on and the adapter could
  not be reached: the adapter extension is not on the session bus".
- Its log on 2026-11-16 20:11: "gestures verified: PartiallySupported" and
  "built-in gestures: Suppressed" — GNOME's own swipe gestures are switched
  off, and no gesture of ours has been logged as recognized or performed.
- The person had not logged out since installing, so the shell may still run
  the previous extension code.

## What to build

- Find the real cause on the owner's machine (read-only probes, with the
  owner's consent for anything that changes state): whether the shell loaded
  the new extension, whether events reach the adapter and the service,
  whether safe mode is still on, which profile is in force, and whether the
  recognizer receives frames.
- Fix it at its source. Whatever the cause, GNOME's built-in gestures must
  never be suppressed while ours are not working: if the pipeline cannot
  perform gestures, it gives GNOME's back and the Touchpad page says why.
- Add the missing logging so the next failure is diagnosable from the journal.

## Done when

- The owner's four-finger and three-finger gestures work, or GNOME's own
  work and the page explains what is missing.
- Tests for the "never suppress while not working" rule.

## Notes

### What was found (read only, owner's machine, 2026-11-21)

- Every package is 0.2.16 and the person has logged in again several times
  since. The installed `touchpad-adapter@betteros.org` is the repository's,
  it is active, and it owns `org.betteros.TouchpadAdapter1`.
- `better-touchpad-gestures.service` was dead on 5 of 7 logins since
  2026-11-16: it starts about 30 s into the session, the adapter is not on the
  bus yet, it logged "the GNOME Shell adapter extension is not on the session
  bus" and exited 0, and `Restart=on-failure` never started it again.
  `systemctl --user show` reads `ActiveState=inactive Result=success
  ExecMainCode=1 ExecMainStatus=0`, which Better Manager's health rule read as
  "finished on purpose", and the Touchpad page said "connected" because it only
  looked at the adapter's name. So nothing listened for gestures.
- On the two logins that won the race the service suppressed GNOME's own
  swipe trackers for nothing. GNOME Shell 46.0's `swipeTracker.js` (read from
  `/usr/lib/gnome-shell/libshell-14.so`'s gresource) has
  `const GESTURE_FINGER_COUNT = 3;` and ignores any other count, while
  `GNOME_46_GESTURES` said three *and* four. `gestures.json` still carries
  `conflicts` on the four four-finger swipes from that model.
- The extension built the pinch signal as `(uuddt)` with six values; GJS
  dropped the device node, so every pinch read as coming from an unknown
  device.
- SIGTERM killed the service without giving GNOME its gestures back, and the
  extension kept the suppression after the service was gone.
- `shell-adapter@betteros.org` (package `better-shell-adapter`) is installed
  and not in `enabled-extensions`. It is a companion of `better-manager`, and
  both the install steps and the startup pass read only the component's own
  dpkg file list, which has no extension. On this machine `better-manager`
  also moved to 0.2.16 by an external upgrade (`host.externally_upgraded`
  in the state record), so only the startup pass could have turned it on.

### What is fixed (branch of this ticket)

- The service waits for the adapter, starts when it appears, and when it
  goes away drops the pipeline and waits again. It never exits on purpose:
  with safe mode on, nothing configured, or the integration turned off by
  itself it stays resident and idle, owning its name. SIGTERM and SIGINT give
  GNOME its gestures back and then end the process by that signal
  (`ExecMainCode=2`, read as stopped). Better Manager no longer counts an
  exited unit as healthy; the startup pass and Check again start it.
- It watches `gestures.json` and the safe mode marker and takes every change
  at once: a gesture turned off in a window stops, a new one works, GNOME's
  gestures are taken or given back for what now collides. A watch that cannot
  be made (the person's inotify instances used up) costs no gesture: the
  service keeps working, says so in the journal and in its `Status()`, and
  tries again every minute; the Touchpad page then says changes reach it only
  once the watch is back. A deleted and re-created settings directory is
  watched again.
- Both windows follow the file too, keeping an edit in progress. The service
  and the windows write only their own changes onto the file as it is now,
  through one merge (`touchpad_gestures::merge`) under one `flock` on
  `gestures.lock` (`GestureStore::save_changes`), so neither writes a stale
  copy over the other: a window edit after the automatic disable keeps the
  switch off. Every save re-annotates conflicts, so an edit onto or off three
  fingers shows its collision at once.
- It owns `org.betteros.TouchpadGestures1`. The extension takes a suppression
  only from that name's owner, accepted only when its process runs
  `/usr/bin/better-touchpad-gestured`, and restores GNOME's trackers the
  moment the name loses its owner (ADR 0035, proposed, which applies ADR
  0018's relay rule). The service's match rule names the adapter as sender,
  so the bus never delivers another process's gesture signal; an owner check
  stays behind it.
- On attach the service adopts what the adapter reports, so the suppression
  the 0.2.16 pair left behind is lifted after the upgrade without a logout.
- GNOME's gestures are suppressed only for a gesture that collides under the
  corrected model, is on, and verified, and only after a gesture has arrived
  from the adapter. The window never suppresses. With the Mac-style preset
  nothing collides, so GNOME's three-finger gestures stay. A restore writes
  `enabled = true`, never a captured value.
- The pinch signal is `(uuddts)`; a test checks every emitted signal against
  the XML.
- One function corrects stale conflict annotations, used by the window and
  the service.
- The Touchpad page and the `touchpad.gesture_bridge` check tell apart
  listening, safe mode, nothing switched on, the service not running (with
  "Check again" as the way to start it), and the adapter missing. Every check
  detail in the Diagnostics table is shown in Traditional Chinese when the
  window is.
- The journal has one line per gesture begun and ended, per action and its
  outcome, per suppress and restore with the reason, while waiting for the
  adapter, for each configuration change, and at exit with whether GNOME has
  its gestures.
- A companion package's extension is turned on with its component, by the
  startup pass, Verify, Install, Update, Restore and AddCompanions. GNOME's
  switch that turns off all extensions is a warning, never a failed check,
  for every component (`engineering/specs/security-and-rollback.md`).

### What stays a limit: GNOME does not let go reliably

GNOME Shell 46's `workspaceAnimation.js` turns its three-finger workspace
tracker back on after every animated workspace switch and when the overview
hides, and the overview's workspace strip (`workspacesView.js`) and the
application grid (`appDisplay.js`) have three-finger trackers the adapter
never turns off. A Better OS gesture on three fingers in a direction GNOME
uses can therefore fire beside GNOME's. Holding the trackers off against
GNOME's own writes would be a decision in GJS, which no ADR grants. ADR 0035
records it, the Touchpad page warns when such a gesture is on, and the
Mac-style preset (four fingers) is not affected.

### What is left: one observation with a hand on the touchpad

Nobody has made a gesture against the fixed build, and the thresholds
(`swipe_travel`, `EventScale::swipe_pad_pixels` = 1000, activation 0.6) have
never been tuned against a hand. The owner also has to accept or reject ADR
0035 (proposed).

**Question for the owner.** Better Manager now counts an exited unit as not
running and starts it again at its next start and on Check again, which is
AGENTS.md's rule (only disabling or removing a component keeps its units
off). The Awake tray's and the Monitor tray's **Quit** exit 0, so a quit tray
now comes back the next time Better Manager starts. Should Quit instead turn
the component's tray off in Better Manager, only hide the icon, or be renamed
(for example "Hide until next sign-in")? The trays are unchanged until this
is decided. Once the fixed build is installed:

1. Log out and back in, so GNOME Shell loads the new extension. Open Better
   Manager once (its startup pass turns `shell-adapter@betteros.org` on;
   that extension then loads at the next login).
2. `systemctl --user status better-touchpad-gestures.service` reads
   `active (running)`.
3. Run `journalctl --user -b -f -u better-touchpad-gestures.service`. Expect
   "gestures are configured", "waiting for the GNOME Shell adapter extension
   …", then "the GNOME Shell adapter appeared after N s of waiting" (or "… is
   on the session bus"), then "gestures verified: PartiallySupported".
4. Swipe up with four fingers. Expect "the first gesture arrived from the
   adapter", "gesture began: swipe with 4 fingers on /dev/input/eventN, the
   global profile", "gesture ended: …", and
   "performed overview.show for overview (the global profile): done".
   - No "gesture began" line: no event reaches the service (the extension or
     Clutter side).
   - "began" and "ended" with no "performed" line: the recognizer did not
     accept the swipe, and the thresholds above are what to tune.
5. Four fingers left and right switch workspaces; thumb and three fingers
   pinching in opens Better Launcher; three fingers still do GNOME's own
   overview and workspace switching, and no "built-in gestures suppressed"
   line appears.
6. Turn gestures off in Better Manager's Touchpad page: the journal says "the
   gesture configuration changed" and "no gesture is switched on", and a
   four-finger swipe does nothing. Turn them on again: it works at once.
7. `systemctl --user restart better-touchpad-gestures.service` logs
   "exit: stopped by signal 15; GNOME has its own gestures" and starts again.

The ticket stays in `doing/` until that observation is made.

### 2026-11-22: the first observation with a hand, on 0.2.17 (read only)

The owner reported "our touchpad gestures still cannot be used". What the
machine showed (`journalctl --user -u better-touchpad-gestures.service`,
`busctl --user list`, and `busctl --user monitor` on the adapter's signals
for three minutes while the owner swiped; nothing was written or called):

- **The event path works against a hand.** At 13:36:39 "the first gesture
  arrived from the adapter", then four-finger swipes on `/dev/input/event4`
  performed `workspace.next` and `workspace.previous` ("done"). Mutter names
  the built-in pad's own node as each swipe's source.
- **The restart at 13:38:27 was a logout, not a service restart.** The same
  second the journal has "Shutting down GNOME Shell" and systemd stopping
  `gnome-session-wayland@zorin.target` and every Better OS user unit; the
  service started with the next login at 13:38:35, waited 0.4 s for the
  extension, and gestures arrived again from 13:45:10 (and twelve more at
  13:47–13:48). So no gesture is lost after a restart. The quiet stretch
  after 13:38:35 was a stretch with no swipe. At 14:03:14 the adapter left
  the bus and came back at 14:06:03 (the extension's `session-modes` is
  `user`, so GNOME disables it while the screen is locked); the service waited
  and attached again, as designed. A private-bus test now holds both cases:
  `gestures_arrive_after_the_service_restarts_and_after_the_adapter_returns`
  in `crates/touchpad-gesture-service/tests/pipeline.rs` (it passes on the
  code before this change too: it guards, it does not reproduce a defect).
  The headless GNOME Shell reproduction the run asked for was not made: a
  shell without a touchpad emits no gesture event, so it could not show
  gestures arriving, and the bus-side half is what the test covers.
- **Why a swipe did nothing: the extension sent accelerated motion.** Fifteen
  gestures read off the bus (dx, dy are the summed `SwipeGesture` deltas):

  | Fingers | Duration | dx | dy | Journal |
  |---|---|---|---|---|
  | 4 | 509 ms | −88.7 | 3.4 | nothing performed |
  | 4 | 455 ms | −138.8 | −2.3 | workspace.next |
  | 4 | 124–215 ms | ±161 to ±1038 (8 swipes) | up to 156 | each performed |
  | 4 | 406 ms | −708.4 | 100.2 | workspace.next |
  | 4 | 4341 ms | 108.4 | −44.4 | workspace.previous |
  | 3 | 153–786 ms | ≤ 15 | ≤ 8 | GNOME's (nothing of ours on 3) |

  These are libinput's units, not pixels (below). In 0.2.17 a whole swipe
  was 180 of them (0.18 × a pad of 1000) and committed at 0.6, so 108. The
  slow swipe of 89 reached 0.49 and was released short; the 4.3 s one
  reached 0.602 and only just passed. Quick swipes were 139 to 1038. The
  spread is pointer acceleration: `get_gesture_motion_delta()` is the
  accelerated figure, which libinput's touchpad acceleration shrinks for
  slow motion, so the same finger travel gives far less when it is slow and
  deliberate. GNOME 46's own `swipeTracker.js` (read from `libshell-14.so`'s
  gresource, line 144) reads `get_gesture_motion_delta_unaccelerated()`.
  The extension now sends the unaccelerated figure
  (`a_swipe_is_reported_unaccelerated_like_gnomes_own_tracker` fails on the
  old file). Which gestures the 13:37:32 and 13:45:10 failures were is not
  known; they were before the capture.
- **The unit and the scale (independent review of PR 43).** Unaccelerated
  gesture deltas are "normalized to represent those of a device with 1000dpi
  resolution" (libinput 1.25, `src/libinput.h` lines 2003-2004; Zorin 18 has
  libinput10 1.25.0), and a touchpad's are also multiplied by
  `0.9 × TP_MAGIC_SLOWDOWN` (0.2968) in `touchpad_constant_filter`
  (`src/filter-touchpad.c` lines 41 and 144-165), with the device's dpi set
  to its x resolution × 25.4 (`src/evdev-mt-touchpad.c` line 3762). Mutter
  46.2 copies them through (`src/backends/native/meta-seat-impl.c` lines
  2431-2432 and 2475-2476). So one millimetre of finger travel is
  1000 / 25.4 × 0.267 ≈ 10.5 units. Keeping a pad of 1000 would have made a
  whole swipe 180 units (≈ 17 mm), a commit 108 (≈ 10 mm) and arming 18
  (≈ 1.7 mm). The scale is now per axis and set against GNOME 46's:
  `swipeTracker.js` lines 15-16 make a whole swipe 400 units across and 300
  down, and `_getEndProgress` (lines 670-677) commits a slow one past half,
  200 and 150 units (≈ 19 and 14 mm). The review first set the slow commit
  there; the check against the owner's swipes below showed two slow swipes
  that worked on 0.2.17 would then fall short, so the slow commit is about
  half of GNOME's: 105 units across (≈ 10 mm) and the same fraction of
  GNOME's vertical, about 79 (≈ 7.5 mm) up or down
  (`ingest::SWIPE_COMMIT_UNITS_X`/`_Y`; `EventScale::default()` is 105 /
  0.108 ≈ 972 units to the pad across and ≈ 729 down), chosen so every swipe
  that worked on 0.2.17 still works. Arming is kept apart from the commit
  (`RecognizerScale::swipe_arm_progress_x`/`_y`, set from
  `SWIPE_ARM_UNITS_X`/`_Y`), at about 33 and 25 units against GNOME's 16 for
  deciding a direction, so the shorter commit does not let a wobble arm a
  direction (`a_slow_swipe_commits_at_about_half_of_gnomes_distance`). None
  of it has been measured against the owner's hand; the next release's
  journal is to confirm it.
- **Direction is the axis that moved most.** `advance` used to arm the first
  candidate in the preset's order past the arming point and never decide
  again, so a swipe left whose first units also went up armed the overview
  (first in the order) and could not commit. It now decides a swipe's axis
  first on raw units, `|dx| > |dy|` (45°), as GNOME's swipe tracker picks its
  orientation (`swipeTracker.js` lines 158-165), then arms the candidate the
  motion went furthest towards, ties going to the definition order
  (`a_diagonal_wobble_at_the_start_arms_the_axis_that_moved_most` fails on
  the old rule). The second review found the first version compared
  progress, whose vertical denominator is shorter, so anything steeper than
  37° went vertical (`a_start_at_forty_degrees_is_still_a_swipe_across`). A
  motion mostly towards a gesture that is cooling down arms nothing else on
  the way, and the thumb family is decided from every gesture for the
  count, cooling or not, so a thumb gesture that just fired keeps its touch
  (`a_cooling_thumb_gesture_does_not_hand_its_touch_to_the_four_finger_swipes`).
- **A quick flick commits on its speed, as GNOME's does.** GNOME 46
  (`swipeTracker.js`): `EVENT_HISTORY_THRESHOLD_MS = 150` (line 18) and
  `VELOCITY_THRESHOLD_TOUCHPAD = 0.6` (line 25); each update appends its
  motion along the swipe's axis (line 664), the history is trimmed to the
  150 ms before the end (lines 61-66, 720), the end itself appends nothing
  (lines 196-199), and the speed is the motion after the first kept entry
  over the time from the first to the last (`calculateVelocity`, lines
  74-88), signed. At 0.6 or more, `_getEndProgress` (lines 670-700) projects
  the motion: onwards commits whatever the length
  (`_findPointForProjection`, lines 619-628), back returns towards the
  start. `touchpad-gestures` takes two outcomes at release for an armed
  swipe: moving on at the commit speed commits whatever its progress;
  moving back at it cancels wherever it got to, a deliberate simplification
  stricter than GNOME, which projects the motion back (by about 0.2 of a
  swipe at the threshold) and takes the nearest snap point; slower is the
  value at release. It measures the speed from the contacts' centre over
  the frames in the 150 ms before the lift (at most 256 of them, so frames
  that share one time cannot grow the history), with the commit speed
  GNOME's 0.6 units per ms over `EventScale`'s pad (0.6 / 972 and 0.6 / 729
  of the pad per ms); a swipe's end, which carries no motion, is no longer
  sent as a frame, so the speed is measured to the last update as GNOME's
  is. Only swipes have the speed rule, as only GNOME's swipe tracker does.
  `launcher-platform`'s recognizer decides its gesture, a pinch, by the
  value at release as before, which is how `touchpad-gestures` decides a
  pinch, so the two agree (the first version of this review added a speed
  rule there too, with no arming distance and for a pinch; the second
  review took it out, and `a_quick_tiny_pinch_opens_nothing` holds it). One
  difference from GNOME, on purpose: when nothing is as recent as the
  window (the fingers stopped longer than 150 ms before lifting), GNOME's
  `splice(0, -1)` trims nothing and the old motion still counts; here it
  leaves no speed. Tests:
  `a_quick_short_flick_commits_by_speed_and_a_slow_one_does_not`,
  `a_quick_flick_back_cancels_even_past_the_threshold`,
  `a_quick_short_flick_commits_by_speed`, and
  `a_quick_flick_commits_by_speed_and_the_journal_says_so`, whose line ends
  "was released moving on at 4.2 times the commit speed: committed by
  speed". A slow partial gesture in Test gestures mode is now made at 100 ms
  a step, because a quick one that short commits.
- **The compositor's clock wraps.** `extension.js` lines 226 and 240 send
  `event.get_time()`, Clutter's 32-bit count of milliseconds, which wraps to
  zero after about 49.7 days of uptime. The recognizer drops a frame older
  than the one before it, so after the wrap it would have dropped every
  frame and gestures would have stopped, silently, on a long-running
  machine. `ingest::EventRecognizer` now carries the time across the wrap
  (a jump back of more than half the range is a wrap; a late event from
  before it keeps its own epoch and is dropped as reordered), so the
  extension and the wire are unchanged
  (`gestures_survive_the_compositor_clock_wrapping`).
- **Checked against the owner's swipes, as far as the data allows.** The
  per-event capture of 2026-11-22 did not survive a reboot of the scratch
  directory; only the totals in the table above did. They were accelerated.
  libinput 1.25's touchpad acceleration at speed setting 0 (the owner's
  `org.gnome.desktop.peripherals.touchpad speed` is 0.0) is a factor of
  `min(0.9, 0.1 v + 0.3)` below 7 mm/s, 0.9 up to 130 mm/s, and a curve to
  4.8 at 520 mm/s (`filter-touchpad.c`, `touchpad_accel_profile_linear`,
  lines 189-274), against 0.9 for the
  unaccelerated figure, so the two agree between 7 and 130 mm/s, and
  GNOME's 0.6 units per ms (about 57 mm/s) is inside that range: an
  accelerated speed at or above 0.6 is an unaccelerated one at or above 0.6.
  Taking each swipe at a constant speed (an assumption; the real release
  speed over the last 150 ms is not known), the eight quick ones (124-215
  ms) averaged 1.2 to 3.1 unaccelerated units per ms and about 160 to 500
  units, and the 406 ms one 1.6 units per ms and about 660: all commit, by
  distance or by speed. The two slow ones that worked on 0.2.17, the 455 ms
  one (about 139 units at 0.31 per ms, ≈ 13 mm) and the 4.3 s one (about
  150 units at 0.04 per ms, ≈ 15 mm), would have fallen short of GNOME's
  200-unit slow commit; under the 105-unit commit chosen for that reason
  (decision of 2026-12-06: nothing that worked on 0.2.17 may stop working)
  they commit, and the 89-unit one that did nothing (about 8 mm, 0.17 per
  ms) still does not. `the_owners_recorded_swipes_keep_working_as_far_as_the_estimates_go`
  replays these estimates at a constant speed and says in its doc that they
  are estimates from accelerated totals. The next release's journal is what
  confirms or refutes them.
- **The journal now says why.** "gesture ended" carries how far the gesture
  went, in unaccelerated units, and what the recognizer made of it: the
  gesture it armed, the progress at release, the threshold, the peak, and
  "completed", "released short", "reversed", "nothing armed" (with the
  nearest gesture and its progress), "no gesture is on for N fingers",
  "every gesture on for N contacts needs a thumb", "{gesture} had just
  fired: in its cooldown" (naming the gesture the touch went towards), "the
  fingers changed", "the compositor cancelled it", or that the recognizer
  did not finish the touch (an end dropped as out of order: the outcome is
  tied to its touch by number and never borrowed from the gesture before).
  Nothing else about the person is logged. A swipe shaped like the owner's
  slow one, replayed through the service under the new scale, reads:
  `moved 89 units left and 0 units down (unaccelerated); workspace-next
  reached 0.27 of the 0.60 it needed (peak 0.27): released short, nothing
  performed` (`a_swipe_that_does_nothing_says_how_far_it_went_and_why`).
- **The Touchpad page's raw English.** The page put `ActionSupport`'s
  `detail` (the adapter's English sentence) on screen in three places: a
  gesture row's reason, the preset preview's unsupported list, and a binding
  outcome's line (`crates/touchpad-views/src/gestures_model.rs`). All three
  now say `i18n::unsupported_words(reason)`, a sentence per reason key in
  English and zh-TW, with a generic sentence in the window's language for a
  key the table does not know. `tests/unsupported_sentences.rs` scans
  `touchpad-session`, `better-actions` and `touchpad-gestures` for every
  literal reason given to `ActionSupport::unsupported` or
  `InvocationOutcome::unsupported`, and asks the GNOME adapter about every
  action in the catalog, and fails on a reason with no sentence in both.

### What to read next (the release after 0.2.17)

Log out and in once after the update so GNOME loads the new extension, then
`journalctl --user -b -f -u better-touchpad-gestures.service` and swipe with
four fingers slowly and quickly, left, right and up. Each "gesture ended" line
now gives the unaccelerated travel. If a deliberate slow swipe still ends
"released short", the line gives the travel to set
`ingest::SWIPE_COMMIT_UNITS_X` (the vertical follows it) from: a little
under the travel of a comfortable slow swipe. Also check that the 455 ms-
and 4 s-like slow swipes really travel more than 105 units, which is what
the chosen commit rests on; if quick flicks end "released short", that is
the speed rule above (the line says the speed it was released at); if a swipe
ends "nothing armed" or names the
wrong gesture, the direction rule is what to look at.

2026-12-06, after a reboot, still 0.2.17: the service attached at login both
times (14:22:56 and 14:35:07, the adapter after 0.4–0.5 s), and neither
boot's journal has a single gesture line, so no swipe reached the service
while these were read, and a passive `busctl --user monitor` on the adapter's
signals from 14:37 to 14:49 saw no gesture signal at all.
The owner's report that gestures still do nothing cannot be tied to a
gesture until one is made against a build whose journal says why.

### 2026-11-21: what this fix is for under ADR 0038's option D

The owner chose a Better OS session on `cosmic-comp` beside GNOME. GNOME stays
installed and the default until that session meets the bar in
`engineering/specs/better-os-session.md`, so this fix is what the owner's
gestures run on until then, and it stays GNOME's afterwards for anyone on
GNOME. Nothing GNOME-only is added beyond it: finger-following transitions are
built in the session (tickets 223 and 224), not by driving GNOME Shell's
private transition methods. The service's code carries into the session,
where ticket 219 gives it a "released compositor" state and ticket 223 a
`cosmic-comp` backend.
