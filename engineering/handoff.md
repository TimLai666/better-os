# Handoff

Unfinished work that has no ticket. Delete a section when its work is done, and the file when it is empty.

## Observations owed at a real desktop
- **Asked:** each of these was left by a released ticket as something only a person at a real Zorin or Ubuntu desktop can confirm; none was checked on screen.
- **Done and checked:** each behavior is covered by tests or by the host probe's output, not by watching it happen.
- **Tried and failed:** nothing; these were never attempted on a desktop.
- **Next:** on a real desktop, check each one and remove it from this list:
  - GNOME draws the six component icons in the applications grid after an install (ticket 43).
  - Pressing Escape closes Better Launcher (tickets 43, 61).
  - Better Manager's sidebar footer reads `Zorin OS 18 · Ubuntu 24.04 base` on a Zorin 18 machine, looked at rather than asserted from the host probe (ticket 45).
  - The Better Defaults row for a component that is already the XDG default (ticket 48).
  - A real machine installs Better Awake through Better Manager and keeps it (ticket 47).
  - The new icons in every window on the owner's own desktop, in both appearances: every screen of ticket 147 came from a headless GNOME Shell (ticket 147).
  - An object picture drawn large (Better Launcher's 64px preview, a 48px device banner) on a display scaled above 2x, where GPUI's fixed 2x raster may still look soft (ticket 147).
  - Better Git with a repository open (its rows, chips, and Push and Pull buttons) and Better Manager's pages other than Home, with the new icons (ticket 147).
- **Sources:** tickets 43, 45, 47, 48, 61 and 147.


## After release 0.2.17
- **Asked:** owner, 2026-11-22: a release before the Better OS session is built; 0.2.17 was published that day without ticket 310, which follows in 0.2.18.
- **Done and checked:** v0.2.17 is public with 82 assets; the 40 packages downloaded back are byte-identical to the build's, and the manifests carry their checksums.
- **Next:**
  - Ticket 310 (pull request 38) merges when its real-server test has passed six CI runs in a row; then cut 0.2.18 by `engineering/specs/release-packaging.md`.
  - After 0.2.17 is installed on the owner's machine, these confirmations are the owner's to give, and each ticket stays open until then: 131 (a hand on the touchpad), 134 (the Default apps page on Zorin), 136 (the keyboard's colour on the real keyboard), 170 (the battery line at the limit), 129 ("Show in folder" opening Better Files), 295 (the tray item on the owner's panel), 101 (the USB-C fault recovered when it next occurs; the ticket's notes name the journal lines).
  - Pull requests 37 (ticket 203) and 39 (ticket 267) were held as drafts until this release; they can merge now, each after a last look at its newest head.
- **Sources:** tickets 101, 129, 131, 134, 136, 170, 203, 267, 295, 310.

## Open work on 2026-12-06 (stopped at the usage limit)

- PR 48 (`better-boot-splash`, ticket 325, ADR 0048, owner chose the Steps
  design): review fixes pushed; must merge main again (PR 46 landed) and pass
  CI; it depends on PR 49 for the initramfs-in-the-daemon-sandbox risk. ADR
  0048 still awaits the owner's acceptance.
- PR 49 (`daemon-sees-kernel-modules`, ADR 0050, owner: 「好，讓它看得到」):
  modules dir now visible and read-only; open question for the owner: the
  cryptroot initramfs hook may need `DeviceAllow=` for `/dev/mapper/control`
  and block devices under `DevicePolicy=closed` (worker was investigating).
- Branch `remote-tests-not-timing` (worker just started): ticket 310's
  remote_tests race wall time under load; make them use a test clock or wait
  on events.
- Ticket 139: owner will install the Better OS splash instead of the manual
  zorin-logo-noend switch; update the ticket's closing condition when PR 48
  merges.
