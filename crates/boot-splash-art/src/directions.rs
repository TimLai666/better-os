//! The three design directions (`design/boot-splash/decisions.md`): each is
//! a flat mark in white and at most one accent, whose motion is the mark
//! itself, the wordmark, one flat background colour, and a theme file in
//! `packaging/boot-splash/directions/`.
//!
//! The marks are drawn here, on a 64-unit grid, rather than kept as SVG
//! files, because each frame of the animation is the same drawing at another
//! moment: one function makes both the still mark (the watermark) and every
//! frame, so the two cannot drift apart.
//!
//! The watermark and the throbber frames share one column. With both
//! alignments at 0.5, two-step puts them at the same pixel (`view_load`,
//! `plugin.c:688-693`, and `view_start_progress_animation`,
//! `plugin.c:951-958`). A frame first covers the mark's box with the
//! background colour, then draws the mark as it is at that moment, so the
//! animation may dim, draw or move the mark, which a frame drawn over the
//! still mark could not. That needs the background under the mark to be one
//! flat colour: every theme sets `BackgroundStartColor` equal to
//! `BackgroundEndColor` (so plymouth paints it without dithering) and has no
//! background image. A test holds both. When the throbber stops, or a
//! password is asked for, the still mark stays.

use std::f64::consts::PI;

/// How a direction's mark moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    /// A monogram B drawn in one line: the line draws itself from the foot
    /// of the stem around both bowls, holds, and fades back to a faint
    /// trace.
    Trace,
    /// A staircase of two steps, drawn in one line, with an accent dot that
    /// climbs it, step by step, and rests on top.
    Steps,
    /// Five dots in a rising chevron; a wave of light climbs from the outer
    /// dots to the apex, then rests.
    Pulse,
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

/// One design direction.
#[derive(Clone, Copy, Debug)]
pub struct Direction {
    pub name: &'static str,
    /// One line for the sheet and the spec.
    pub summary: &'static str,
    pub theme_file: &'static str,
    pub motion: Motion,
    pub layout: Layout,
}

/// The grid every mark is drawn on.
pub const MARK_GRID: f64 = 64.0;
/// DESIGN.md's dark-appearance accent, the one colour besides white.
pub const ACCENT: &str = "#60cdff";
/// The wordmark's grid (`packaging/boot-splash/art/wordmark.svg`).
pub const WORDMARK_GRID: (f64, f64) = (208.0, 36.0);

const fn wordmark_height(width: f64) -> f64 {
    width * WORDMARK_GRID.1 / WORDMARK_GRID.0
}

/// The three directions, in the order the sheet shows them.
pub const DIRECTIONS: [Direction; 3] = [
    Direction {
        name: "trace",
        summary: "A monogram B drawn in one white line, which draws itself, holds, and fades to a faint trace; the wordmark small under it; near-black.",
        theme_file: include_str!("../../../packaging/boot-splash/directions/trace.plymouth"),
        motion: Motion::Trace,
        layout: Layout {
            width: 200,
            height: 196,
            mark: Place::new(36.0, 0.0, 128.0, 128.0),
            wordmark: Place::new(44.0, 172.0, 112.0, wordmark_height(112.0)),
            wordmark_opacity: 0.7,
        },
    },
    Direction {
        name: "steps",
        summary: "A two-step staircase in one white line with an accent dot that climbs it and rests on top; the wordmark under it; a cool near-black.",
        theme_file: include_str!("../../../packaging/boot-splash/directions/steps.plymouth"),
        motion: Motion::Steps,
        layout: Layout {
            width: 200,
            height: 196,
            mark: Place::new(36.0, 0.0, 128.0, 128.0),
            wordmark: Place::new(36.0, 168.0, 128.0, wordmark_height(128.0)),
            wordmark_opacity: 0.85,
        },
    },
    Direction {
        name: "pulse",
        summary: "Five dots in a rising chevron beside the wordmark; a wave of light climbs to the apex and rests; black.",
        theme_file: include_str!("../../../packaging/boot-splash/directions/pulse.plymouth"),
        motion: Motion::Pulse,
        layout: Layout {
            width: 320,
            height: 80,
            mark: Place::new(0.0, 0.0, 80.0, 80.0),
            wordmark: Place::new(104.0, 25.0, 216.0, wordmark_height(216.0)),
            wordmark_opacity: 1.0,
        },
    },
];

/// Smooth start and stop (a cubic ease in and out).
pub fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

/// A fast start that settles slowly (a quintic ease out), for a line that
/// draws itself.
pub fn ease_out(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(5)
}

// --- Trace ------------------------------------------------------------------

/// The monogram B as one line, starting and ending at the middle of the stem
/// so every corner is a mitred join: up the stem, across the top, round the
/// upper bowl to the waist, back to the stem, out again and round the lower
/// bowl, along the foot, and up the stem to where it began (closed, so that
/// join is seamless too). The lower bowl
/// is the wider one.
pub const TRACE_PATH: &str =
    "M19 31 V10 H32 A10.5 10.5 0 0 1 32 31 H19 H34 A11.5 11.5 0 0 1 34 54 H19 Z";
/// A little longer than the line (about 169 units), so a dash of this
/// length draws all of it.
const TRACE_LENGTH: f64 = 172.0;
const TRACE_STROKE: f64 = 6.5;
/// The faint trace left between draws.
const TRACE_FAINT: f64 = 0.14;
/// When the line draws, and when it fades, as parts of the loop.
const TRACE_DRAW: (f64, f64) = (0.0, 0.55);
const TRACE_FADE: (f64, f64) = (0.8, 1.0);

/// How much of the line is drawn at `t`, and how bright the drawn part is.
pub fn trace_state(t: f64) -> (f64, f64) {
    let drawn = if t < TRACE_DRAW.1 {
        ease_out((t - TRACE_DRAW.0) / (TRACE_DRAW.1 - TRACE_DRAW.0))
    } else {
        1.0
    };
    let bright = if t >= TRACE_FADE.0 {
        1.0 - ease((t - TRACE_FADE.0) / (TRACE_FADE.1 - TRACE_FADE.0))
    } else {
        1.0
    };
    (drawn, bright)
}

fn trace_line(opacity: f64, drawn: f64) -> String {
    let dash = if drawn >= 1.0 {
        String::new()
    } else {
        format!(
            r#" stroke-dasharray="{len} {len}" stroke-dashoffset="{offset:.3}""#,
            len = TRACE_LENGTH,
            offset = TRACE_LENGTH * (1.0 - drawn),
        )
    };
    format!(
        r##"<path d="{TRACE_PATH}" fill="none" stroke="#ffffff" stroke-opacity="{opacity:.4}" stroke-width="{TRACE_STROKE}" stroke-linecap="butt" stroke-linejoin="miter"{dash}/>"##
    )
}

// --- Steps ------------------------------------------------------------------

/// The staircase: two risers between three treads, rising to the right.
pub const STEPS_PATH: &str = "M8 52 H24 V38 H38 V24 H56";
const STEPS_STROKE: f64 = 5.0;
const DOT_RADIUS: f64 = 5.0;
/// Where the dot rests on each tread: over its middle, on the line.
const TREADS: [(f64, f64); 3] = [(16.0, 44.5), (31.0, 30.5), (47.0, 16.5)];
/// The climb: fade in on the lowest tread, two hops, rest on top, fade out.
const DOT_IN: (f64, f64) = (0.0, 0.1);
const HOPS: [(f64, f64); 2] = [(0.14, 0.38), (0.42, 0.66)];
const DOT_OUT: (f64, f64) = (0.86, 1.0);
/// How high a hop arcs over the straight line between treads.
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
            let p = ease((t - start) / (end - start));
            let lift = HOP_ARC * (PI * p).sin();
            position = (
                from.0 + (to.0 - from.0) * p,
                from.1 + (to.1 - from.1) * p - lift,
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

// --- Pulse ------------------------------------------------------------------

/// The dots, outer to apex, and each one's delay in the wave.
const PULSE_DOTS: [(f64, f64, f64); 5] = [
    (10.0, 50.0, 0.0),
    (54.0, 50.0, 0.0),
    (21.0, 36.0, 0.1),
    (43.0, 36.0, 0.1),
    (32.0, 22.0, 0.2),
];
const PULSE_RADIUS: f64 = 5.5;
/// A dot at rest.
const PULSE_REST: f64 = 0.3;
/// How long one dot's swell lasts, as a part of the loop.
const PULSE_SWELL: f64 = 0.42;

/// A dot's brightness at `t` with `delay`: at rest, then a smooth swell to
/// full and back.
pub fn pulse_brightness(t: f64, delay: f64) -> f64 {
    let x = (t - delay).rem_euclid(1.0);
    if x >= PULSE_SWELL {
        return PULSE_REST;
    }
    let swell = (PI * x / PULSE_SWELL).sin().powi(2);
    PULSE_REST + (1.0 - PULSE_REST) * swell
}

fn pulse_dots(t: Option<f64>) -> String {
    PULSE_DOTS
        .iter()
        .map(|(x, y, delay)| {
            let opacity = t.map_or(1.0, |t| pulse_brightness(t, *delay));
            format!(
                r##"<circle cx="{x}" cy="{y}" r="{PULSE_RADIUS}" fill="#ffffff" fill-opacity="{opacity:.4}"/>"##
            )
        })
        .collect()
}

impl Direction {
    /// The mark as SVG in grid units: still (`t` is `None`) or at `t` of the
    /// loop.
    pub fn mark_body(&self, t: Option<f64>) -> String {
        match self.motion {
            Motion::Trace => match t {
                None => trace_line(1.0, 1.0),
                Some(t) => {
                    let (drawn, bright) = trace_state(t);
                    let mut body = trace_line(TRACE_FAINT, 1.0);
                    if drawn > 0.0 && bright > 0.0 {
                        // Over the faint line this composites to
                        // faint + bright * (1 - faint): white where bright.
                        body.push_str(&trace_line(bright, drawn));
                    }
                    body
                }
            },
            Motion::Steps => steps(match t {
                None => (TREADS[2], 1.0),
                Some(t) => dot_state(t),
            }),
            Motion::Pulse => pulse_dots(t),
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
