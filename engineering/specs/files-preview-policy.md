# Better Files preview and search policy

The decisions ticket 35 had to make about `files-preview` and `files-search`,
and the limits of each. Issue #6 leaves all of these open or asks for an
explicit policy rather than a silent choice.

## Preview: what the security boundary actually is

Issue #6 requires untrusted file parsers to be treated as a security boundary. A
preview pane reads a file that arrived from somewhere else — a USB stick, a
download, an email attachment — and hands it to a decoder. Four things enforce
the boundary, and it is worth being exact about what each one does and does not
buy.

| Mechanism | What it prevents | What it does not |
| --- | --- | --- |
| `PreviewLimits::max_source_bytes` (64 MiB) applied by the engine before any provider is called | A parser ever seeing a file larger than policy allows | Anything about a small malicious file |
| `image::Limits` — `max_image_width`, `max_image_height`, `max_alloc` — handed to the reader before `decode` | A header claiming enormous dimensions turning into an enormous allocation | A decoder bug that is not an allocation bug |
| Dimensions read from the header first, in a separate pass | Allocating at all for an image the policy would refuse | A file whose header lies about a body that then overruns |
| `catch_unwind` around every provider call | A panicking decoder taking the file manager down; the preview degrades to metadata instead | Memory corruption, which is not a panic |

**This is a boundary, not a sandbox.** A real sandbox means the decode running
in a separate process with a restricted seccomp profile and no filesystem
access, so that a memory-safety bug in a decoder cannot become anything at all.
That is a design with a process-spawn cost per preview and an IPC protocol, and
it is the right shape once there are more formats than image and text. It is
recorded here as the follow-up, not implemented.

Which decoders are compiled in, and which pictures are decoded by another
program, is the next section's.

## Preview: pictures (ticket 331)

The preview pane shows a picture as a picture: the picture first, scaled to
the pane, and the file's information under it. Before ticket 331 the pane
decoded the picture and then drew only its format and dimensions, so every
photo, JPEG and PNG included, showed information alone.

**One list of what a picture is.** `files_preview::picture::KINDS` names
every kind of picture Better Files knows, with its extensions, its MIME
types, and how it is decoded. The preview pane (`ImageProvider`), the large
preview window (`viewer::view_kind`), and the thumbnail worker all ask
`picture::kind_of`; none keeps a list of its own, and a test fails when one
does. A file is a picture by its extension first and by the type the listing
resolved second; an `image/*` type that is in no row is a picture this build
cannot show, and the pane says so.

| Kind | Extensions | Decoded by |
| --- | --- | --- |
| PNG, JPEG, GIF, BMP, WebP, TIFF, ICO | the usual ones | `image`, in process |
| SVG | `svg` | `resvg`, in process |
| HEIF/HEIC, AVIF, camera RAW (DNG, NEF, CR2, CR3, ARW, ORF, RW2, RAF, PEF, SRW) | the usual ones | the installed thumbnailer for the type, out of process |

`image` is compiled with `default-features = false` and seven decoders: PNG,
JPEG, GIF, BMP, WebP, TIFF and ICO. All of them were already compiled into
every Better OS window, because GPUI turns the same features on; naming them
here adds no package and no code to a shipped binary. EXR, HDR, QOI, PNM, TGA
and DDS stay off in this crate: they are not photographs. `resvg` 0.46 is the
SVG renderer GPUI already links (MIT or Apache-2.0); it is given no font
database and no access to files beside the SVG, so an SVG draws its shapes
and nothing it would fetch.

**Drawings are drawn in a child process.** usvg and resvg take a
language with references, filters, masks and patterns, and three reviews
found three ways a drawing could take Better Files down from inside it:
an SVGZ usvg unpacked whole (a 474 KB file took 491 MB), ten thousand
nested groups in 40 KB that overflow the parser's stack and abort the
program (the grid's thumbnail worker met it on opening the folder), and
drawing work no estimate caught (stroke widths, masks, patterns and
`feImage` took 9 to 36 seconds). So a drawing is drawn by Better Files' own
program started in a hidden mode (`--better-files-draw-svg`, handled first
thing in `main` of both programs; `files_preview::svg::helper_main`): the
drawing's text goes in on its standard input, and the pixels come back on
its standard output in a fixed frame (a mark, a version, the width, height
and the drawing's own size, then exactly width × height × 4 bytes),
which is refused unless it is exactly that and no larger than asked. The
child runs:

- in the bubblewrap sandbox below with the seccomp filter, seeing `/usr`,
  its own program read-only and an empty `/tmp`, and nothing of the
  person's files; where bubblewrap cannot make a sandbox, as a plain child
  that installs the same seccomp filter itself (`no_new_privs` first);
- with a 1 GiB address space, 5 seconds of CPU time, no file it may write
  (`RLIMIT_FSIZE` 0; the answer goes through a pipe), no core dump, and 8
  seconds of wall clock, after which its process group is killed.
- with only its standard input, output and error: every other descriptor
  Better Files holds (a lock, another window's pipe) is closed at its exec
  (`close_range` with close-on-exec, one by one on an older kernel), and in
  the sandbox only the seccomp filter's descriptor reaches bubblewrap;
- and, whichever of the two, confined by itself before it reads a byte of
  the drawing (`files_preview::confine`): `no_new_privs`; Landlock with every
  filesystem right handled and no rule, so it can open no file at all, not
  even `/proc/self` (with Landlock ABI 4 or later no TCP bind or connect,
  with ABI 6 or later no abstract socket or signal outside it); and a seccomp
  allow-list of `read`, `write`, `writev`, `close`, `mmap`, `munmap`,
  `mremap`, `mprotect`, `brk`, `madvise`, `futex`, `getrandom`,
  `clock_gettime`, `sched_yield`, the signal-return and signal-mask calls,
  `sigaltstack`, `gettid`, `getpid`, `exit` and `exit_group`, every other
  call answering `EPERM` (drawing a file with gradients, filters, a mask, a
  clip, a pattern, markers, text and an embedded image used `brk`, `mmap`,
  `munmap`, `read`, `write`, `getrandom` and `exit_group`, measured with
  `strace` on 2026-12-06; the rest is the allocator's and a panic's). It
  cannot open a file, make a socket, run a program, start a process or
  thread, or signal anyone. Where it cannot install the allow-list it draws
  nothing. Where the kernel has no Landlock, the allow-list (no `open` in it)
  still keeps it from every file; the report it makes says Landlock is
  missing. Without bubblewrap it also dies with the thread that started it
  (`PR_SET_PDEATHSIG`).

What each way of running buys. In the sandbox the helper starts with no
view of the person's files, no network but its own loopback, and the
thumbnailer filter, before its own confinement is even applied. As a plain
child (every stock Ubuntu 24.04 desktop, see below) it starts as the person,
able to read what they can, until its first instructions confine it: what
runs before then is Rust's start-up and the argument check, which read
nothing of the drawing. The drawing itself is parsed and drawn only after
the allow-list and Landlock are in place in both ways. What remains: a bug
in the kernel reachable through the allowed calls, and, as a plain child,
memory it shares with no one but may use up to its 1 GiB.

Each drawing starts the helper once. Over a folder of 1,000 small icons that
cost 5.3 ms each as a plain child and 11.8 ms each in the sandbox (the
files-preview test helper in a release build, 2026-12-06,
`measure_thousand_icons`; Better Files' own program also loads its larger
set of libraries, not measured), so a first visit to such a folder fills its
thumbnails in 5 to 12 seconds on the thumbnail worker, never on the window's
thread, and they come from the cache after that. A helper kept for a batch
would save most of it; it is not built.

A crash, a limit or a time-out there costs that one preview, which says
"Opening this picture took too long or was stopped" and is tried again
next time: no fail marker is written for it, only for a drawing that was
read and could not be drawn. Before the child, two cheap gates here: the
file is read no further than the source limit (64 MiB) and an SVGZ (gzip,
`1f 8b`) is unpacked no further than 8 MiB of text (`MAX_SVG_TEXT`, the
same for a plain SVG), refused past it ("Too large to preview once
unpacked"); and the element nesting, counted from the characters without
parsing (comments, CDATA, declarations and quoted `>` skipped), may be at
most 256 levels (usvg refuses about 3,000; real drawings stay under a
hundred). In the child, before usvg builds anything, the nesting the parser
actually built (entities expanded: an internal entity can hold nesting the
raw text does not show) may be at most the same 256 levels, and the
elements the drawing stands for with every `<use>` replaced by what it
names are counted by a walk that remembers each element's count, in either order of
definition and use, refusing a `<use>` that leads back to itself and
anything past 100,000 elements. There is no estimate of drawing work: the
CPU limit and the wall clock are the bound. The drawing's text is not
trusted to name anything outside itself: no file beside it, no embedded
raster handed to another decoder.

The large preview window draws SVG from the same child, never through
GPUI's own loader, which would parse it in the window's process without
any of this. It hands GPUI only a raster picture whose size is within the
source limit, stored upright, with no more pixels than the limit, and, for
an animated GIF or WebP, whose frames at full size (counted from the
file's block and chunk headers) fit what one decode may allocate, because
GPUI decodes and keeps every frame; anything else it shows from the
bounded decoder, the first frame of an animation included.

HEIF/HEIC, AVIF and camera RAW are not linked. HEIC is HEVC, which is
patent-encumbered and whose decoders are C libraries (libde265); AVIF's
decoders are C (dav1d, libaom); RAW needs a raw developer (LibRaw). The
project's language rule forbids adding C code, and the copyleft review has
no entry for any of them. Instead the pane runs the thumbnailer the system
installed for the type (the `.thumbnailer` files GNOME and the grid's
thumbnails use: `heif-thumbnailer` from libheif for HEIF and AVIF,
`xapp-raw-thumbnailer` for RAW on Zorin). Its PNG is decoded with the same
limits as any other file. Where no thumbnailer for the type is installed,
the pane says "Preview is not available for this kind of picture" above the
information. Such a picture's own dimensions are not known (the thumbnailer
writes a smaller picture) and the pane shows none rather than the
thumbnail's.

**Which thumbnailers are trusted.** A `.thumbnailer` file names a program to
run on every file of its types, so only these are read: in
`<dir>/thumbnailers` of each system data directory (`XDG_DATA_DIRS`, first
directory first), a folder and a file that are regular (not links), owned by
root, and writable by nobody else; and only when the programs its `TryExec`
and `Exec` name are found in `/usr/bin` or `/bin`, where the sandbox looks
(`TryExec` by `app_catalog_core::try_exec_found`, the rule every desktop
entry follows). That leaves out `~/.local/share/thumbnailers` and a user's
Flatpak exports, which GNOME reads (`gnome-desktop-thumbnail.c`, the user
data dir first): a thumbnailer the person or a program running as them could
write is not one Better Files will run on a file from a USB stick. Each
field code (`%u %i %o %s %%`) is replaced in one pass from the left, so a
`%s` inside a file's name stays part of the name.

**How a thumbnailer runs.** Only inside bubblewrap (`/usr/bin/bwrap`;
`better-files` depends on `bubblewrap`), as gnome-desktop runs them
(`gnome-desktop-thumbnail-script.c`, `add_bwrap` and `setup_seccomp`):
`/usr` read-only with the host's `/bin`, `/lib`, `/lib64` and `/sbin` links,
`/etc/ld.so.cache`, the fontconfig cache and `/etc/alternatives` read-only,
and nothing else of the host; every namespace unshared, so no network but
its own loopback; its own `/proc` and a minimal `/dev`; a cleared
environment; the input bound read-only under a fixed name keeping its
extension; one private, empty folder (0700, a name nobody can guess) bound
at `/tmp` as the only writable place; gnome-desktop's seccomp filter (no
keyrings, mounts, new user namespaces, `ptrace`, `perf_event_open`,
`TIOCSTI`, `personality`; sockets only local, IP and netlink); and beyond
gnome-desktop a new session, a 4 GiB address-space limit per process (a
thumbnailer that starts several is bounded by its ten seconds and by its
process namespace dying with it, not by a total), no file over 64 MiB
(`RLIMIT_FSIZE`), and ten seconds, after which its process group is killed
and the sandbox's process namespace dies with it. It is also ended when the selection moves on. Only a regular
file it wrote is read back. Without bubblewrap, or where bubblewrap cannot
make a sandbox, nothing is run and the pane says the helper program's
sandbox cannot start. The grid's thumbnails of videos, PDFs and other types
run the same way.

**Where bubblewrap cannot make the sandbox, and the launcher.** On a stock
Ubuntu 24.04 desktop bubblewrap run directly cannot, for Better Files: the
`apparmor` package sets `kernel.apparmor_restrict_unprivileged_userns = 1`
(`/usr/lib/sysctl.d/10-apparmor.conf:14`) and confines a user namespace made
by a program without its own profile with `unprivileged_userns`, which
denies every capability (`/etc/apparmor.d/unprivileged_userns:8`); Ubuntu's
`apparmor` (noble, `debian/apparmor.install`) ships profiles for `nautilus`
and `loupe` that allow `userns` (`profiles/apparmor.d/nautilus:7-8`) but
none for `/usr/bin/bwrap`, and `bubblewrap` ships only a sysctl file for old
Debian kernels. So bubblewrap fails at its first privileged step inside the
namespace: the loopback (`bubblewrap.c:3048` in 0.9.0, "Failed
RTM_NEWADDR", which is how CI run 47623879404 failed), and without
`--unshare-net` the mount right after it (`bubblewrap.c:3080`).
gnome-desktop's own arguments fail the same way; GNOME's thumbnails work
there only because they run inside Nautilus or Loupe, whose profiles allow
user namespaces. Zorin OS 18 lifts the restriction
(`/etc/sysctl.d/20-apparmor-zorin.conf`, from `zorin-os-default-settings`,
sets 0), so bubblewrap works there directly. Ubuntu 22.04's AppArmor (3.0)
does not restrict user namespaces at all.

The owner decided (2026-12-06, ADR 0049) that Better Files gets the same
permission, contained: a launcher, `/usr/libexec/better-files/sandbox`, that
accepts only Better Files' three sandboxes (probe, thumbnailer, helper) and
no descriptor or filter from its caller, builds their bubblewrap arguments
with the same code (`files_sandbox::args`), makes gnome-desktop's filter
itself, and runs `/usr/bin/bwrap`, built statically, and an AppArmor profile, `better-files-sandbox`,
naming that path alone, `flags=(unconfined)` with `userns`, as Ubuntu's
Nautilus and Loupe profiles are. The package's postinst installs the profile
into `/etc/apparmor.d` and loads it only where the machine's AppArmor reads
it (not on 22.04), and removal unloads and deletes it. What it grants, who
can use it and what remains is
`engineering/specs/files-sandbox-launcher-security.md`.

Better Files tries the launcher where it is installed, then bubblewrap
directly, with a probe that makes the same sandbox a real run does and
gives up after five seconds. Where neither works (the profile not loaded,
AppArmor absent, the launcher or bubblewrap failing), nothing is run, the
picture's place says the helper program's sandbox cannot start, and Better
Files neither fails nor waits; the drawing helper runs as a limited child
confined by itself.

The boundary that remains: the thumbnailer runs as the person, with the
kernel's whole system-call surface but the calls above, and can read
everything under `/usr`; a kernel bug reachable from an unprivileged user
namespace is not stopped by any of this. It cannot read the person's files,
write anywhere but its private folder, reach the network, or outlive its
ten seconds. A program installed in `/usr` by a package is trusted to be
that package's program; a thumbnailer from elsewhere is not run.

**What the pane draws.** The picture is decoded on the preview worker at the
size the pane will draw it in device pixels (the pane's width times the
display's scale, rounded up to a multiple of 256 and at most 2048, so a
resize redecodes only when it crosses a step), and never larger than the
picture itself. It is drawn as large as fits the pane's width, and no taller
than four thirds of that width, keeping its aspect, and never larger than
its own size in logical pixels: a 64 × 64 icon stays 64 × 64. An SVG has no
size of its own worth keeping and fills the box. A large photo is decoded at
full size within the decoder's allocation limit (`max_decode_bytes`, 256 MiB,
which a 50-megapixel JPEG fits), shrunk at once, and only the shrunk copy is
kept. The EXIF orientation is applied after shrinking, and the dimensions the
pane shows are the picture's as it is seen (a portrait photo is 3000 × 4000,
not 4000 × 3000). An animated GIF shows its first frame in the pane; the large
preview window animates it. The thumbnails in the grid follow the same
decoding, orientation included.

**While it is not ready.** A box as wide as the picture will be and three
quarters as tall, with "Preparing preview", stands where the picture goes from
the moment the selection lands on a picture. The picture's own shape is not
known until the worker has read it (the window's thread reads nothing), so
the information under the box moves once when a picture of another shape
arrives. A
picture that cannot be shown keeps that place for one line that says why
("This file could not be read as its type", "Too large to preview",
"Preview is not available for this kind of picture"), and the information is
still under it. The pane is never empty.

**A file that does not answer.** The read happens on the preview worker,
never on the window's thread. A preview that has not finished after five
seconds says "Still reading this file…"; after twenty seconds the pane stops
waiting and says "The file did not answer within 20 seconds", with the
information. A worker held in a read that does not return (a remote folder
whose server went away) is left to finish on its own, and the next request
starts a new worker, at most four of them at once, so one stuck file never
stops the next picture from showing. The large preview window reads its
files on the same kind of worker: a step to the next file cancels the one
being read (a running converter or thumbnailer is ended), one worker at a
time.

## Preview: degrade, never blank

Every refusal produces a `Preview::Metadata` carrying a `DegradeReason` with a
stable key. There is no path that returns nothing, and no path that shows an
empty pane. The reasons are distinct because they need different words:

- **`NoProvider`** — nothing in this build renders the type.
- **`TooLarge`** — carries the limit, so the pane can state it rather than
  saying "too large" and leaving the user guessing.
- **`Binary`** — a text provider found a NUL byte in the first chunk.
- **`DecodeFailed`** — the parser ran and refused. A `.png` that is not a PNG
  lands here rather than being misread.
- **`ParserFaulted`** — the parser panicked and the boundary caught it.
- **`Unreadable`** — the file could not be opened at all.
- **`UnsupportedPicture`** — a picture of a kind this build has no decoder
  for, or one that needs a thumbnailer the system does not have.
- **`TimedOut`** — the file did not answer within the deadline (a remote
  folder whose server went away).

## Preview: newest wins, and nothing else runs

One worker thread, one request at a time, newest request cancels the previous
one. Holding Down through a folder of photographs produces sixty requests and
the user wants the sixtieth; a queue would spend the thread on fifty-nine
previews nobody will see, and a pool would spend fifty-nine threads on them.

Every outcome carries the id it was asked under, and the pane discards anything
that is not the current id. Without that, a slow decode of the previous
selection would replace the preview of the current one.

## Preview: encoding detection is evidence, not statistics

A byte-order mark is evidence. UTF-8 that decodes is evidence. Everything else
that is not binary is shown as Latin-1 — the one single-byte mapping that never
fails and never invents a character — and the pane says which reading it is
showing. There is no statistical charset guesser, because a guesser that is
right nine times in ten silently corrupts the tenth file and gives the user no
way to tell.

A UTF-8 file cut mid-character by the bounded read stays UTF-8: the incomplete
trailing sequence is dropped rather than the file being declared Latin-1 on the
strength of a byte that was never a whole character.

## Preview: what a folder summary counts

The immediate children only, up to `max_folder_entries` (20,000), and it says
when the limit stopped it. A recursive size is a filesystem walk with no bound
in the direction that matters, and a truncated count reported as a total would
be a number that looks exact and is not.

## Preview: what has no preview

An application row and a trashed item both answer `None` from
`Entry::as_local_path`, so both reach the pane as "there is no file behind this
item". For an application that is correct and final: the location exists
precisely so that no `.desktop` file is presented as the application.

For a trashed item it is a gap. The stored path is a real file and previewing
before restoring is exactly what a person wants from the Trash, but
`files-core` deliberately does not expose a trashed entry's stored path as the
entry's path. Closing the gap means a typed accessor for it, which is a
`files-core` change and a follow-up.

## Search: what "current location" means, and what it does not

`CurrentDirectoryProvider` is fed the entries the pane already holds. Searching
where you already are therefore costs no I/O at all — it is a scan over a list
in memory. The consequences are worth stating:

- A search only sees what has been listed. On a directory that is still
  streaming, results keep arriving as entries do.
- Subdirectories are not searched. `SearchScope::Recursive` is representable so
  the UI can offer the choice; no provider claims it yet.
- `SearchScope::Indexed` is representable for the same reason. The indexed
  engine is Issue #6's deferred decision and needs an ADR.

## Search: the hidden rule is the search's own

Issue #6 requires hidden files to follow an explicit *search* setting rather
than inheriting the view's. That is why `DirectoryModel::iter_all` exists: a
search that could only see the visible projection could not implement the
setting at all. Searching for a dotfile finds it with the setting on, without
the view changing.

## Search: incremental, in slices the caller sizes

A run is advanced 4,096 entries per frame. On a 100,000-entry directory that is
tens of microseconds of work per frame, spread over about a second, with every
intermediate result already in final order — `CurrentDirectoryRun` inserts each
hit at its sorted position rather than sorting a partial list that is about to
change. Typing restarts the run and does nothing else, so a keystroke costs an
allocation.

## Search: ordering is decided, not emergent

Match kind dominates: exact, then prefix, then substring, then fuzzy
subsequence. Ties break on shorter name, then natural name order. A search whose
order changes between two identical runs is a search you cannot use twice, so
there is no scoring heuristic with a tunable weight anywhere in it.

## Search: what is not wired

Keyboard movement through search results uses the model's visible list, so a hit
the view is currently hiding — a dotfile found with the search setting on while
the view is off — has no place in the keyboard cursor. It can be clicked and
opened; it cannot be arrowed to. Fixing that means the selection working over
the result list rather than the model's, which is a content-area change rather
than a search one.
