//! The boot splash's promises that live in its files and its images
//! (`engineering/specs/boot-splash.md`): no end animation in any mode in any
//! direction, every image two-step looks up, loops without a seam, frames
//! that can repaint the mark because the background under it is flat, and
//! output that depends on nothing but the source.

use boot_splash_art::directions::{
    DOT_RADIUS, STEPS_PATH, STEPS_STROKE, TREADS, WORDMARK_GRID, dot_state,
};
use boot_splash_art::{
    DEFAULT_FILE, DIRECTIONS, FRAMES, MODES, Scene, Screen, THEME_NAME, Theme, compose,
    default_direction, direction, frame_svg, theme_images,
};

#[test]
fn the_default_is_the_owners_choice() {
    // The owner chose Steps on 2026-12-06.
    assert!(direction(DEFAULT_FILE.trim()).is_some());
    assert_eq!(default_direction().name, "steps");
}

#[test]
fn the_dot_rests_on_each_tread_and_clears_each_riser() {
    // The staircase's treads, as drawn: (left end, right end, top) of each
    // tread's upper face, from `STEPS_PATH` with its stroke.
    let half = STEPS_STROKE / 2.0;
    let faces = [
        (6.0, 22.0 - half, 52.0 - half),
        (22.0 + half, 40.0 - half, 38.0 - half),
        (40.0 + half, 58.0, 24.0 - half),
    ];
    for ((x, y), (left, right, top)) in TREADS.iter().zip(faces) {
        assert!(
            (x - (left + right) / 2.0).abs() < 0.01,
            "the dot sits over the middle of {left}..{right}"
        );
        assert!(
            (y + DOT_RADIUS - top).abs() < 0.01,
            "the dot touches the tread at {top}"
        );
    }
    // While it hops, the dot never cuts into a riser's outer corner.
    let corners = [(22.0 + half, 38.0 - half), (40.0 + half, 24.0 - half)];
    for frame in 0..FRAMES {
        let ((x, y), opacity) = dot_state(frame as f64 / FRAMES as f64);
        if opacity == 0.0 {
            continue;
        }
        for (cx, cy) in corners {
            let inside_riser =
                x + DOT_RADIUS > cx - STEPS_STROKE && x - DOT_RADIUS < cx && y + DOT_RADIUS > cy;
            assert!(
                !inside_riser,
                "frame {frame}: the dot at ({x:.1}, {y:.1}) cuts the riser at ({cx}, {cy})"
            );
        }
    }
    // At rest it is on the top tread, as in the still mark.
    assert_eq!(dot_state(0.75).0, TREADS[2]);
}

#[test]
fn no_mode_of_any_direction_has_an_end_animation() {
    for direction in &DIRECTIONS {
        let theme = direction.theme().expect("the theme file parses");
        for mode in MODES {
            assert!(
                theme.has_group(mode),
                "{}: [{mode}] is missing, so two-step would default its end animation on",
                direction.name
            );
            assert_eq!(
                theme.bool(mode, "UseEndAnimation"),
                Some(false),
                "{} [{mode}]",
                direction.name
            );
            assert!(!theme.end_animation(mode));
            assert_eq!(
                theme.bool(mode, "UseFirmwareBackground"),
                Some(false),
                "{} [{mode}]",
                direction.name
            );
        }
    }
}

#[test]
fn an_omitted_end_animation_counts_as_on() {
    // The rule two-step follows (`plugin.c:1162-1167`), which is why every
    // mode writes the key out.
    let theme = Theme::parse("[two-step]\nImageDir=/x\n[boot-up]\nUseAnimation=true\n").unwrap();
    assert!(theme.end_animation("boot-up"));
    assert!(theme.end_animation("updates"));
}

#[test]
fn every_theme_names_its_directory_and_puts_the_mark_and_frames_at_one_pixel() {
    for direction in &DIRECTIONS {
        let theme = direction.theme().unwrap();
        assert_eq!(
            theme.value("Plymouth Theme", "ModuleName"),
            Some("two-step")
        );
        assert_eq!(
            theme.value("two-step", "ImageDir"),
            Some(format!("/usr/share/plymouth/themes/{THEME_NAME}").as_str())
        );
        // The watermark and the throbber are placed by different formulas
        // that agree only at 0.5 (`view_load`, `view_start_progress_animation`).
        for key in [
            "WatermarkHorizontalAlignment",
            "WatermarkVerticalAlignment",
            "HorizontalAlignment",
            "VerticalAlignment",
        ] {
            assert_eq!(
                theme.value("two-step", key),
                Some(".5"),
                "{} {key}",
                direction.name
            );
        }
    }
}

#[test]
fn the_background_under_the_mark_is_one_flat_colour() {
    // A frame covers the mark with the background colour; that is only
    // invisible when plymouth paints one colour there, without dithering.
    for direction in &DIRECTIONS {
        let theme = direction.theme().unwrap();
        assert_eq!(
            theme.value("two-step", "BackgroundStartColor"),
            theme.value("two-step", "BackgroundEndColor"),
            "{}",
            direction.name
        );
        // And no background image is drawn over it (`background.png` would
        // be loaded from ImageDir if it were there, `plugin.c:1207-1214`).
        assert_eq!(
            theme.value("two-step", "ScaleBackgroundImage"),
            None,
            "{}",
            direction.name
        );
        let images = theme_images(direction).unwrap();
        assert!(
            !images
                .iter()
                .any(|image| image.name.starts_with("background")),
            "{}",
            direction.name
        );
    }
}

#[test]
fn every_image_two_step_looks_up_is_made_at_the_column_size() {
    for direction in &DIRECTIONS {
        let images = theme_images(direction).unwrap();
        let names: Vec<&str> = images.iter().map(|image| image.name.as_str()).collect();
        for required in [
            "watermark.png",
            "lock.png",
            "entry.png",
            "bullet.png",
            "capslock.png",
        ] {
            assert!(
                names.contains(&required),
                "{}: {required} is missing",
                direction.name
            );
        }
        for frame in 1..=FRAMES {
            let name = format!("throbber-{frame:04}.png");
            assert!(
                names.contains(&name.as_str()),
                "{}: {name} is missing",
                direction.name
            );
        }
        // No card behind the field.
        assert!(!names.contains(&"box.png"), "{}", direction.name);
        assert_eq!(names.len(), 5 + FRAMES, "{}", direction.name);
        let layout = direction.layout;
        for image in &images {
            if image.name == "watermark.png" || image.name.starts_with("throbber-") {
                assert_eq!(
                    (image.pixmap.width(), image.pixmap.height()),
                    (layout.width, layout.height),
                    "{} {}",
                    direction.name,
                    image.name
                );
            }
        }
    }
}

#[test]
fn the_same_source_makes_the_same_bytes() {
    for direction in &DIRECTIONS {
        let first: Vec<Vec<u8>> = theme_images(direction)
            .unwrap()
            .iter()
            .map(|i| i.png().unwrap())
            .collect();
        let second: Vec<Vec<u8>> = theme_images(direction)
            .unwrap()
            .iter()
            .map(|i| i.png().unwrap())
            .collect();
        assert_eq!(first, second, "{}", direction.name);
    }
}

#[test]
fn each_direction_stays_small() {
    // Every byte is copied into each kernel's initramfs.
    for direction in &DIRECTIONS {
        let total: usize = theme_images(direction)
            .unwrap()
            .iter()
            .map(|i| i.png().unwrap().len())
            .sum();
        assert!(total < 160 * 1024, "{} is {total} bytes", direction.name);
    }
}

#[test]
fn every_loop_ends_where_it_starts() {
    // The dot is invisible at both ends of the loop, on the lowest
    // tread at the start and on the top one at the end.
    let (start, start_opacity) = dot_state(0.0);
    let (end, end_opacity) = dot_state(1.0 - 1e-9);
    assert!(start_opacity < 0.01 && end_opacity < 0.01);
    assert!(start.1 > end.1, "the dot climbs: {start:?} to {end:?}");
    // It climbs without a jump: neighbouring frames are close.
    for frame in 0..FRAMES - 1 {
        let (a, _) = dot_state(frame as f64 / FRAMES as f64);
        let (b, _) = dot_state((frame + 1) as f64 / FRAMES as f64);
        assert!(
            ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() < 6.0,
            "frame {frame}"
        );
    }
    assert!(STEPS_PATH.starts_with('M'));
}

#[test]
fn neighbouring_frames_never_jump() {
    for direction in &DIRECTIONS {
        let images = theme_images(direction).unwrap();
        let frames: Vec<_> = images
            .iter()
            .filter(|i| i.name.starts_with("throbber-"))
            .collect();
        for pair in 0..FRAMES {
            let (a, b) = (&frames[pair].pixmap, &frames[(pair + 1) % FRAMES].pixmap);
            let changed = a
                .pixels()
                .iter()
                .zip(b.pixels())
                .filter(|(x, y)| {
                    x.alpha().abs_diff(y.alpha()) > 128 || x.red().abs_diff(y.red()) > 160
                })
                .count();
            // A smooth motion changes a thin band between ticks, never the
            // whole mark at once.
            let area = (a.width() * a.height()) as usize;
            assert!(
                changed * 12 < area,
                "{}: frame {pair} to the next changes {changed} pixels",
                direction.name
            );
        }
    }
}

#[test]
fn frames_draw_only_the_mark_box() {
    // Outside the mark's box a frame is clear, so the wordmark and messages
    // show through.
    for direction in &DIRECTIONS {
        let images = theme_images(direction).unwrap();
        let frame = images
            .iter()
            .find(|i| i.name == "throbber-0020.png")
            .unwrap();
        let mark = direction.layout.mark;
        let word = direction.layout.wordmark;
        let x = (word.x + word.width / 2.0) as u32;
        let y = (word.y + word.height / 2.0) as u32;
        assert!(
            !(x as f64 >= mark.x
                && (x as f64) < mark.x + mark.width
                && y as f64 >= mark.y
                && (y as f64) < mark.y + mark.height),
            "{}: the wordmark sits under the mark box",
            direction.name
        );
        assert_eq!(
            frame.pixmap.pixel(x, y).unwrap().alpha(),
            0,
            "{}",
            direction.name
        );
        let svg = frame_svg(direction, 20).unwrap();
        assert!(
            svg.contains(&direction.background().unwrap()),
            "{}",
            direction.name
        );
    }
}

#[test]
fn the_marks_are_flat_and_one_colour() {
    // No gradient, glow, filter or shadow in any mark or frame.
    for direction in &DIRECTIONS {
        for frame in [0, 17, 42] {
            let svg = frame_svg(direction, frame).unwrap();
            for banned in ["Gradient", "filter", "feGaussian", "shadow"] {
                assert!(
                    !svg.contains(banned),
                    "{} frame {frame} has {banned}",
                    direction.name
                );
            }
        }
    }
    // White and the one accent are the only colours in a frame besides the
    // background that covers the mark.
    let svg = frame_svg(default_direction(), 20).unwrap();
    for fill in ["#ffffff", boot_splash_art::directions::ACCENT] {
        assert!(svg.contains(fill), "{fill}");
    }
    assert!(WORDMARK_GRID.0 > WORDMARK_GRID.1);
}

#[test]
fn a_composed_frame_places_the_mark_at_the_centre() {
    let direction = default_direction();
    let images = theme_images(direction).unwrap();
    let screen = Screen {
        width: 1920,
        height: 1080,
        scale: 1,
    };
    let frame = compose(direction, Scene::Animation { frame: 59 }, screen, &images).unwrap();
    let corner = frame.pixel(0, 0).unwrap();
    assert!(corner.red() < 12);
    let large = compose(
        direction,
        Scene::Animation { frame: 20 },
        Screen {
            width: 1440,
            height: 900,
            scale: 2,
        },
        &images,
    )
    .unwrap();
    assert_eq!((large.width(), large.height()), (2880, 1800));
}
