//! The kit's one vertical scrollbar: the desktop's overlay scrollbar.
//!
//! A thin thumb laid over the trailing edge of a scroll area, wholly inside
//! it, rounded at both ends, that widens while the pointer is over it, as
//! GTK 4 draws `scrollbar.overlay-indicator` on this desktop. The numbers are
//! GTK's own. They were read from the stylesheets of libadwaita 1.5 and of
//! ZorinBlue's `gtk-4.0/gtk.css` (the two agree on every length), and
//! measured from screenshots of a GTK 4 window in a headless GNOME Shell 46
//! at scale 1 and 2 (the sidebar scrollbar ticket, 332):
//!
//! | | at rest | pointer over it |
//! |---|---|---|
//! | thumb width | 3px | 8px |
//! | gap to the trailing edge | 3px | 6px |
//! | gap to the track's ends | 7px | 7px |
//! | track | none | 8px, 10% of the text colour |
//! | thumb colour | a share of the text colour | more over the thumb, more dragging |
//! | outline around the thumb | 1px | 1px, stronger |
//!
//! The colours follow the desktop's theme: the frame service asks GTK to
//! draw the scrollbar's nodes and reads how much of the text colour each
//! takes and what outline it draws ([`ScrollbarStyle`], `system_frame::gtk`),
//! and the kit applies those shares to its own text colour. ZorinBlue gives
//! 25 %, 50 % and 75 %, a 10 % track and an outline of `#161c1f` (dark) or
//! white (light) at 35 % and 60 %; libadwaita gives 20 %, 40 % and 60 % with
//! white or half-black, and is what is drawn until GTK has answered or
//! without GTK. The outline lets the thumb show over a row's highlight. The
//! thumb is at least 40px long and its radius is half its width. Every
//! length is in logical pixels and every edge is put on a device pixel, so
//! the thumb is as crisp at 125 % or 150 % as at 200 %.
//!
//! Before this module the kit took gpui-component's scrollbar, which is 16px
//! wide with an 8px thumb 4px in from its right edge. `NavigationView` put it
//! in an 8px box, so only the thumb's outer half was drawn: a thick bar cut
//! flat along its inner side.

use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ElementId, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    RenderOnce, ScrollHandle, Styled as _, Window, canvas, div, point, px,
};

use super::{Palette, palette, with_alpha};
use crate::system_frame::ScrollbarStyle;

/// Thumb width at rest.
pub const THIN_WIDTH: f32 = 3.0;
/// Gap between the thumb at rest and the trailing edge.
pub const THIN_INSET: f32 = 3.0;
/// Thumb (and track) width while the pointer is over the scrollbar.
pub const WIDE_WIDTH: f32 = 8.0;
/// Gap between the widened thumb and the trailing edge.
pub const WIDE_INSET: f32 = 6.0;
/// Gap between the thumb's run and the track's top and bottom.
pub const END_GAP: f32 = 7.0;
/// The shortest thumb.
pub const MIN_LENGTH: f32 = 40.0;
/// The outline around the thumb.
pub const OUTLINE: f32 = 1.0;
/// The strip at the trailing edge the scrollbar takes: the widened thumb,
/// its gap and its outline, and a pixel for putting it on a device pixel.
/// Both states lie wholly inside it, so nothing of either is cut.
pub const STRIP: f32 = WIDE_INSET + WIDE_WIDTH + OUTLINE + 1.0;
/// How long a scrollbar shown [`Show::WhileScrolling`] stays after the last
/// scroll. GTK hides its overlay indicator about a second after the pointer
/// stops.
pub const HIDE_AFTER: Duration = Duration::from_millis(1000);

/// At rest, or widened while the pointer is over the scrollbar or it is
/// being dragged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Width {
    Thin,
    Wide,
}

impl Width {
    pub fn width(self) -> f32 {
        match self {
            Width::Thin => THIN_WIDTH,
            Width::Wide => WIDE_WIDTH,
        }
    }

    pub fn inset(self) -> f32 {
        match self {
            Width::Thin => THIN_INSET,
            Width::Wide => WIDE_INSET,
        }
    }
}

/// When the thumb is drawn while the content overflows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Show {
    /// Always: a navigation pane keeps it in sight while there is more below.
    Always,
    /// While scrolling, for [`HIDE_AFTER`] after, and while the pointer is
    /// over it: GTK's overlay indicator.
    #[default]
    WhileScrolling,
}

/// How far a scroll area reaches: the height it shows, the height of what it
/// holds, and how far down it is scrolled (0 at the top).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub viewport: f32,
    pub content: f32,
    pub scrolled: f32,
}

impl Extent {
    /// What `handle`'s scroll area reached when it was last laid out.
    pub fn of(handle: &ScrollHandle) -> Extent {
        let viewport = f32::from(handle.bounds().size.height);
        Extent {
            viewport,
            content: viewport + f32::from(handle.max_offset().y).max(0.0),
            scrolled: -f32::from(handle.offset().y),
        }
    }

    /// Whether there is more than fits, so there is something to scroll.
    pub fn overflows(&self) -> bool {
        self.content - self.viewport > 0.5
    }

    fn max(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }
}

/// `value` on the nearest device pixel at `scale`.
fn snap(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

/// The span the thumb runs along: the track less its end gaps.
fn run(track: Bounds<Pixels>) -> (f32, f32) {
    (
        f32::from(track.top()) + END_GAP,
        f32::from(track.bottom()) - END_GAP,
    )
}

/// The thumb's length along a run of `run` for `extent`, before snapping.
fn length(run: f32, extent: Extent) -> f32 {
    (run * extent.viewport / extent.content).clamp(MIN_LENGTH.min(run), run)
}

/// The thumb's rectangle in `track` (the strip at the scroll area's trailing
/// edge, [`STRIP`] wide), or `None` when there is nothing to scroll or no
/// room for it. Its trailing side is `width.inset()` in from the track's
/// right edge, its ends [`END_GAP`] in from the track's, and every edge lies
/// on a device pixel at `scale`; it is never thinner than one device pixel.
pub fn thumb(
    track: Bounds<Pixels>,
    extent: Extent,
    width: Width,
    scale: f32,
) -> Option<Bounds<Pixels>> {
    if !extent.overflows() {
        return None;
    }
    let (top, bottom) = run(track);
    let span = bottom - top;
    if span <= 0.0 {
        return None;
    }
    let length = length(span, extent);
    let fraction = (extent.scrolled / extent.max()).clamp(0.0, 1.0);
    let start = top + fraction * (span - length);
    let right = snap(f32::from(track.right()) - width.inset(), scale);
    let thickness = (width.width() * scale).round().max(1.0) / scale;
    let first = snap(start, scale);
    let last = snap(start + length, scale);
    Some(Bounds::from_corners(
        point(px(right - thickness), px(first)),
        point(px(right), px(last)),
    ))
}

/// The widened track: the thumb's column over its whole run.
pub fn trough(track: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let (top, bottom) = run(track);
    let right = snap(f32::from(track.right()) - WIDE_INSET, scale);
    let thickness = (WIDE_WIDTH * scale).round().max(1.0) / scale;
    Bounds::from_corners(
        point(px(right - thickness), px(snap(top, scale))),
        point(px(right), px(snap(bottom.max(top), scale))),
    )
}

/// How far down to scroll so the thumb's top is at `thumb_top` in `track`.
pub fn scrolled_for(track: Bounds<Pixels>, extent: Extent, thumb_top: f32) -> f32 {
    let (top, bottom) = run(track);
    let span = bottom - top;
    let travel = span - length(span, extent);
    if travel <= 0.0 {
        return 0.0;
    }
    ((thumb_top - top) / travel).clamp(0.0, 1.0) * extent.max()
}

/// The outline's width: [`OUTLINE`] in whole device pixels, so at 150 % it
/// is two device pixels and not a pixel and a half blurred over three.
pub fn outline_width(scale: f32) -> Pixels {
    px((OUTLINE * scale).round().max(1.0) / scale)
}

/// The thumb's corner radius: half its width, so both ends are round.
pub fn radius(thumb: Bounds<Pixels>) -> Pixels {
    thumb.size.width / 2.0
}

/// The width at the trailing edge that takes the pointer while the
/// scrollbar is at rest: the gap a navigation pane's rows leave (its 4px
/// padding and the rows' own 4px inset), which holds the thin thumb's 3px
/// column, its 3px gap to the edge and 2px to spare. GTK widens its
/// indicator when the pointer comes within 5px of the scrollbar's 9px
/// (`INDICATOR_CLOSE_DISTANCE` in `gtk/gtkscrolledwindow.c`, 4.14.5,
/// `coords_close_to_indicator`), which reaches over the content; the kit
/// keeps to the gap so a row's highlight stays the row's (ticket 332).
pub const REST_HIT: f32 = 8.0;
/// The width that takes the pointer while the scrollbar is widened: the
/// 8px column and its 6px gap to the edge. GTK keeps it widened until the
/// pointer is 10px past its 20px (`INDICATOR_FAR_DISTANCE`); the kit keeps
/// it while the pointer is over what it draws.
pub const WIDE_HIT: f32 = WIDE_INSET + WIDE_WIDTH;

/// The part of `track` that takes the pointer: [`REST_HIT`] at rest and
/// [`WIDE_HIT`] while widened, at the trailing edge, the track's height.
pub fn hit_zone(track: Bounds<Pixels>, width: Width) -> Bounds<Pixels> {
    let reach = match width {
        Width::Thin => REST_HIT,
        Width::Wide => WIDE_HIT,
    };
    Bounds::from_corners(
        point(track.right() - px(reach), track.top()),
        track.bottom_right(),
    )
}

/// Whether a scrollbar shown `show` is drawn: always while it is hovered or
/// dragged, and a [`Show::WhileScrolling`] one otherwise only until
/// [`HIDE_AFTER`] after the last scroll.
pub fn shown(
    show: Show,
    hovered: bool,
    dragging: bool,
    scrolled_at: Option<Instant>,
    now: Instant,
) -> bool {
    match show {
        Show::Always => true,
        Show::WhileScrolling => {
            hovered
                || dragging
                || scrolled_at.is_some_and(|at| now.saturating_duration_since(at) < HIDE_AFTER)
        }
    }
}

/// The thumb's colour, the track's, and the outline's: the theme's
/// proportions (`style`) of the kit's text colour, and the theme's outline.
pub(crate) fn colors(
    p: &Palette,
    style: &ScrollbarStyle,
    width: Width,
    on_thumb: bool,
    dragging: bool,
) -> (Hsla, Hsla, Hsla) {
    let text = p.text_primary;
    let thumb = if dragging {
        style.thumb[2]
    } else if on_thumb {
        style.thumb[1]
    } else {
        style.thumb[0]
    };
    let outline = style.outline[match width {
        Width::Thin => 0,
        Width::Wide => 1,
    }];
    (
        with_alpha(text, text.a * thumb).into(),
        with_alpha(text, text.a * style.track).into(),
        super::window_frame::rgba(outline).into(),
    )
}

#[derive(Clone, Copy, Debug, Default)]
struct State {
    /// The pointer is over the part that takes it ([`hit_zone`]).
    hovered: bool,
    /// The pointer is over the thumb.
    on_thumb: bool,
    /// Dragging, with the pointer this far below the thumb's top.
    grab: Option<f32>,
    /// The offset last drawn, and when it last changed.
    offset: f32,
    scrolled_at: Option<Instant>,
    timer: bool,
    /// The thumb last drawn, if any.
    drawn: Option<Bounds<Pixels>>,
}

impl State {
    fn width(&self) -> Width {
        if self.hovered || self.grab.is_some() {
            Width::Wide
        } else {
            Width::Thin
        }
    }
}

/// A vertical scrollbar for the scroll area that tracks `handle`. It fills
/// a [`STRIP`]-wide column at its parent's trailing edge, from the top to
/// `end` above the bottom: put it beside the scroll area in a `relative()`
/// parent and give the area `track_scroll(handle)`. It takes the pointer only
/// in [`hit_zone`]; a wheel there still scrolls the area.
#[derive(IntoElement)]
pub struct Scrollbar {
    id: ElementId,
    handle: ScrollHandle,
    show: Show,
    end: Pixels,
}

impl Scrollbar {
    pub fn vertical(id: impl Into<ElementId>, handle: &ScrollHandle) -> Scrollbar {
        Scrollbar {
            id: id.into(),
            handle: handle.clone(),
            show: Show::default(),
            end: px(0.0),
        }
    }

    pub fn show(mut self, show: Show) -> Scrollbar {
        self.show = show;
        self
    }

    /// Ends the track this far above the parent's bottom (the window's
    /// rounded corner, [`super::window_frame::corner_depth`]).
    pub fn end(mut self, end: Pixels) -> Scrollbar {
        self.end = end;
        self
    }
}

/// What the prepaint hands the paint: the part that takes the pointer, if
/// there is something to scroll.
struct Hits {
    zone: Option<gpui::Hitbox>,
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| State::default());
        let handle = self.handle;
        let show = self.show;
        let p = palette(cx);
        let style = super::window_frame::scrollbar_style(p.is_dark(), cx);
        #[cfg(test)]
        let name = self.id.to_string();
        let selector = self.id.clone();
        let strip = div()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .absolute()
            .top_0()
            .right_0()
            .bottom(self.end)
            .w(px(STRIP));
        let prepaint_state = state.clone();
        let prepaint_handle = handle.clone();
        strip.child(
            canvas(
                move |track, window, cx| {
                    let s = *prepaint_state.read(cx);
                    if s.grab.is_some() {
                        // While dragging, nothing under the pointer takes it
                        // or shows hover, wherever it goes; GPUI keeps a
                        // capture for one frame, so it is taken again.
                        let everywhere =
                            Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
                        window.insert_hitbox(everywhere, gpui::HitboxBehavior::BlockMouse);
                    }
                    let zone = Extent::of(&prepaint_handle).overflows().then(|| {
                        window.insert_hitbox(
                            hit_zone(track, s.width()),
                            gpui::HitboxBehavior::BlockMouseExceptScroll,
                        )
                    });
                    if s.grab.is_some()
                        && let Some(zone) = &zone
                    {
                        window.capture_pointer(zone.id);
                    }
                    Hits { zone }
                },
                move |track, hits, window, cx| {
                    paint(track, hits, &handle, &state, show, p, &style, window, cx);
                    #[cfg(test)]
                    drawn::record(&name, state.read(cx).drawn);
                },
            )
            .size_full(),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    track: Bounds<Pixels>,
    hits: Hits,
    handle: &ScrollHandle,
    state: &gpui::Entity<State>,
    show: Show,
    p: &'static Palette,
    style: &ScrollbarStyle,
    window: &mut Window,
    cx: &mut App,
) {
    let extent = Extent::of(handle);
    let scale = window.scale_factor();
    let now = cx.background_executor().now();
    let mut current = *state.read(cx);
    // A new offset is a scroll: it shows a `WhileScrolling` bar again.
    if (current.offset - extent.scrolled).abs() > 0.01 {
        current.offset = extent.scrolled;
        current.scrolled_at = Some(now);
    }
    let dragging = current.grab.is_some();
    let visible = shown(show, current.hovered, dragging, current.scrolled_at, now);
    let recent = shown(Show::WhileScrolling, false, false, current.scrolled_at, now);
    if show == Show::WhileScrolling && recent && !current.timer {
        // Repaint when the scrollbar is due to go.
        current.timer = true;
        let state = state.clone();
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(HIDE_AFTER).await;
                cx.update(|_, cx| {
                    state.update(cx, |s, cx| {
                        s.timer = false;
                        cx.notify();
                    })
                })
                .ok();
            })
            .detach();
    }
    let width = current.width();
    let drawn = if visible && extent.overflows() {
        thumb(track, extent, width, scale)
    } else {
        None
    };
    current.drawn = drawn;
    state.update(cx, |s, _| *s = current);
    if let Some(bar) = drawn {
        let (thumb_color, track_color, outline_color) =
            colors(p, style, width, current.on_thumb, dragging);
        window.with_content_mask(Some(gpui::ContentMask { bounds: track }), |window| {
            if width == Width::Wide {
                let lane = trough(track, scale);
                window.paint_quad(gpui::fill(lane, track_color).corner_radii(radius(lane)));
            }
            let line = outline_width(scale);
            let ring = bar.dilate(line);
            window.paint_quad(gpui::quad(
                ring,
                radius(ring),
                gpui::transparent_black(),
                line,
                outline_color,
                gpui::BorderStyle::default(),
            ));
            window.paint_quad(gpui::fill(bar, thumb_color).corner_radii(radius(bar)));
        });
    }
    let Some(zone) = hits.zone else {
        return;
    };

    // The pointer: over the zone the scrollbar widens, a press on the thumb
    // drags it, and a press on the track moves the thumb's middle there and
    // drags from it. A drag ends when the button is found up, whether the
    // release arrived or not (the compositor can take the pointer away and
    // send only a leave).
    window.on_mouse_event({
        let state = state.clone();
        let zone = zone.clone();
        let handle = handle.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() {
                return;
            }
            let extent = Extent::of(&handle);
            let mut s = *state.read(cx);
            if let Some(grab) = s.grab {
                if event.pressed_button == Some(MouseButton::Left) {
                    let scrolled = scrolled_for(track, extent, f32::from(event.position.y) - grab);
                    handle.set_offset(point(handle.offset().x, px(-scrolled)));
                    window.refresh();
                    return;
                }
                end_drag(&state, window, cx);
                return;
            }
            let hovered = zone.is_hovered(window);
            let on_thumb = hovered
                && thumb(track, extent, Width::Wide, scale)
                    .is_some_and(|bar| bar.contains(&event.position));
            if hovered != s.hovered || on_thumb != s.on_thumb {
                s.hovered = hovered;
                s.on_thumb = on_thumb;
                state.update(cx, |saved, cx| {
                    *saved = s;
                    cx.notify();
                });
            }
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        move |event: &MouseExitEvent, _, window, cx| {
            let s = *state.read(cx);
            if s.grab.is_some() && event.pressed_button != Some(MouseButton::Left) {
                end_drag(&state, window, cx);
            } else if s.grab.is_none() && (s.hovered || s.on_thumb) {
                state.update(cx, |s, cx| {
                    s.hovered = false;
                    s.on_thumb = false;
                    cx.notify();
                });
            }
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        let zone = zone.clone();
        let handle = handle.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left {
                return;
            }
            let extent = Extent::of(&handle);
            if !extent.overflows() || !zone.is_hovered(window) {
                return;
            }
            let Some(bar) = thumb(track, extent, Width::Wide, scale) else {
                return;
            };
            let y = f32::from(event.position.y);
            let grab = if y >= f32::from(bar.top()) && y <= f32::from(bar.bottom()) {
                y - f32::from(bar.top())
            } else {
                let half = f32::from(bar.size.height) / 2.0;
                let scrolled = scrolled_for(track, extent, y - half);
                handle.set_offset(point(handle.offset().x, px(-scrolled)));
                half
            };
            window.capture_pointer(zone.id);
            state.update(cx, |s, cx| {
                s.grab = Some(grab);
                s.hovered = true;
                s.on_thumb = true;
                cx.notify();
            });
            cx.stop_propagation();
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        move |event: &MouseUpEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left {
                return;
            }
            if state.read(cx).grab.is_none() {
                return;
            }
            end_drag(&state, window, cx);
            cx.stop_propagation();
        }
    });
}

/// Ends a drag: lets the pointer go and narrows the scrollbar again unless
/// the next move finds the pointer still over it.
fn end_drag(state: &gpui::Entity<State>, window: &mut Window, cx: &mut App) {
    window.release_pointer();
    state.update(cx, |s, cx| {
        s.grab = None;
        s.hovered = false;
        s.on_thumb = false;
        cx.notify();
    });
    window.refresh();
}

/// What a test can see of the last paint: the thumb drawn, or `None`.
#[cfg(test)]
pub(crate) mod drawn {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use gpui::{Bounds, Pixels};

    thread_local! {
        static DRAWN: RefCell<HashMap<String, Option<Bounds<Pixels>>>> = RefCell::default();
    }

    pub(crate) fn record(name: &str, thumb: Option<Bounds<Pixels>>) {
        DRAWN.with(|d| d.borrow_mut().insert(name.to_string(), thumb));
    }

    /// The thumb the scrollbar `name` last drew; `None` when it drew none.
    pub(crate) fn thumb(name: &str) -> Option<Bounds<Pixels>> {
        DRAWN.with(|d| d.borrow().get(name).copied().flatten())
    }
}
