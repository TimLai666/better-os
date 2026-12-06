# Ticket 332 — The navigation pane's scrollbar is thin and whole

**Blocked by:** none

## Why

The owner's report on release 0.2.17 (2026-11-22), with a screenshot of
Better Files at scale 2: when the navigation pane's list is longer than the
window, its vertical scrollbar looks "half eaten". A thick light thumb sits
at the pane's trailing edge and only half of it is drawn, round on one side
and cut flat on the other; the track behind the selected row is cut the same
way. In the owner's words: use a thinner scrollbar, not a thick one that
gets half cut off.

### Cause

`NavigationView` (`crates/better-ui/src/fluent/navigation.rs`) drew
gpui-component's `Scrollbar` inside an absolutely placed box 8px wide.
gpui-component lays its scrollbar out as a 16px bar measured from the right
edge of its own bounds, with an 8px thumb 4px in from that edge whenever it
is shown `Always` (`gpui-component` 88f102d,
`crates/ui/src/scroll/scrollbar.rs`: `WIDTH = 4*2+8`, `THUMB_ACTIVE_WIDTH =
8`, `THUMB_ACTIVE_INSET = 4`, the bar's origin at `right - WIDTH`), and it
paints under a content mask of its own bounds. In the 8px box the thumb ran
from 12px to 4px before the pane's edge and the mask kept only the 4px
nearest the edge: the outer half, with its outer corners round and its inner
side cut flat. Seen in a sandbox at scale 2 before the fix: a thumb 8 device
pixels (4 logical) wide at 4px from the edge, flat along its inner side
(`better-os-evidence/sidebar-scrollbar/before/`). The thumb was also twice
as wide as the desktop's at rest and always drawn at that width.

The kit's other scrollbar, `window_chrome::corner_scrollbar` (Better Awake's
and Better Touchpad's pages), gave the same 16px scrollbar a 16px box, so it
was whole but thick in the same way.

## What to build

- One kit scrollbar that draws the desktop's overlay scrollbar as GTK 4 does
  on this desktop, with the numbers measured from GTK and stated in the
  kit: thin at rest, wider only while the pointer is over it, wholly inside
  its pane with GTK's gap from the edge, round at both ends, its edges on
  device pixels at every scale.
- `NavigationView` and `corner_scrollbar` use it; no kit surface draws
  gpui-component's scrollbar any more.
- At rest it never covers a navigation row's text or highlight, and at the
  window's bottom corner it follows the corner rule (ticket 141).

## Done when

- Tests in the kit show, at scale 1, 1.25, 1.5 and 2, that the thumb lies
  inside its pane with GTK's gap, has GTK's width, is round at both ends and
  sits on device pixels; that the pane's scrollbar takes a strip wide enough
  for the whole thumb at the pane's own edge; and that a press on it scrolls
  and selects no row.
- Screenshots before and after in Better Files and Better Manager, light and
  dark, scale 1 and 2, zoomed to the thumb's edges, under
  `better-os-evidence/sidebar-scrollbar/`.

## Notes

GTK 4's overlay scrollbar, read from libadwaita 1.5's `base.css` and
ZorinBlue's `gtk-4.0/gtk.css` (identical lengths) and measured in a headless
GNOME Shell 46 at scale 1 and 2 (`gtk-reference/`):

| | at rest | pointer over it |
|---|---|---|
| thumb width | 3px | 8px |
| gap to the trailing edge | 3px | 6px |
| gap to the track's ends | 7px | 7px |
| track | none | 8px, 10% of the text colour |
| thumb colour | 25% of the text colour (Adwaita 20%) | 50% over the thumb, 75% dragging (Adwaita 40%, 60%) |
| outline | 1px, 35% (ZorinBlue: white in light, `#161c1f` in dark; Adwaita: white, half-black) | 1px, 60% |

Measured at scale 1: thumb 3 device pixels with a 1-pixel outline, 3 pixels
from the scroll area's edge; under the pointer 8 pixels, 6 from the edge,
libadwaita and plain GTK 4 alike, light and dark. At scale 2 every length
doubled. The kit's numbers are in `fluent::scrollbar`.

Delivered: `better_ui::fluent::scrollbar::Scrollbar`, used by
`NavigationView` (shown always while the list overflows) and
`corner_scrollbar` (shown while scrolling). Its outline is a whole number
of device pixels. Checked in the sandbox
(`better-os-evidence/sidebar-scrollbar/README.txt`): Better Files with its
icon pane and its open pane, light and dark, at scale 1, 1.25, 1.5 and 2,
at rest, under the pointer and scrolled to the end above the bottom corner;
the thumb measured 3, 4, 5 and 6 device pixels with GTK's gap and colour.
Better Manager at scale 1 and 2, light and dark: at its minimum size its
pane fits, so it shows the pane that does not scroll and draws no
scrollbar; its scrolling case is the same `NavigationView` as Better
Files'.

Not covered, because they are not the kit's construction: the scroll test
pad on Better Touchpad's scrolling page uses gpui-component's own
`overflow_scrollbar()` (both axes, inside its bordered box, whole), and a
multi-line text box (Better Git's commit message) gets gpui-component's
scrollbar inside the input. Both are whole, and thicker than the desktop's.

Review of the first round (PR 47), fixed in the second:

- The colours follow the theme: the frame service draws the scrollbar's
  nodes with GTK and reads each part's share of the text colour and the
  outline (`system_frame::gtk::Renderer::scrollbar`,
  `system_frame::ScrollbarStyle`); libadwaita's values stand in until GTK
  has answered and without GTK.
- It takes the pointer only in the 8px the rows leave at the edge at rest,
  and in the widened thumb's 14px while widened, blocking the rows' hover
  there (wheel still scrolls). GTK widens within 5px of its 9px scrollbar
  and stays wide within 10px of its 20px (`INDICATOR_CLOSE_DISTANCE`,
  `INDICATOR_FAR_DISTANCE`, `coords_close_to_indicator` in
  `gtk/gtkscrolledwindow.c`, 4.14.5), which reaches over content; the kit
  keeps the rows' highlight the rows'.
- A drag ends on a move or a window leave with no button held, so a
  release the compositor swallowed never leaves the list following the
  pointer; while dragging nothing else under the pointer takes it or
  shows hover.
