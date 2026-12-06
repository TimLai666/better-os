//! The splash's design direction, Steps, which the owner chose on 2026-12-06
//! from three (`design/boot-splash/decisions.md`): a two-step staircase drawn
//! in one white line with an accent dot that climbs it and rests on the top
//! tread, the wordmark under it, on one flat near-black. Its theme file is
//! `packaging/boot-splash/directions/steps.plymouth`.
//!
//! The mark is drawn here, on a 64-unit grid, rather than kept as an SVG
//! file, because each frame of the animation is the same drawing at another
//! moment: one function makes both the still mark (the watermark) and every
//! frame, so the two cannot drift apart.
//!
//! The watermark and the throbber frames share one column. With both
//! alignments at 0.5, two-step puts them at the same pixel (`view_load`,
//! `plugin.c:688-693`, and `view_start_progress_animation`,
//! `plugin.c:951-958`). A frame first covers the mark's box with the
//! background colour, then draws the mark as it is at that moment, so the
//! dot can leave the top tread, which a frame drawn over the still mark
//! could not show. That needs the background under the mark to be one flat
//! colour: the theme sets `BackgroundStartColor` equal to
//! `BackgroundEndColor` (so plymouth paints it without dithering) and has no
//! background image. A test holds both. When the throbber stops, or a
//! password is asked for, the still mark stays, with the dot on top.

use std::f64::consts::PI;

/// How a direction's mark moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    /// A staircase of two steps, drawn in one line, with an accent dot that
    /// climbs it, step by step, and rests on top.
    Steps,
}

/// A rectangle in the column, in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Place {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// The column the watermark and every frame share: its size, and where the
/// mark and the wordmark are in it.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub mark: Place,
    pub wordmark: Place,
    /// The wordmark's opacity.
    pub wordmark_opacity: f64,
}

/// A design direction.
#[derive(Clone, Copy, Debug)]
pub struct Direction {
    pub name: &'static str,
    /// One line for the spec.
    pub summary: &'static str,
    pub theme_file: &'static str,
    pub motion: Motion,
    pub layout: Layout,
}

/// The grid the mark is drawn on.
pub const MARK_GRID: f64 = 64.0;
/// DESIGN.md's dark-appearance accent, the one colour besides white.
pub const ACCENT: &str = "#60cdff";
/// The wordmark's grid (`packaging/boot-splash/art/wordmark.svg`).
pub const WORDMARK_GRID: (f64, f64) = (208.0, 36.0);

const fn wordmark_height(width: f64) -> f64 {
    width * WORDMARK_GRID.1 / WORDMARK_GRID.0
}

/// The mark's side in the column, in logical pixels.
const MARK_SIZE: f64 = 128.0;
/// The wordmark's width: the staircase's drawn width (48 of 64 units) plus a
/// little, so the two read as one block.
const WORDMARK_WIDTH: f64 = 112.0;

/// The directions the package can carry. Trace and Pulse, the two the owner
/// did not choose, are kept as renders in the evidence folder only.
pub const DIRECTIONS: [Direction; 1] = [Direction {
    name: "steps",
    summary: "A two-step staircase in one white line with an accent dot that climbs it and rests on top; the wordmark under it; a cool near-black.",
    theme_file: include_str!("../../../packaging/boot-splash/directions/steps.plymouth"),
    motion: Motion::Steps,
    layout: Layout {
        width: 200,
        height: 180,
        mark: Place::new(36.0, 0.0, MARK_SIZE, MARK_SIZE),
        // 36 pixels under the staircase's foot (y 109 in the column); the
        // column runs 16 pixels past it, so a boot message, which two-step
        // writes 10 pixels under the column, keeps clear of it.
        wordmark: Place::new(
            100.0 - WORDMARK_WIDTH / 2.0,
            145.0,
            WORDMARK_WIDTH,
            wordmark_height(WORDMARK_WIDTH),
        ),
        wordmark_opacity: 0.85,
    },
}];

/// Smooth start and stop (a cubic ease in and out).
pub fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

/// The staircase: two risers between three treads, rising to the right,
/// with square-cut ends and mitred corners.
pub const STEPS_PATH: &str = "M6 52 H22 V38 H40 V24 H58";
pub const STEPS_STROKE: f64 = 5.0;
pub const DOT_RADIUS: f64 = 5.0;
/// Where the dot rests on each tread: over the middle of the tread's drawn
/// top (between the square end or the riser's outer edge and the next
/// riser's inner edge), touching the line.
pub const TREADS: [(f64, f64); 3] = [(12.75, 44.5), (31.0, 30.5), (50.25, 16.5)];
/// The climb, as parts of the loop: fade in on the lowest tread, two hops,
/// rest on top, fade out.
const DOT_IN: (f64, f64) = (0.0, 0.1);
const HOPS: [(f64, f64); 2] = [(0.14, 0.38), (0.42, 0.66)];
const DOT_OUT: (f64, f64) = (0.86, 1.0);
/// How high a hop arcs over the straight line between treads, so the dot
/// clears the riser's corner.
const HOP_ARC: f64 = 7.0;

/// The dot's centre and opacity at `t`.
pub fn dot_state(t: f64) -> ((f64, f64), f64) {
    let opacity = if t < DOT_IN.1 {
        ease((t - DOT_IN.0) / (DOT_IN.1 - DOT_IN.0))
    } else if t >= DOT_OUT.0 {
        1.0 - ease((t - DOT_OUT.0) / (DOT_OUT.1 - DOT_OUT.0))
    } else {
        1.0
    };
    let mut position = TREADS[0];
    for (index, (start, end)) in HOPS.iter().enumerate() {
        let (from, to) = (TREADS[index], TREADS[index + 1]);
        if t >= *end {
            position = to;
        } else if t >= *start {
            // A jump: across with a smooth start and stop, up quickly and
            // settling, over an arc, so the dot rises before it reaches the
            // riser and lands on the tread rather than sliding onto it.
            let p = (t - start) / (end - start);
            let across = ease(p);
            let up = 1.0 - (1.0 - p).powi(3);
            let lift = HOP_ARC * (PI * p).sin();
            position = (
                from.0 + (to.0 - from.0) * across,
                from.1 + (to.1 - from.1) * up - lift,
            );
            break;
        } else {
            break;
        }
    }
    (position, opacity)
}

fn steps(dot: ((f64, f64), f64)) -> String {
    let ((x, y), opacity) = dot;
    let mut body = format!(
        r##"<path d="{STEPS_PATH}" fill="none" stroke="#ffffff" stroke-width="{STEPS_STROKE}" stroke-linecap="butt" stroke-linejoin="miter"/>"##
    );
    if opacity > 0.0 {
        body.push_str(&format!(
            r#"<circle cx="{x:.3}" cy="{y:.3}" r="{DOT_RADIUS}" fill="{ACCENT}" fill-opacity="{opacity:.4}"/>"#
        ));
    }
    body
}

impl Direction {
    /// The mark as SVG in grid units: still (`t` is `None`, the dot on the
    /// top tread) or at `t` of the loop.
    pub fn mark_body(&self, t: Option<f64>) -> String {
        match self.motion {
            Motion::Steps => steps(match t {
                None => (TREADS[2], 1.0),
                Some(t) => dot_state(t),
            }),
        }
    }

    /// The mark placed in the column.
    pub fn mark_group(&self, t: Option<f64>) -> String {
        let mark = self.layout.mark;
        format!(
            r#"<g transform="translate({x} {y}) scale({scale})">{body}</g>"#,
            x = mark.x,
            y = mark.y,
            scale = mark.width / MARK_GRID,
            body = self.mark_body(t),
        )
    }
}
