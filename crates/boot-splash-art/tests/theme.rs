//! The boot splash's promises that live in its files and its images
//! (`engineering/specs/boot-splash.md`): no end animation in any mode, every
//! image two-step looks up, frames that loop, the light landing on the mark,
//! and output that depends on nothing but the source.

use boot_splash_art::{
    COLUMN_HEIGHT, COLUMN_WIDTH, MARK_SVG, MARK_TILE, MODES, RING_FRAMES, Scene, Screen,
    THEME_NAME, Theme, compose, frame_svg, light_position, ring_ends_at, theme, theme_images,
};

#[test]
fn no_mode_has_an_end_animation() {
    let theme = theme().expect("the theme file parses");
    for mode in MODES {
        assert!(
            theme.has_group(mode),
            "[{mode}] is missing, so two-step would default its end animation on"
        );
        assert_eq!(
            theme.bool(mode, "UseEndAnimation"),
            Some(false),
            "[{mode}] must say UseEndAnimation=false"
        );
        assert!(!theme.end_animation(mode), "[{mode}] has an end animation");
        assert_eq!(
            theme.bool(mode, "UseFirmwareBackground"),
            Some(false),
            "[{mode}] draws the firmware logo"
        );
    }
}

#[test]
fn an_omitted_end_animation_counts_as_on() {
    // The rule two-step follows (`plugin.c:1162-1167`), which is why every
    // mode above writes the key out.
    let theme = Theme::parse("[two-step]\nImageDir=/x\n[boot-up]\nUseAnimation=true\n").unwrap();
    assert!(theme.end_animation("boot-up"));
    assert!(theme.end_animation("updates"));
}

#[test]
fn the_theme_names_its_own_directory_and_module() {
    let theme = theme().unwrap();
    assert_eq!(
        theme.value("Plymouth Theme", "ModuleName"),
        Some("two-step")
    );
    assert_eq!(
        theme.value("two-step", "ImageDir"),
        Some(format!("/usr/share/plymouth/themes/{THEME_NAME}").as_str())
    );
    // The watermark and the throbber are placed by different formulas that
    // agree only at 0.5 (`view_load`, `view_start_progress_animation`).
    for key in [
        "WatermarkHorizontalAlignment",
        "WatermarkVerticalAlignment",
        "HorizontalAlignment",
        "VerticalAlignment",
    ] {
        assert_eq!(theme.value("two-step", key), Some(".5"), "{key}");
    }
}

#[test]
fn every_image_two_step_looks_up_is_made() {
    let images = theme_images().unwrap();
    let names: Vec<&str> = images.iter().map(|image| image.name.as_str()).collect();
    for required in [
        "watermark.png",
        "lock.png",
        "entry.png",
        "bullet.png",
        "box.png",
        "capslock.png",
    ] {
        assert!(names.contains(&required), "{required} is missing");
    }
    for frame in 1..=RING_FRAMES {
        let name = format!("throbber-{frame:04}.png");
        assert!(names.contains(&name.as_str()), "{name} is missing");
    }
    assert_eq!(images.len(), 6 + RING_FRAMES);
    for image in &images {
        if image.name == "watermark.png" || image.name.starts_with("throbber-") {
            assert_eq!(
                (image.pixmap.width(), image.pixmap.height()),
                (COLUMN_WIDTH, COLUMN_HEIGHT),
                "{} must match the column the mark and the frames share",
                image.name
            );
        }
    }
}

#[test]
fn the_same_source_makes_the_same_bytes() {
    let first: Vec<Vec<u8>> = theme_images()
        .unwrap()
        .iter()
        .map(|image| image.png().unwrap())
        .collect();
    let second: Vec<Vec<u8>> = theme_images()
        .unwrap()
        .iter()
        .map(|image| image.png().unwrap())
        .collect();
    assert_eq!(first, second);
}

#[test]
fn the_images_stay_small() {
    // Every byte is copied into each kernel's initramfs.
    let total: usize = theme_images()
        .unwrap()
        .iter()
        .map(|image| image.png().unwrap().len())
        .sum();
    assert!(total < 160 * 1024, "the theme's images are {total} bytes");
}

#[test]
fn the_ring_loops_without_a_jump() {
    // Both ends travel exactly one turn in a loop, so the frame after the
    // last is the first.
    let (tail_0, head_0) = ring_ends_at(0);
    let (tail_end, head_end) = boot_splash_art::ring_ends(1.0);
    assert!((tail_end - tail_0 - 360.0).abs() < 1e-9);
    assert!((head_end - head_0 - 360.0).abs() < 1e-9);
    // And no step between neighbouring frames is a leap.
    for frame in 0..RING_FRAMES {
        let (tail_a, head_a) = ring_ends_at(frame);
        let (tail_b, head_b) = boot_splash_art::ring_ends((frame + 1) as f64 / RING_FRAMES as f64);
        assert!(
            tail_b - tail_a < 40.0 && head_b - head_a < 40.0,
            "frame {frame} jumps"
        );
        assert!(head_a > tail_a, "frame {frame} has no arc");
    }
}

#[test]
fn the_light_passes_once_and_rests() {
    let lit: Vec<usize> = (0..RING_FRAMES)
        .filter(|frame| light_position(*frame as f64 / RING_FRAMES as f64).is_some())
        .collect();
    assert!(!lit.is_empty());
    assert_eq!(lit.first(), Some(&0));
    // Lit frames are one run, and the loop ends dark, so it restarts cleanly.
    assert_eq!(lit.len(), lit.last().unwrap() + 1);
    assert!(lit.len() < RING_FRAMES);
    assert!(!frame_svg(RING_FRAMES - 1).contains("linearGradient"));
    // It enters and leaves off the tile.
    assert!(light_position(0.0).unwrap() < 0.0);
}

#[test]
fn the_light_is_clipped_to_the_drawn_tile() {
    assert!(
        MARK_SVG.contains(MARK_TILE),
        "mark.svg's tile and MARK_TILE differ"
    );
    assert!(frame_svg(10).contains(MARK_TILE));
}

#[test]
fn a_frame_draws_only_on_the_mark_and_the_ring() {
    // Outside the tile and the ring a frame is clear, so it never covers a
    // message or the background.
    let images = theme_images().unwrap();
    let frame = images
        .iter()
        .find(|image| image.name == "throbber-0010.png")
        .unwrap();
    let alpha = |x: u32, y: u32| frame.pixmap.pixel(x, y).unwrap().alpha();
    assert_eq!(alpha(0, 0), 0);
    assert_eq!(
        alpha(COLUMN_WIDTH / 2, COLUMN_HEIGHT - 70),
        0,
        "the gap is not clear"
    );
    assert_eq!(alpha(COLUMN_WIDTH - 1, COLUMN_HEIGHT - 1), 0);
}

#[test]
fn a_composed_frame_places_the_ring_under_the_mark() {
    let images = theme_images().unwrap();
    let screen = Screen {
        width: 1920,
        height: 1080,
        scale: 1,
    };
    let frame = compose(Scene::Ring { frame: 20 }, screen, &images).unwrap();
    // The mark's tile centre is blue; the screen's corner is black.
    let centre = frame.pixel(960, 1080 / 2 - COLUMN_HEIGHT / 2 + 68).unwrap();
    assert!(
        centre.blue() > centre.red(),
        "the mark is not where two-step puts it"
    );
    let corner = frame.pixel(0, 0).unwrap();
    assert_eq!((corner.red(), corner.green(), corner.blue()), (0, 0, 0));
    // At scale 2 the screen has twice the pixels each way.
    let large = compose(
        Scene::Ring { frame: 20 },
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
