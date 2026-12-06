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
| `probe` | an open filter descriptor | the sandbox around `/usr/bin/true` |
| `thumbnailer` | the descriptor, an absolute regular input file, an absolute private output folder of the caller's own (0700, not a link), the thumbnailer's words | the thumbnailer in the sandbox, the input read-only, the folder at `/tmp` |
| `helper` | the descriptor, an absolute regular program, its words | the program in the sandbox, read-only at `/helper`, with an empty `/tmp` |

The arguments are built by `files_sandbox::args`, the code Better Files
itself uses, and `/usr/bin/bwrap` is run by its absolute path with an empty
environment. Nothing of the caller's reaches bubblewrap as an option; an
unknown or repeated argument, a relative path, a folder others can enter, or
a closed or standard descriptor is refused with exit 64 and nothing runs
(`crates/files-sandbox/tests/launcher.rs`).

Every sandbox it makes is the one `engineering/specs/files-preview-policy.md`
describes: `/usr` and the host's library links read-only, every namespace
unshared, its own `/proc` and `/dev`, a new session, a cleared environment,
and gnome-desktop's seccomp filter, which refuses `unshare`, `setns`,
`mount`, `clone` with a new user namespace, `ptrace`, keyrings and
`perf_event_open` inside it.

## Who can use it

Anyone who can run a program as the person, as with bubblewrap where user
namespaces are not restricted. The launcher gives such a program the
sandboxes above and nothing else: no namespace it can configure, no mount it
chooses, no bubblewrap option. That is narrower than what Ubuntu's Nautilus
and Loupe profiles, or any distribution without the restriction, allow.

## What remains

- bubblewrap's own code runs with full capabilities inside its user
  namespace while it sets the sandbox up, fed the launcher's checked paths.
  A bug there is reachable by anyone who can run the launcher, as it is on
  every system without the restriction.
- The kernel's user-namespace and namespace-setup code is reachable from
  the launcher's label; the seccomp filter closes further namespaces only
  after bubblewrap has made its own. The restriction Ubuntu added exists to
  shrink exactly this surface, and the profile reopens it for this one
  program.
- What runs inside the sandbox shares the label: a thumbnailer that escaped
  bubblewrap's mount namespace would still be under the seccomp filter, but
  not under any AppArmor confinement.
- The profile is loaded at install and at boot. A machine where AppArmor is
  off ignores it; a machine whose AppArmor cannot read it never gets it
  (22.04), and there user namespaces are not restricted.

## Fail closed

If the profile is not loaded, AppArmor is absent, the launcher refuses or
fails, bubblewrap fails, or the probe fails: no thumbnailer runs at all, and
the pane says the sandbox cannot start; the drawing helper runs as a limited
child confined by itself (Landlock, its seccomp allow-list, its limits).
Nothing is ever run unsandboxed because the sandbox failed.

## How it is checked

- `crates/files-sandbox/tests/launcher.rs`: every request reads back as
  itself; sixteen malformed requests are refused; the launcher makes the
  probe and a thumbnailer sandbox and refuses a request with exit 64.
- `crates/files-preview/tests/pictures.rs`: a failing launcher falls back to
  bubblewrap, and neither working runs nothing.
- `packaging/tests/apparmor-sandbox.test.sh`: the maintainer scripts install
  and load the profile, keep it on upgrade, unload and remove it with its
  cache on removal, reinstall it when a removal is undone, install nothing
  where AppArmor cannot read it or is absent, and do not load it with
  AppArmor off; the real parser reads the profile.
- CI, on a stock Ubuntu 24.04 runner with the restriction on: bubblewrap
  alone cannot make the sandbox, the launcher at its path with the profile
  loaded can, and the same launcher elsewhere cannot.
- Not checked: a package installed by dpkg on a stock 24.04 desktop with
  AppArmor running at boot (a container cannot load profiles), and 22.04
  (no runner image with its AppArmor at test time; the scripts' 22.04 path
  is the stand-in case above).
