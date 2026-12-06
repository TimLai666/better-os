# Better Files' sandbox launcher and its AppArmor profile: security review

The review ADR 0049 requires for the one widening of privilege ticket 331
adds: the launcher `/usr/libexec/better-files/sandbox` and the AppArmor
profile `better-files-sandbox` that lets it make a user namespace where
Ubuntu restricts them. A change to the launcher's requests, the arguments it
builds, the profile, or the maintainer scripts that load it updates this
review in the same commit.

## What is granted, exactly

The profile, as shipped (`packaging/apparmor/better-files-sandbox`):

```
abi <abi/4.0>,
include <tunables/global>
profile better-files-sandbox /usr/libexec/better-files/sandbox flags=(unconfined) {
  userns,
  include if exists <local/better-files-sandbox>
}
```

- It attaches to one path, the launcher. `/usr/bin/better-files`,
  `better-files-preview` and the drawing helper are not named and gain
  nothing from it.
- `flags=(unconfined)`: the launcher is otherwise as unconfined as it was
  without a profile, which is what Ubuntu's own Nautilus and Loupe profiles
  give those programs. The one thing added is `userns`: a user namespace it
  makes keeps its capabilities instead of being confined by
  `unprivileged_userns`.
- What the launcher runs (`/usr/bin/bwrap`, and inside the sandbox the
  thumbnailer or the helper) runs under the same label.
- `verify-deb.sh` fails a package whose profile names another path or holds
  any rule besides `userns`.

## What the launcher will do

Only one of three requests (`files_sandbox::launcher::parse`):

| Request | Inputs, each checked | What it runs |
| --- | --- | --- |
| `probe` | nothing | the sandbox around `/usr/bin/true` |
| `thumbnailer` | an absolute regular input file, an absolute private output folder of the caller's own (0700, not a link), the thumbnailer's words | the thumbnailer in the sandbox, the input read-only, the folder at `/tmp` |
| `helper` | an absolute regular program, its words | the program in the sandbox, read-only at `/helper`, with an empty `/tmp` |

What is enforced, and by whom:

- **By the launcher**, before anything runs: no descriptor beyond the
  standard three may be open (it lists `/proc/self/fd` and refuses with exit
  64 otherwise), so no filter, folder or socket of its caller's reaches
  bubblewrap or the sandbox; the request must be one of the three, with no
  unknown or repeated option and no bubblewrap option at all; the paths must
  be what they claim. It then makes **gnome-desktop's seccomp filter
  itself** (`files_sandbox::seccomp::seccomp_program`), writes it to a
  memory file of its own (`memfd_create`), and passes that descriptor to
  bubblewrap: no caller can choose the filter. (The first version took the
  filter's descriptor from its caller; with an 8-byte allow-all filter a
  caller kept full capabilities inside, and `ip link add … type dummy`
  succeeded under the profile, where gnome-desktop's filter answers EPERM.
  That request format is gone.)
- **By bubblewrap**, with the launcher's arguments from `files_sandbox::args`
  and an empty environment: `/usr` and the host's library links read-only,
  every namespace unshared, its own `/proc` and `/dev`, a new session, a
  cleared environment, and the filter above loaded before the program runs.
- **By the filter**, inside: `unshare`, `setns`, `mount`, `clone` with a new
  user namespace, `ptrace`, keyrings, `perf_event_open`, `TIOCSTI` and
  `personality` refused, sockets only local, IP and netlink. CI checks under
  the loaded profile that `unshare -r` inside fails.
- **By the build**: the launcher is statically linked (`-C
  target-feature=+crt-static`, `build-deb.sh`), so it has no interpreter and
  no shared library and no `LD_PRELOAD` or `LD_LIBRARY_PATH` of its caller's
  can load code into it; `verify-deb.sh` fails a package whose launcher has
  an `INTERP` header or a `NEEDED` entry.
- **Not by the launcher**: what the drawing helper does inside. The helper
  confines itself with a stricter allow-list, Landlock and `no_new_privs`
  (`files_preview::confine`) before it reads a byte; the launcher's filter is
  the floor under it.

## Who can use it

Anyone who can run a program as the person, as with bubblewrap where user
namespaces are not restricted, and as with Nautilus and Loupe, whose
profiles Ubuntu ships. The launcher gives such a program the sandboxes above
and nothing else: no namespace it configures, no mount it chooses, no
bubblewrap option, no filter of its own.

## What remains

The same residual risk Ubuntu accepts for Nautilus and Loupe, not less:

- A program running as the person can attach to the launcher with
  `ptrace` (Ubuntu's Yama setting lets a process trace its own children) and
  run code of its own under the `better-files-sandbox` label, with
  `userns`; static linking closes `LD_PRELOAD`, not this. Ubuntu accepts the
  same route into `nautilus` and `loupe`.
- bubblewrap's own code runs with full capabilities inside its user
  namespace while it sets the sandbox up, fed the launcher's checked paths.
- The kernel's user-namespace and namespace-setup code is reachable from
  the label; the filter closes further namespaces only after bubblewrap has
  made its own. Ubuntu's restriction exists to shrink this surface, and the
  profile reopens it for this one program.
- What runs inside the sandbox shares the label: a thumbnailer that escaped
  bubblewrap's mount namespace would still be under the filter, but not under
  any AppArmor confinement.
- The profile is loaded at install and at boot. AppArmor off ignores it; an
  AppArmor that cannot read it (22.04) never gets it, and there user
  namespaces are not restricted; a profile the administrator put in
  `/etc/apparmor.d/disable/` is installed and not loaded, as dh_apparmor
  does.

## Fail closed

If the profile is not loaded, AppArmor is absent, the launcher refuses or
fails, bubblewrap fails, or the probe fails: no thumbnailer runs at all, and
the pane says the sandbox cannot start; the drawing helper runs as a limited
child confined by itself (Landlock, its seccomp allow-list, its limits).
Nothing is ever run unsandboxed because the sandbox failed.

## How it is checked

- `crates/files-sandbox/tests/launcher.rs`: every request reads back as
  itself; fifteen malformed requests are refused, a filter option among
  them; a caller handing it an open descriptor (an allow-all filter) is
  refused with exit 64; the launcher makes the probe and a thumbnailer
  sandbox; `unshare -r` inside its sandbox fails.
- `crates/files-preview/tests/pictures.rs`: a failing launcher falls back to
  bubblewrap, and neither working runs nothing.
- `packaging/tests/apparmor-sandbox.test.sh`: the maintainer scripts install
  and load the profile, keep it on upgrade, unload and remove it with its
  cache on removal, reinstall it when a removal is undone, install nothing
  where AppArmor cannot read it or is absent, unload and remove it when a
  later AppArmor no longer reads it, do not load it when the administrator
  disabled it or AppArmor is off; the real parser reads the profile.
- `verify-deb.sh`: the profile names the launcher alone and grants nothing
  but `userns`; the launcher is static; the scripts handle the profile.
- CI, on a stock Ubuntu 24.04 runner with the restriction on and the profile
  loaded: bubblewrap alone cannot make the sandbox; the static launcher at
  its path can, and the same launcher elsewhere cannot; `helper --program
  /usr/bin/unshare -- -r true` fails; a descriptor or a filter option from
  the caller is refused.
- Not checked: a package installed by dpkg on a stock 24.04 desktop with
  AppArmor running at boot (a container cannot load profiles), the ptrace
  route above (accepted, as for Nautilus and Loupe), and 22.04 (no runner
  image with its AppArmor at test time; the scripts' 22.04 path is the
  stand-in case above).
