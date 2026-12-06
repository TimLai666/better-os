# Boot splash: direction

The owner's words on 2026-12-06, in order: make a Better OS boot splash;
make it good looking and animated; make it more designed; and, on the first
version (a glossy blue tile with white chevrons over a thin ring), "很丑哎，
你这个风格感觉很老气，很像几十年前的风格" — ugly and dated. What made it
dated: a light-to-dark glossy gradient on a rounded tile, an inner highlight
and a light sweep read as an app icon of the early 2010s, and a generic
spinner under a centred logo is what every distribution already ships.

What the splash is for: the few seconds between the firmware and the login
screen, and the last seconds of a shutdown. It has one job beyond saying
"working": to be the first thing that says Better OS. It is seen on a dark
screen, at a distance, often on a laptop panel at scale 1 or 2.

## Reference: how current systems boot

Described from memory on 2026-12-06, not re-checked against a running
system or a vendor document; no mark is copied.

- **macOS (Apple silicon):** one white Apple mark centred on black; under it,
  in the second half of boot, a thin rounded progress bar filling left to
  right. No other motion, no text. Its weight comes from the empty screen.
- **Windows 11:** the firmware's own logo (the PC maker's) stays where the
  firmware drew it, and a ring of small white dots circles below it, each
  accelerating through the bottom of the circle and slowing at the top. The
  operating system never draws its own logo; the motion is the identity.
- **Pixel / Android 14 and later:** the "G" assembles from coloured dots that
  bounce and settle into the letter; the boot animation is the brand mark
  being built. Flat colour, no gloss.
- **Nothing OS:** a dot-matrix lettering and a monochrome palette (white or
  black, one red accent); the boot shows the wordmark revealed in dots.
  Identity through a system (the dot grid) rather than a pictorial logo.
- **Fedora / GNOME 46:** plymouth's `bgrt` theme: the firmware's logo, a
  small spinner under it, and a small, flat Fedora wordmark at the bottom of
  the screen.
- **Pop!_OS / COSMIC:** a flat mark on a dark background; restraint.

What they share, and what Better OS's splash takes from them: a flat,
one-colour mark on near-black; a great deal of empty screen; motion that is
part of the mark (dots that orbit, a mark that assembles) or a single quiet
indicator, with easing that accelerates and settles; no bevel, gloss, glow,
drop shadow or light sweep.

## Limits that shape the design (verified in plymouth 24.004.60)

- One looping sequence (the throbber), 2 s, at most 30 frames a second
  (`ply-throbber.c:53-58`); no end animation in any mode (ticket 139).
- One still image (the watermark), drawn in every state; one background
  image scaled to the panel (`ScaleBackgroundImage`, `view_load`), over a
  vertical gradient of two colours.
- Images are drawn at scale 1 and interpolated at scale 2; text (messages,
  prompts, titles) is plymouth's own label, white, in the initramfs's font.
- A throbber frame is drawn over the background and the watermark, so it
  can only add light. Each frame here first covers the mark's box with the
  background colour and redraws the mark, which lets the animation dim,
  draw or move the mark itself. That needs the background under the mark to
  be one flat colour.

## The mark

The chevron tile is retired. Each direction proposes its own flat mark:

| Direction | Mark | Motion (the mark itself) | Background | Why it is current |
| --- | --- | --- | --- | --- |
| Trace | A monogram B drawn as one continuous line, square-cut ends, the lower bowl wider; white | The line draws itself from the foot of the stem around both bowls with a fast start that settles (quintic ease out, 1.1 s), holds 0.5 s, and fades back to a faint trace (0.4 s, ease in and out) | One flat near-black (#0a0a0b) | Monochrome, one line, no container: the mark is a drawing, not an icon. The motion is the mark being made, as Android's assembles; the rest is empty screen, as macOS's |
| **Steps** (chosen) | A staircase of two steps drawn in one white line, with a dot in the accent (#60cdff, DESIGN.md's dark accent) resting on the top tread: one step better | The dot fades in on the lowest tread, climbs two hops along eased arcs (0.5 s each), rests on top, and fades (each loop 2 s) | One flat cool near-black (#0b0e14) | A line and a dot, one accent, no container; the motion tells the idea of the name (better, a step at a time) instead of a generic spinner |
| **Pulse** | Five dots in a rising chevron, beside the wordmark in a horizontal lockup; white | A wave of light climbs from the outer dots to the apex (each dot swells and settles, 0.84 s) and rests | Black | A dot system rather than a pictorial logo, as Nothing's and Android's; the lockup reads as a product, the wave as "rising" |

The wordmark "Better OS" is drawn as strokes (`packaging/boot-splash/art/wordmark.svg`):
a monoline grotesk with square-cut ends, so no font ships with the splash
and no third-party licence is added.

## Choice

**Steps.** The owner chose it on 2026-12-06 (「Steps」) from the three
renders; this file had recommended Trace. Steps is now the package's
direction (`packaging/boot-splash/directions/DEFAULT`), and Trace and Pulse
were removed from the source; their renders stay in
`/home/tim/Developer/better-os-evidence/boot-splash/directions/`.

Polish after the choice: the treads are wide enough for the dot (the middle
one was narrower than it), the dot rests over the middle of each tread's
drawn top, each hop rises quickly and travels with a smooth start and stop
so the dot clears the riser's corner and lands rather than slides, the
wordmark is set 36 px under the staircase's foot and about as wide, and
the password field has no padlock beside it, so it stands on the same
centre line as the mark.

## Shared by all three

- **Password:** no card. A quiet outlined field (white at 6%
  fill, 28% edge, 6 px corners) on the background, white dots for what is
  typed, the prompt under it in plymouth's label. The accent bar and the
  light field of the first version are gone.
- **Updates, upgrades, resets:** the mark and wordmark stay; the title and
  "Do not turn off your computer" under them in plymouth's label; a 240 by 3
  bar, white (Trace, Pulse) or the accent (Steps) on a dark track.
- **Messages:** centred under the mark in plymouth's label; the field sits
  lower than the message line, because two-step cannot take a message down.
- **No background image, no gradient:** one flat colour, so a frame can
  cover the mark exactly (see the limits above). A vignette was tried and
  removed: plymouth scales a small image to the panel and its 8-bit steps
  showed as rings on a near-black screen.
- **Scale 2:** plymouth has no larger images for a dense panel; every image
  is drawn for scale 1 and smoothed when doubled, so the marks are lines and
  dots with no hairline, and plymouth's text is drawn at the panel's scale.
