//! The overlay scrollbar under the pointer (ticket 332), in GPUI's own test
//! window with the navigation pane and a page that scrolls: what it takes,
//! what it leaves to the rows, how a drag starts and ends, and when it hides.

use std::time::Duration;

use gpui::{
    Modifiers, MouseButton, MouseExitEvent, Pixels, Point, ScrollDelta, ScrollWheelEvent,
    TestAppContext, TouchPhase, VisualTestContext, point, px,
};

use super::corner_tests::{H, Kind, harness};
use super::scrollbar::{HIDE_AFTER, drawn};
use super::size::{ICON_PANE_WIDTH, LIST_PANE_WIDTH};

fn row_top(cx: &mut VisualTestContext, index: usize) -> Option<Pixels> {
    // `debug_bounds` takes a `'static` name; a test leaks a few bytes.
    let name: &'static str = Box::leak(format!("nav-item-{index}").into_boxed_str());
    cx.debug_bounds(name).map(|row| row.top())
}

/// A row whose middle is in view now, and its index.
fn row_in_view(cx: &mut VisualTestContext) -> (usize, gpui::Bounds<Pixels>) {
    (0..40)
        .find_map(|index| {
            let name: &'static str = Box::leak(format!("nav-item-{index}").into_boxed_str());
            cx.debug_bounds(name)
                .filter(|row| row.center().y > px(60.0) && row.center().y < px(H - 40.0))
                .map(|row| (index, row))
        })
        .expect("a row in view")
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn width(name: &str) -> f32 {
    f32::from(drawn::thumb(name).expect("a thumb is drawn").size.width)
}

#[gpui::test]
fn the_pointer_over_the_scrollbar_widens_it_and_leaving_narrows_it(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Nav);
    let edge = f32::from(LIST_PANE_WIDTH);
    assert_eq!(width("nav-scrollbar"), 3.0);
    cx.simulate_mouse_move(
        point(px(edge - 4.0), px(H / 2.0)),
        None,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(width("nav-scrollbar"), 8.0);
    // Still over what it draws, 12px in: it stays wide.
    cx.simulate_mouse_move(
        point(px(edge - 12.0), px(H / 2.0)),
        None,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(width("nav-scrollbar"), 8.0);
    cx.simulate_mouse_move(
        point(px(edge + 60.0), px(H / 2.0)),
        None,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(width("nav-scrollbar"), 3.0);
}

#[gpui::test]
fn leaving_the_window_narrows_it(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Nav);
    let edge = f32::from(LIST_PANE_WIDTH);
    cx.simulate_mouse_move(
        point(px(edge - 4.0), px(H / 2.0)),
        None,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(width("nav-scrollbar"), 8.0);
    cx.simulate_event(MouseExitEvent {
        position: point(px(edge - 4.0), px(H / 2.0)),
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    cx.run_until_parked();
    assert_eq!(width("nav-scrollbar"), 3.0);
}

/// In the 48px icon pane a press anywhere in a row's highlight switches
/// page; only the gap the rows leave at the edge belongs to the scrollbar.
#[gpui::test]
fn in_the_icon_pane_a_press_in_a_rows_highlight_selects_it(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::CompactNav);
    let edge = f32::from(ICON_PANE_WIDTH);
    let row = cx.debug_bounds("nav-item-1").expect("a row is drawn");
    // 12px in from the edge: inside the highlight (it ends 8px in).
    let at = point(px(edge - 12.0), row.center().y);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    press(cx, at);
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [1]);
}

#[gpui::test]
fn in_the_open_pane_a_press_in_a_rows_highlight_selects_it(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Nav);
    let edge = f32::from(LIST_PANE_WIDTH);
    let row = cx.debug_bounds("nav-item-2").expect("a row is drawn");
    let at = point(px(edge - 10.0), row.center().y);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    press(cx, at);
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [2]);
}

fn press_in_the_thumbs_column(cx: &mut TestAppContext, kind: Kind, edge: Pixels) {
    let (view, cx) = harness(cx, kind);
    let strip = cx.debug_bounds("nav-scrollbar").expect("the scrollbar");
    let before = row_top(cx, 0).expect("the first row");
    let at = point(edge - px(4.0), strip.bottom() - px(20.0));
    cx.simulate_mouse_move(at, None, Modifiers::default());
    press(cx, at);
    assert!(row_top(cx, 0).is_none_or(|top| top < before));
    assert!(view.read_with(cx, |h, _| h.clicked.is_empty()));
}

#[gpui::test]
fn in_the_icon_pane_a_press_in_the_thumbs_column_scrolls_and_selects_nothing(
    cx: &mut TestAppContext,
) {
    press_in_the_thumbs_column(cx, Kind::CompactNav, ICON_PANE_WIDTH);
}

#[gpui::test]
fn in_the_open_pane_a_press_in_the_thumbs_column_scrolls_and_selects_nothing(
    cx: &mut TestAppContext,
) {
    press_in_the_thumbs_column(cx, Kind::Nav, LIST_PANE_WIDTH);
}

/// Grabs the thumb at rest in the open pane; returns where.
fn grab(cx: &mut VisualTestContext) -> Point<Pixels> {
    let edge = f32::from(LIST_PANE_WIDTH);
    let bar = drawn::thumb("nav-scrollbar").expect("a thumb is drawn");
    let at = point(px(edge - 4.0), bar.center().y);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    at
}

#[gpui::test]
fn a_drag_follows_the_pointer_outside_the_strip_and_a_release_ends_it(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Nav);
    let before = row_top(cx, 0).expect("the first row");
    grab(cx);
    // Far outside the strip, over the rows and the content, lower down.
    let away = point(px(150.0), px(H - 30.0));
    cx.simulate_mouse_move(away, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(row_top(cx, 0).is_none_or(|top| top < before));
    assert_eq!(width("nav-scrollbar"), 8.0);
    cx.simulate_mouse_up(away, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    // Released: the rows take presses again, and the list holds still.
    let (index, row) = row_in_view(cx);
    let held = row.top();
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(row_top(cx, index), Some(held));
    press(cx, row.center());
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [index]);
}

/// The compositor can take the pointer in the middle of a drag (Super, the
/// lock screen) and send no release: the next move with no button held ends
/// the drag, and the list no longer follows the pointer.
#[gpui::test]
fn a_move_with_no_button_held_ends_a_drag_whose_release_never_came(cx: &mut TestAppContext) {
    let (view, cx) = harness(cx, Kind::Nav);
    let at = grab(cx);
    cx.simulate_mouse_move(
        at + point(px(0.0), px(40.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    let dragged = row_top(cx, 0);
    // No release arrives; the pointer comes back with no button held.
    cx.simulate_mouse_move(point(px(150.0), px(H - 20.0)), None, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(150.0), px(40.0)), None, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        row_top(cx, 0),
        dragged,
        "the list no longer follows the pointer"
    );
    assert_eq!(width("nav-scrollbar"), 3.0);
    // And the next press on a row is the row's.
    let (index, row) = row_in_view(cx);
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    press(cx, row.center());
    assert_eq!(view.read_with(cx, |h, _| h.clicked.clone()), [index]);
}

#[gpui::test]
fn leaving_the_window_with_no_button_held_ends_a_drag(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Nav);
    let at = grab(cx);
    cx.simulate_event(MouseExitEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    cx.run_until_parked();
    let held = row_top(cx, 0);
    cx.simulate_mouse_move(point(px(150.0), px(H - 20.0)), None, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(row_top(cx, 0), held);
    assert_eq!(width("nav-scrollbar"), 3.0);
}

/// A page's scrollbar shows while it scrolls and goes a second after.
#[gpui::test]
fn a_scrollbar_shown_while_scrolling_hides_a_second_after(cx: &mut TestAppContext) {
    let (_view, cx) = harness(cx, Kind::Scrollbar);
    assert_eq!(drawn::thumb("corner-scrollbar"), None);
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(100.0), px(100.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(-200.0))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    cx.run_until_parked();
    assert!(drawn::thumb("corner-scrollbar").is_some());
    cx.executor().advance_clock(HIDE_AFTER / 2);
    cx.run_until_parked();
    assert!(drawn::thumb("corner-scrollbar").is_some());
    cx.executor()
        .advance_clock(HIDE_AFTER / 2 + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(drawn::thumb("corner-scrollbar"), None);
}
