//! The overlay scrollbar's geometry (ticket 332): the thumb lies wholly
//! inside its pane with GTK's gap, is GTK's width, is round at both ends, and
//! sits on device pixels at every scale the desktop offers.

use gpui::{Bounds, Pixels, point, px, size};

use super::scrollbar::{
    END_GAP, Extent, MIN_LENGTH, OUTLINE, STRIP, THIN_INSET, THIN_WIDTH, WIDE_INSET, WIDE_WIDTH,
    Width, outline_width, radius, scrolled_for, thumb, trough,
};

const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

/// The strip at the trailing edge of a pane `pane_width` wide at `left`,
/// as `Scrollbar` lays it out.
fn strip(left: f32, pane_width: f32, top: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(px(left + pane_width - STRIP), px(top)),
        size(px(STRIP), px(height)),
    )
}

fn on_device_pixel(value: Pixels, scale: f32) -> bool {
    let device = f32::from(value) * scale;
    (device - device.round()).abs() < 1e-3
}

fn extents() -> [Extent; 4] {
    [
        // At the top, in the middle, at the end, and a list so long the
        // thumb would be shorter than its minimum.
        Extent {
            viewport: 500.0,
            content: 1200.0,
            scrolled: 0.0,
        },
        Extent {
            viewport: 500.0,
            content: 1200.0,
            scrolled: 350.0,
        },
        Extent {
            viewport: 500.0,
            content: 1200.0,
            scrolled: 700.0,
        },
        Extent {
            viewport: 500.0,
            content: 40_000.0,
            scrolled: 12_345.0,
        },
    ]
}

#[test]
fn the_thumb_lies_inside_its_pane_with_gtks_gap_at_every_scale() {
    // The compact pane (48px) and the open one, at an odd origin so snapping
    // has work to do.
    for pane in [48.0, 320.0] {
        for scale in SCALES {
            let left = 13.4;
            let track = strip(left, pane, 40.2, 500.0);
            for extent in extents() {
                for width in [Width::Thin, Width::Wide] {
                    let bar = thumb(track, extent, width, scale).expect("it overflows");
                    let pane_right = left + pane;
                    // Wholly inside the pane, outline included, and inside the
                    // strip, so nothing clips any part of it.
                    let ring = bar.dilate(outline_width(scale));
                    assert!(outline_width(scale) >= px(OUTLINE) - px(0.5 / scale));
                    assert!(
                        f32::from(ring.right()) <= pane_right,
                        "{pane} {scale} {bar:?}"
                    );
                    assert!(ring.left() >= track.left(), "{pane} {scale} {bar:?}");
                    assert!(ring.top() >= track.top() && ring.bottom() <= track.bottom());
                    // GTK's gap to the trailing edge, to the device pixel.
                    let gap = pane_right - f32::from(bar.right());
                    assert!(
                        (gap - width.inset()).abs() <= 0.5 / scale + 1e-3,
                        "{pane} {scale} {width:?} gap {gap}"
                    );
                    // GTK's width, to the device pixel.
                    let w = f32::from(bar.size.width);
                    assert!(
                        (w - width.width()).abs() <= 0.5 / scale + 1e-3,
                        "{scale} {width:?} width {w}"
                    );
                    // Its ends keep GTK's gap from the track's.
                    assert!(f32::from(bar.top()) >= f32::from(track.top()) + END_GAP - 0.5);
                    assert!(f32::from(bar.bottom()) <= f32::from(track.bottom()) - END_GAP + 0.5);
                    assert!(f32::from(bar.size.height) >= MIN_LENGTH - 1.0);
                    // Every edge on a device pixel.
                    for edge in [
                        bar.left(),
                        bar.right(),
                        bar.top(),
                        bar.bottom(),
                        ring.left(),
                        ring.right(),
                    ] {
                        assert!(on_device_pixel(edge, scale), "{scale} {bar:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_thumb_is_round_at_both_ends() {
    for scale in SCALES {
        let track = strip(0.0, 48.0, 0.0, 400.0);
        for width in [Width::Thin, Width::Wide] {
            let bar = thumb(track, extents()[1], width, scale).unwrap();
            // A radius of half its width is a half circle at each end, and
            // the thumb is longer than it is wide, so both ends get one.
            assert_eq!(radius(bar) * 2.0, bar.size.width);
            assert!(bar.size.height > bar.size.width);
        }
        let lane = trough(track, scale);
        assert_eq!(radius(lane) * 2.0, lane.size.width);
    }
}

#[test]
fn it_is_thin_at_rest_and_gtks_width_under_the_pointer() {
    assert_eq!((THIN_WIDTH, THIN_INSET), (3.0, 3.0));
    assert_eq!((WIDE_WIDTH, WIDE_INSET), (8.0, 6.0));
    assert_eq!(END_GAP, 7.0);
    // The strip holds the widened thumb, its gap and its outline, so
    // neither state is cut.
    const { assert!(STRIP >= WIDE_INSET + WIDE_WIDTH + OUTLINE) };
    let track = strip(0.0, 48.0, 0.0, 400.0);
    let thin = thumb(track, extents()[0], Width::Thin, 1.0).unwrap();
    let wide = thumb(track, extents()[0], Width::Wide, 1.0).unwrap();
    assert_eq!(f32::from(thin.size.width), 3.0);
    assert_eq!(f32::from(wide.size.width), 8.0);
    assert_eq!(f32::from(thin.right()), 45.0);
    assert_eq!(f32::from(wide.right()), 42.0);
}

#[test]
fn at_rest_it_stays_in_the_gap_a_navigation_row_leaves() {
    // Rows end 8px before the pane's edge (the list's 4px padding and the
    // row's own 4px inset): the thumb at rest, outline and all, is inside.
    for scale in SCALES {
        let track = strip(0.0, 48.0, 0.0, 400.0);
        let bar = thumb(track, extents()[1], Width::Thin, scale).unwrap();
        assert!(
            f32::from(bar.dilate(outline_width(scale)).left()) >= 48.0 - 8.0,
            "{scale} {bar:?}"
        );
    }
}

#[test]
fn there_is_no_thumb_when_nothing_overflows() {
    let track = strip(0.0, 48.0, 0.0, 400.0);
    let fits = Extent {
        viewport: 400.0,
        content: 400.0,
        scrolled: 0.0,
    };
    assert_eq!(thumb(track, fits, Width::Thin, 1.0), None);
    // Nor in a track too short for its end gaps.
    let short = strip(0.0, 48.0, 0.0, 2.0 * END_GAP);
    assert_eq!(thumb(short, extents()[0], Width::Thin, 1.0), None);
}

#[test]
fn the_thumb_follows_the_scroll_and_dragging_it_back_gives_the_same_offset() {
    let track = strip(0.0, 48.0, 0.0, 500.0);
    let mut last = f32::MIN;
    for scrolled in [0.0, 100.0, 350.0, 600.0, 700.0] {
        let extent = Extent {
            viewport: 500.0,
            content: 1200.0,
            scrolled,
        };
        let bar = thumb(track, extent, Width::Wide, 1.0).unwrap();
        assert!(f32::from(bar.top()) > last);
        last = f32::from(bar.top());
        // A thumb dragged to where it is asks for the offset it shows.
        let back = scrolled_for(track, extent, f32::from(bar.top()));
        assert!((back - scrolled).abs() < 1.5, "{scrolled} {back}");
    }
    // At the end the thumb meets the run's end.
    let end = thumb(
        track,
        Extent {
            viewport: 500.0,
            content: 1200.0,
            scrolled: 700.0,
        },
        Width::Wide,
        1.0,
    )
    .unwrap();
    assert_eq!(f32::from(end.bottom()), 500.0 - END_GAP);
}

#[test]
fn the_thumb_takes_the_themes_share_of_the_text_colour_and_its_outline() {
    use super::scrollbar::colors;
    use crate::system_frame::{Color, ScrollbarStyle, fallback_scrollbar};
    // ZorinBlue-Dark, as GTK draws it: 25, 50, 75 % of the text colour, a
    // 10 % track, and `alpha(#161c1f, 0.35)` / `0.6` around the thumb.
    let ink = Color::rgb(0x161c1f);
    let zorin = ScrollbarStyle {
        thumb: [0.25, 0.5, 0.75],
        track: 0.1,
        outline: [ink.alpha(0.35), ink.alpha(0.6)],
    };
    let p = &super::DARK;
    let text = p.text_primary.a;
    let alpha = |c: gpui::Hsla| c.a;
    let (rest, track, outline) = colors(p, &zorin, Width::Thin, false, false);
    assert!((alpha(rest) - 0.25 * text).abs() < 1e-4);
    assert!((alpha(track) - 0.1 * text).abs() < 1e-4);
    let drawn = gpui::Rgba::from(outline);
    let want = super::window_frame::rgba(ink.alpha(0.35));
    for (a, b) in [
        (drawn.r, want.r),
        (drawn.g, want.g),
        (drawn.b, want.b),
        (drawn.a, want.a),
    ] {
        assert!((a - b).abs() < 1.0 / 255.0, "{drawn:?} {want:?}");
    }
    let (over, _, wide) = colors(p, &zorin, Width::Wide, true, false);
    assert!((alpha(over) - 0.5 * text).abs() < 1e-4);
    assert!((alpha(wide) - 0.6).abs() < 1e-4);
    let (dragged, _, _) = colors(p, &zorin, Width::Wide, true, true);
    assert!((alpha(dragged) - 0.75 * text).abs() < 1e-4);
    // Without GTK, libadwaita's: 20 %, and half-black at 35 % in dark.
    let adwaita = fallback_scrollbar(true);
    assert_eq!(adwaita.thumb, [0.2, 0.4, 0.6]);
    assert!((adwaita.outline[0].a - 0.175).abs() < 1e-6);
    assert_eq!(
        fallback_scrollbar(false).outline[0],
        Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.35
        }
    );
}

#[test]
fn a_share_is_the_drawn_opacity_over_the_text_colours() {
    use crate::system_frame::ScrollbarStyle;
    // Adwaita light draws `alpha(currentColor, 0.2)` with a text colour of
    // `rgba(0, 0, 6, 0.8)`: 0.16 drawn, 0.2 of the text colour.
    assert!((ScrollbarStyle::fraction(0.16, 0.8) - 0.2).abs() < 1e-6);
    assert_eq!(ScrollbarStyle::fraction(0.25, 1.0), 0.25);
    assert_eq!(ScrollbarStyle::fraction(0.3, 0.0), 0.0);
}

#[test]
fn it_takes_presses_only_in_the_rows_gap_until_it_is_widened() {
    use super::scrollbar::{REST_HIT, WIDE_HIT, hit_zone};
    let track = strip(0.0, 48.0, 0.0, 400.0);
    let rest = hit_zone(track, Width::Thin);
    let wide = hit_zone(track, Width::Wide);
    assert_eq!(f32::from(rest.right()), 48.0);
    // At rest: the 8px the rows leave, the thin thumb inside it.
    assert_eq!(f32::from(rest.left()), 48.0 - 8.0);
    assert_eq!(REST_HIT, 8.0);
    let bar = thumb(track, extents()[1], Width::Thin, 1.0).unwrap();
    assert!(bar.left() >= rest.left() && bar.right() <= rest.right());
    // Widened: the 8px column and its gap to the edge.
    assert_eq!(f32::from(wide.left()), 48.0 - WIDE_HIT);
    let bar = thumb(track, extents()[1], Width::Wide, 1.0).unwrap();
    assert!(bar.left() >= wide.left() && bar.right() <= wide.right());
}

#[test]
fn shown_while_scrolling_means_for_a_second_after_or_under_the_pointer() {
    use super::scrollbar::{HIDE_AFTER, Show, shown};
    let at = std::time::Instant::now();
    assert!(shown(Show::Always, false, false, None, at));
    assert!(!shown(Show::WhileScrolling, false, false, None, at));
    assert!(shown(
        Show::WhileScrolling,
        false,
        false,
        Some(at),
        at + HIDE_AFTER / 2
    ));
    assert!(!shown(
        Show::WhileScrolling,
        false,
        false,
        Some(at),
        at + HIDE_AFTER
    ));
    assert!(shown(Show::WhileScrolling, true, false, None, at));
    assert!(shown(Show::WhileScrolling, false, true, None, at));
}
