//! Ticket 141's rule driven through GPUI's own test window: a window with a
//! rounded shape (given as its frame would give it; the test platform has no
//! client decorations), real layout, real hit testing, real scrolling.

use std::sync::Arc;

use gpui::{
    Context, Entity, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, ScrollDelta, ScrollHandle, ScrollWheelEvent, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, TouchPhase, UniformListScrollHandle, VisualTestContext, Window,
    div, point, px, size, uniform_list,
};

use super::navigation::{NavItem, NavigationView};
use super::scrollbar::{Extent, OUTLINE, STRIP, WIDE_INSET, Width, thumb};
use super::window_frame::{
    FrameLook, corner_clip, corner_depth, corner_scrollbar, cut, float_at, outline_visible,
    set_window_shape,
};
use crate::system_frame::service::Rendered;
use crate::system_frame::{
    CornerRadii, DesktopSettings, Rect, Tiled, WindowShape, WindowState, fallback_look,
};

pub(super) const W: f32 = 480.0;
pub(super) const H: f32 = 360.0;
const R: f32 = 15.0;

pub(super) fn shape() -> WindowShape {
    WindowShape::new(Rect::new(0.0, 0.0, W, H), CornerRadii::uniform(R))
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Overlay,
    Nav,
    /// The same pane in its icon-only width.
    CompactNav,
    Diff,
    Scrollbar,
}

pub(super) struct Harness {
    kind: Kind,
    pub(super) scroll: ScrollHandle,
    list: UniformListScrollHandle,
    pub(super) clicked: Vec<usize>,
}

impl Render for Harness {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        set_window_shape(window, cx, shape());
        let this = cx.entity().downgrade();
        let record = move |index: usize| {
            let this = this.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |h, cx| {
                    h.clicked.push(index);
                    cx.notify();
                });
            }
        };
        match self.kind {
            // A tooltip asked for at the pointer in the bottom right corner.
            Kind::Overlay => div()
                .size_full()
                .child(float_at(
                    point(px(W - 10.0), px(H - 5.0)),
                    div()
                        .id("tip")
                        .debug_selector(|| "tip".into())
                        .w(px(120.0))
                        .h(px(30.0))
                        .on_click(record(1)),
                ))
                .into_any_element(),
            // A pane with no footer, so its list reaches the bottom corner.
            Kind::Nav | Kind::CompactNav => {
                let this = cx.entity().downgrade();
                let entries = (0..40)
                    .map(|i| {
                        NavItem::new(format!("Item {i}"), crate::icon_set::Picture::Folder).entry()
                    })
                    .collect();
                NavigationView::new("nav", entries, None)
                    .compact(matches!(self.kind, Kind::CompactNav))
                    .on_select(move |index, _, cx| {
                        let _ = this.update(cx, |h, cx| {
                            h.clicked.push(index);
                            cx.notify();
                        });
                    })
                    .content(div())
                    .into_any_element()
            }
            // Git's diff: full-width rows, clipped at inset 0, with the
            // corner's depth as padding at the end (`git-gui` render.rs).
            Kind::Diff => {
                let record = record.clone();
                corner_clip(
                    px(0.0),
                    uniform_list("diff", 60, move |range, _, _| {
                        range
                            .map(|i| {
                                div()
                                    .id(i)
                                    .debug_selector(move || format!("row-{i}"))
                                    .h(px(20.0))
                                    .w_full()
                                    .on_click(record(i))
                                    .into_any_element()
                            })
                            .collect()
                    })
                    .track_scroll(&self.list)
                    .pb(corner_depth(px(0.0), window, cx))
                    .size_full(),
                )
                .into_any_element()
            }
            Kind::Scrollbar => div()
                .relative()
                .size_full()
                .child(
                    div()
                        .id("page")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(div().h(px(2000.0))),
                )
                .child(corner_scrollbar(&self.scroll, window, cx))
                .into_any_element(),
        }
    }
}

pub(super) fn harness(
    cx: &mut TestAppContext,
    kind: Kind,
) -> (Entity<Harness>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let (view, cx) = cx.add_window_view(move |_, _| Harness {
        kind,
        scroll: ScrollHandle::new(),
        list: UniformListScrollHandle::new(),
        clicked: Vec::new(),
    });
    cx.simulate_resize(size(px(W), px(H)));
    cx.run_until_parked();
    (view, cx)
}

fn scroll_down(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    for _ in 0..40 {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.0), px(-400.0))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
    }
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn an_overlay_at_the_bottom_corner_is_moved_inside_and_takes_its_presses(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Overlay);
    let tip = cx.debug_bounds("tip").expect("the tooltip is drawn");
    let area = shape().overlay_area();
    assert!(
        f32::from(tip.left()) >= area.x && f32::from(tip.right()) <= area.right(),
        "{tip:?}"
    );
    assert!(
        f32::from(tip.top()) >= area.y && f32::from(tip.bottom()) <= area.bottom(),
        "{tip:?}"
    );
    // Its hitbox moved with it.
    click(cx, tip.center());
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [1]);
}

#[gpui::test]
fn a_pane_list_scrolled_to_its_end_shows_its_last_row_whole_and_clickable(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Nav);
    scroll_down(cx, point(px(100.0), px(H / 2.0)));
    let last = cx
        .debug_bounds("nav-item-39")
        .expect("the last row is drawn");
    // Rows are 4px in from the side: the curve reaches 5px up there.
    let depth = shape().corner_depth(4.0, 1.0);
    assert_eq!(depth, 5.0);
    assert!(f32::from(last.bottom()) <= H - depth, "{last:?}");
    // Its bottom pixel row takes a press.
    click(cx, point(last.center().x, last.bottom() - px(1.0)));
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [39]);
}

#[gpui::test]
fn the_keyboard_brings_the_last_row_into_view_above_the_curve(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Nav);
    let first = cx
        .debug_bounds("nav-item-0")
        .expect("the first row is drawn");
    // A click selects and focuses the pane; Down walks to the end.
    click(cx, first.center());
    for _ in 0..39 {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
    let last = cx
        .debug_bounds("nav-item-39")
        .expect("the last row is drawn");
    let depth = shape().corner_depth(4.0, 1.0);
    assert!(f32::from(last.top()) >= 0.0, "{last:?}");
    assert!(f32::from(last.bottom()) <= H - depth, "{last:?}");
}

#[gpui::test]
fn a_full_width_list_scrolled_to_its_end_shows_its_last_row_above_the_band(
    cx: &mut TestAppContext,
) {
    let (view, cx) = harness(cx, Kind::Diff);
    scroll_down(cx, point(px(W / 2.0), px(H / 2.0)));
    let last = cx.debug_bounds("row-59").expect("the last row is drawn");
    // Full-width rows give up the whole radius.
    assert_eq!(shape().corner_depth(0.0, 1.0), R);
    assert!(f32::from(last.bottom()) <= H - R, "{last:?}");
    click(cx, point(last.center().x, last.bottom() - px(1.0)));
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [59]);
}

#[gpui::test]
fn a_corner_scrollbar_ends_above_the_curve(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Scrollbar);
    let bar = cx
        .debug_bounds("corner-scrollbar")
        .expect("the scrollbar is drawn");
    assert_eq!(f32::from(bar.bottom()), H - shape().corner_depth(3.0, 1.0));
    assert_eq!(f32::from(bar.right()), W);
    assert_eq!(f32::from(bar.size.width), STRIP);
}

/// Ticket 332: the pane's scrollbar takes a strip wide enough for its whole
/// thumb, at the pane's own trailing edge, so nothing cuts it. It used to be
/// gpui-component's 16px scrollbar in an 8px box, which drew the outer half
/// of an 8px thumb.
#[gpui::test]
fn the_pane_scrollbar_strip_holds_the_whole_thumb_inside_the_pane(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Nav);
    let strip = cx
        .debug_bounds("nav-scrollbar")
        .expect("the pane's scrollbar is drawn");
    let pane = f32::from(super::size::LIST_PANE_WIDTH);
    assert_eq!(f32::from(strip.right()), pane, "{strip:?}");
    assert_eq!(f32::from(strip.size.width), STRIP, "{strip:?}");
    // The list scrolls, so there is a thumb, and both its states lie inside
    // the strip and the pane with GTK's gap.
    let first = cx.debug_bounds("nav-item-0").expect("a row is drawn");
    let extent = Extent {
        viewport: H - f32::from(strip.top()),
        content: 40.0 * f32::from(first.size.height),
        scrolled: 0.0,
    };
    for width in [Width::Thin, Width::Wide] {
        let bar = thumb(strip, extent, width, 1.0).expect("the pane overflows");
        assert!(bar.left() > strip.left() && f32::from(bar.right()) <= pane - width.inset());
        // At rest it keeps clear of the rows: a row's highlight is inset
        // its 4px (`RowInset::NAVIGATION`) in a hit area that ends at the
        // list's 4px padding, 8px before the edge.
        if width == Width::Thin {
            let highlight = f32::from(first.right()) - super::hit_area::RowInset::NAVIGATION.x;
            assert_eq!(highlight, pane - 8.0, "{first:?}");
            assert!(
                f32::from(bar.left()) - OUTLINE >= highlight,
                "{bar:?} {first:?}"
            );
        }
    }
    // Its track ends above the window's rounded corner, as the rows do.
    let depth = shape().corner_depth(4.0, 1.0);
    assert!(f32::from(strip.bottom()) <= H - depth, "{strip:?}");
}

/// A press on the scrollbar's track moves the list and goes no further: the
/// row under it is not selected.
#[gpui::test]
fn a_press_on_the_pane_scrollbar_scrolls_and_selects_nothing(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Nav);
    let strip = cx
        .debug_bounds("nav-scrollbar")
        .expect("the pane's scrollbar is drawn");
    let before = cx.debug_bounds("nav-item-0").expect("a row is drawn");
    // Near the bottom of the track, in the widened thumb's column.
    let at = point(
        strip.right() - px(WIDE_INSET + 2.0),
        strip.bottom() - px(20.0),
    );
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    let after = cx.debug_bounds("nav-item-0");
    assert!(
        after.is_none_or(|row| row.top() < before.top()),
        "the list moved: {before:?} {after:?}"
    );
    assert!(view.read_with(cx, |h, _| h.clicked.is_empty()));
}

#[test]
fn the_outline_shows_while_floating_and_never_maximized_or_tiled() {
    let floating = WindowState::new(Some(Tiled::default()), false, false, true);
    let mut rendered = Rendered::placeholder(floating.key(&DesktopSettings::default(), true, 1.0));
    rendered.has_outline = true;
    let images = Arc::new(cut(&rendered));
    let adwaita = FrameLook::Gtk(Arc::new(rendered.clone()), images);
    rendered.has_outline = false;
    let zorin = FrameLook::Gtk(Arc::new(rendered.clone()), Arc::new(cut(&rendered)));
    let fallback = FrameLook::Fallback(fallback_look(true));
    assert!(outline_visible(&adwaita, floating));
    assert!(outline_visible(&fallback, floating));
    // A theme with `outline: none` draws none.
    assert!(!outline_visible(&zorin, floating));
    let left = Tiled {
        left: true,
        ..Tiled::default()
    };
    for state in [
        WindowState::new(Some(Tiled::default()), true, false, true),
        WindowState::new(Some(Tiled::default()), false, true, true),
        WindowState::new(Some(left), false, false, true),
        WindowState::new(None, false, false, true),
    ] {
        assert!(!outline_visible(&adwaita, state), "{state:?}");
        assert!(!outline_visible(&fallback, state), "{state:?}");
    }
}
