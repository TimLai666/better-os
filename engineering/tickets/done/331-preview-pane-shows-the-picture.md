# Ticket 331 — Better Files' preview pane shows the picture

**Spec:** `engineering/specs/files-preview-policy.md`, "Preview: pictures"
**Blocked by:** none

## Why

Owner, on release 0.2.17 (2026-11-22): in Better Files the preview pane
should show what a photo looks like, and it shows only the file's
information. The photos are plain JPEG and PNG files (owner, same day).

## Root cause

The pane never drew a picture. `files-preview`'s `ImageProvider` decoded the
selected JPEG or PNG on the preview worker and handed back its pixels
(`ImagePreview::rgba`), and the pane's `Preview::Image` branch
(`crates/files-gui/src/panels.rs:701-710` at `v0.2.17`) printed only
"JPEG · Dimensions W × H" from it. The pixels were dropped. This has been so
since the pane was first connected (`3081e8e8`); no format, limit, layout or
timing was involved, and every picture of every kind showed information
alone.

Beside it, three lists of "what is a picture" disagreed: the pane's provider
claimed `bmp gif jpeg jpg png` (`image_provider.rs:35`), the large preview
window `png jpg jpeg gif bmp webp svg ico` (`viewer.rs:82`), the grid's
thumbnails four MIME types (`views.rs:129`). No EXIF orientation was read
anywhere, so a phone photo would have been shown on its side even once drawn,
and the grid's thumbnails were.

## What to build

- The pane draws the picture at its top, the information under it: scaled to
  the pane keeping its aspect, no taller than 4/3 of its width, never larger
  than its own size (an SVG fills), decoded at the pane's width in device
  pixels (sharp at scale 2), upright by its EXIF orientation.
- One list (`files_preview::picture::KINDS`) used by the pane, the large
  preview window and the thumbnails: PNG, JPEG, GIF, BMP, WebP, TIFF, ICO
  in process with `image`, SVG with `resvg`, HEIF/HEIC, AVIF and camera RAW
  through the thumbnailer the system installed for the type, out of process.
- While a picture is read, its place holds a box with "Preparing preview";
  a picture that cannot be shown says why there; a file that does not answer
  says "Still reading this file…" after 5 s and gives up in words after 20 s;
  a worker held in a read that never returns is replaced (at most four).
- Changing the selection quickly cancels the superseded decode (and ends a
  running thumbnailer); an animated GIF shows its first frame in the pane and
  animates in the window.
- Tests on the GPUI-free model for each kind and each failure, and for the
  one-list rule. Screenshots of each state, light and dark, English and
  zh-TW, at scale 1 and 2.

## Done when

- A JPEG or PNG selected by click, by the arrow keys, and with the pane opened
  before or after the selection shows its picture above its information
  (`a_selected_jpeg_or_png_is_drawn_in_the_pane_not_only_described`,
  `the_pane_opened_after_selecting_and_arrowed_through_shows_the_last_picture`).
- `crates/files-preview/tests/pictures.rs` passes: every kind, orientation, a
  12-megapixel photo, a 2880 × 1800 screenshot, the failures, the stuck read,
  and the one-list tests.
- The screenshots are in `better-os-evidence/preview-pane/`.

## Owner decisions this leaves

- Whether `better-files` should `Recommends:` the thumbnailers that decode
  HEIF/AVIF (`heif-thumbnailer`) and RAW (`xapp-raw-thumbnailer` on Zorin,
  or another), or leave them to the distribution as now. Without one the pane
  says "Preview is not available for this kind of picture".
- Whether HEIC should ever be decoded in process (HEVC is patent-encumbered
  and its decoders are C; the language rule and the copyleft review would
  both need a decision). The out-of-process thumbnailer is what ships.

## Notes

- Before: every picture showed its information only (the `v0.2.17` pane
  dropped the decoded pixels). HEIC, AVIF, RAW, TIFF and WebP were not even
  decoded by the pane's provider; SVG and ICO only by the large window.
- After, in a sandbox on a private sway with fixture pictures
  (`better-os-evidence/preview-pane/`, scale 1 and 2, light and dark,
  English and zh-TW): a 12-megapixel phone JPEG stored on its side is shown
  upright (3024 × 4032), a 2880 × 1800 PNG screenshot, WebP, TIFF, BMP, ICO,
  SVG, an animated GIF's first frame, a real AVIF written with the system's
  libheif and decoded by the installed `heif-thumbnailer`, the waiting box,
  and a broken HEIC saying it could not be read. A truncated JPEG shows the
  part that decoded, as the decoder gives it.
- Not seen on a desktop: a real HEVC `.heic` and a real camera RAW (no
  encoder or sample on this machine; the path is tested with a stand-in
  thumbnailer, and the AVIF went through the real `heif-thumbnailer`), a
  real remote folder whose server went away (tested with a provider that
  never answers and one that sleeps past the stuck threshold), and the
  "not available" box without an installed thumbnailer (asserted by test).
- Review of PR 46 (2026-12-06), fixed in the same branch: an SVGZ is unpacked
  here within 8 MiB and an SVG's expanded element count and drawing work are
  bounded before it is built or drawn (worst case allowed under two seconds,
  measured); the large window draws SVG and anything over the pixel limit
  through the bounded decoder too; installed thumbnailers run only in
  bubblewrap (gnome-desktop's binds and seccomp filter, a 4 GiB address-space
  limit, the process group killed on time-out) and only from root-owned
  thumbnailer files whose programs are in `/usr/bin` or `/bin`, and
  `better-files` depends on `bubblewrap`; the large window reads files on one
  newest-wins worker that cancels the file before; field codes are filled in
  one pass; a picture nothing here can decode gets no fail marker; the
  decoder's allocation limit is applied (it was not, with `into_decoder`) and
  has its own words. The grid's thumbnail lookup on the window's thread is
  ticket 324.
- Second review of PR 46 (2026-12-06): drawings are drawn in a child
  process (Better Files' own program in a hidden mode, in the sandbox with
  the seccomp filter where bubblewrap works, with its own filter, CPU,
  memory, file and wall-clock limits everywhere), pixels back in a
  length-checked frame; the `<use>` count is a remembering walk in either
  order with loops refused; nesting is gated from the raw text; the drawing
  work estimate is gone (the limits bound it); the large window hands GPUI
  no animation whose frames would not fit one decode's budget and checks the
  source size first; thumbnailers get a file-size limit, non-UTF-8 paths,
  and no program outside `/usr`; a time-out or a stopped helper is retried,
  never marked failed. On stock Ubuntu 24.04 the thumbnailer sandbox cannot
  start (AppArmor's user-namespace restriction); the pane says so, and a
  profile for Better Files is the owner's decision.
- Third review and the owner's decision (2026-12-06): the drawing helper
  confines itself (no_new_privs, Landlock with no rule, a seccomp allow-list
  measured with strace) and inherits only the standard descriptors; nesting
  hidden in entities is refused from the parsed tree; helper I/O failures
  and malformed answers are retried, not marked failed. On the owner's
  decision (ADR 0049) every sandbox is made through the launcher
  `/usr/libexec/better-files/sandbox`, whose AppArmor profile lets it make a
  user namespace on stock Ubuntu 24.04; the package installs, loads, unloads
  and removes the profile, only where AppArmor reads it. Not seen: the
  package installed on a stock 24.04 desktop and the profile loaded there
  at boot; CI loads the profile on its stock runner and checks the launcher
  makes the sandbox where bubblewrap alone cannot.
