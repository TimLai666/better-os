# Ticket 324 — The grid's thumbnails are never looked up on the window's thread

**Spec:** `engineering/specs/files-preview-policy.md` ("A file that does not
answer"); the remote-folder rules of ticket 310
**Blocked by:** none

## Why

Found in the review of ticket 331 (PR 46). Drawing the icon grid asks for each
visible file's thumbnail while it paints: `crates/files-gui/src/views.rs`
(the grid's row closure, `app.thumbnails.for_file(...)`, around line 871)
calls `Thumbnails::for_file` (`views.rs:157-178`), which on a file it has not
seen calls `ThumbnailCache::lookup` (`crates/files-preview/src/thumbnails.rs`
`lookup`, around lines 101-126). That does `fs::metadata` on the file
(line 102), opens and parses up to two cached PNGs (`is_current`, line 113),
and lists `fail/` (line 118), all on the window's thread, once per file the
first time it is drawn.

On a local disk that is fast. On a remote folder (SFTP, SMB, a GVfs or FUSE
mount) whose server stopped answering, `fs::metadata` on the file blocks in
the kernel, and the whole window freezes while it paints, which ticket 310's
rule forbids: no blocking read on the window's thread, a deadline for every
read of a remote file.

## What to build

- The lookup moves to the thumbnail worker: the first `for_file` for a file
  records it as asked and queues it, and answers "none yet"; the worker does
  the `metadata`, the cache lookup, and the make, and its answer arrives on a
  later frame. The window's thread only reads the in-memory map.
- Files on a remote or FUSE mount (ticket 310's one rule for "is this a
  remote location") are looked up with a deadline, like the preview pane's
  reads, and a worker held in a read that never returns does not stop the
  thumbnails of local files (the preview's `NewestWins` replaces a stuck
  worker; the thumbnail worker needs the same, or several workers per mount).
- A test with a stand-in file system that never answers (a FUSE stand-in or
  a reader fake behind the lookup) shows a frame is drawn while it hangs.

## Done when

- No `fs::` call or file open is reachable from the grid's paint path
  (a test that fails when `Thumbnails::for_file` touches the file system).
- The hanging-mount test passes, and the grid of a local folder still shows
  its thumbnails.
