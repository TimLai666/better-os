# ADR 0049: Better Files' sandbox launcher gets an AppArmor profile allowing user namespaces

## Status

Accepted by the owner on 2026-12-06 (ticket 331, PR 46): 「要啊，但是有问题也必须关起来」
("yes, and whatever goes wrong must stay contained"). The thumbnailer
sandbox and the drawing helper it serves are
`engineering/specs/files-preview-policy.md`'s; the security review of the
launcher and the profile is `engineering/specs/files-sandbox-launcher-security.md`.

## Context

Better Files runs every installed thumbnailer (HEIF, AVIF and camera RAW in
the preview pane; videos, PDFs and the rest in the grid) only inside a
bubblewrap sandbox, and the SVG drawing helper inside it where it can be
made. bubblewrap makes the sandbox with an unprivileged user namespace.

Where that comes from, on the owner's question:

- Ubuntu 24.04's `apparmor` package sets
  `kernel.apparmor_restrict_unprivileged_userns = 1` in
  `/usr/lib/sysctl.d/10-apparmor.conf` (line 14), and ships
  `/etc/apparmor.d/unprivileged_userns`, the profile a user namespace made by
  a program without a profile of its own is confined by: `audit deny
  capability` (line 8), so bubblewrap's first privileged step inside the
  namespace fails (the loopback, `bubblewrap.c:3048` in 0.9.0, then the
  mount at `:3080`).
- Ubuntu ships no profile for `/usr/bin/bwrap`. It ships profiles that allow
  `userns` for named programs, among them Nautilus and Loupe
  (`profiles/apparmor.d/nautilus` and `loupe` in noble's `apparmor`, each
  `flags=(unconfined)` with `userns,`); GNOME's own thumbnails work there
  because they run inside those programs.
- Zorin OS 18 lifts the restriction: `/etc/sysctl.d/20-apparmor-zorin.conf`
  from `zorin-os-default-settings` sets it to 0, which is why the sandbox
  works on the owner's machine.
- CI's runner is a stock Ubuntu 24.04: run 47623879404 failed with
  `bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted`.
- Ubuntu 22.04's `apparmor` (3.0) has neither the sysctl file nor the
  `unprivileged_userns` profile, and its parser knows no `userns` rule or ABI
  4.0: user namespaces are not restricted there.

Without a profile, on every stock Ubuntu 24.04 desktop Better Files can show
no HEIF, AVIF or RAW picture and no thumbnail of a video or a PDF, and says
the sandbox cannot start.

## Decision

1. A launcher, `/usr/libexec/better-files/sandbox` (crate `files-sandbox`,
   binary `better-files-sandbox`, libc only), in the `better-files`
   package, built statically (no interpreter, no shared library, so no
   `LD_PRELOAD` of its caller's loads into it; `verify-deb.sh` checks). It
   refuses to run with any descriptor beyond the standard three, takes
   exactly one of three requests (`probe`, `thumbnailer`, `helper`), checks
   every part (absolute paths of a regular input file, a private output
   folder of the caller's own, a regular helper program, nothing unknown or
   repeated), builds bubblewrap's arguments with the same code Better Files
   uses (`files_sandbox::args`), makes gnome-desktop's seccomp filter itself
   in a memory file of its own, and runs `/usr/bin/bwrap` with them and an
   empty environment. It takes no bubblewrap option and no filter from its
   caller and runs nothing outside bubblewrap. (Its first version took the
   filter's descriptor from the caller, so any program could hand it an
   allow-all filter and keep full capabilities inside under the profile's
   label; the security review of 2026-12-06 found it, and the filter is now
   the launcher's alone.)
2. An AppArmor profile, `better-files-sandbox`, attached to that path alone,
   modelled on Ubuntu's Nautilus and Loupe profiles: `flags=(unconfined)`
   with `userns,`, and an `include if exists <local/better-files-sandbox>`
   as theirs have. `/usr/bin/better-files` gets no profile and no new right.
3. The package ships the profile under `/usr/lib/better-os/apparmor/`; its
   postinst copies it into `/etc/apparmor.d/` and loads it
   (`apparmor_parser -r -T -W`, when `aa-enabled`), the way dh_apparmor's
   snippet does, but only where the machine's AppArmor reads it
   (`apparmor_parser -Q -K`): on 22.04 nothing is installed, so nothing at
   boot can fail on it. Its prerm unloads it on removal (`-R`), and its
   postrm deletes the file and its cache, leaving nothing.
4. Fail closed everywhere. Better Files tries the launcher where it is
   installed, then bubblewrap directly; where neither makes the sandbox
   (the profile not loaded, AppArmor absent, the launcher or bubblewrap
   failing, the probe failing), no thumbnailer runs at all and the pane says
   why. The drawing helper falls back to running as a limited child,
   confined by itself (Landlock and its seccomp allow-list), which is its
   floor whatever happens to the sandbox.

## Consequences

- On stock Ubuntu 24.04 the sandbox works for Better Files, as GNOME's does
  for Nautilus: CI loads the profile on its stock runner and sees the
  launcher make the sandbox where bubblewrap alone cannot, and the same
  launcher outside the profile's path fail.
- A person, or any program running as them, can run the launcher. What it
  makes is only the sandbox above, with gnome-desktop's seccomp filter
  inside (the launcher's own), which refuses a further user namespace; CI
  checks that `unshare -r` fails inside it under the loaded profile. The
  remaining risk is the one Ubuntu accepts for Nautilus and Loupe: the
  kernel's user-namespace code, bubblewrap's own setup with capabilities,
  and a program running as the person attaching to the launcher with ptrace
  (Yama lets a parent trace its child) to run its own code under the label.
  The security review lists it.
- A change to the launcher's accepted requests, the arguments it builds, the
  profile's rules or the scripts that load it updates the security review
  in the same commit; widening the profile needs a new ADR.
