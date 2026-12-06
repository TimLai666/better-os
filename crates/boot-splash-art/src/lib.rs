//! The Better OS boot splash's images, made from their SVG sources, and
//! preview frames drawn with plymouth two-step's own layout rules
//! (`engineering/specs/boot-splash.md`).
//!
//! Plymouth reads PNG files only, and the repository keeps the SVG sources:
//! `packaging/boot-splash/art/*.svg` for the still images, and
//! [`frame_svg`] for the 60 frames of the animation (a light passing over the
//! mark and a progress ring under it), which are a formula rather than a
//! drawing. `packaging/build-deb.sh` runs this crate's binary to write them
//! into the package. The output depends on nothing but this source: no image
//! has text, so no installed font is read, and the PNG encoder writes no time
//! or metadata.
//!
//! The mark is drawn twice on purpose. `watermark.png` holds it at the top of
//! a column as tall as the animation's frames, and the frames hold only what
//! moves, with the mark's area clear except for the passing light. With both
//! alignments at 0.5, two-step puts the watermark and the throbber at the same
//! place (`view_load` and `view_start_progress_animation`), so the light falls
//! on the mark; and when the throbber stops, or a password is asked for, the
//! mark stays.
//!
//! The previews are this tool's composition, not plymouth's: they place the
//! images where two-step 24.004.60 places them (each rule names its line in
//! `src/plugins/splash/two-step/plugin.c`) and scale them as its pixel buffer
//! does at a device scale of 2, but they draw no text.

use std::collections::BTreeMap;
use std::fmt;

use resvg::tiny_skia::{
    self, Color, FilterQuality, IntSize, Paint, Pixmap, PixmapPaint, Rect, Transform,
};
use resvg::usvg;

/// The theme file the package installs, the single source of every
/// alignment and colour the previews use.
pub const THEME_FILE: &str = include_str!("../../../packaging/boot-splash/better-os.plymouth");

/// The theme's name: the directory under `/usr/share/plymouth/themes` and
/// the `.plymouth` file's base name, which the initramfs hook requires to
/// match (`/usr/share/initramfs-tools/hooks/plymouth`, `THEME_NAME`).
pub const THEME_NAME: &str = "better-os";

/// Frames in one turn of the ring. Two-step's throbber shows frame
/// `n * (t mod 2 s) / 2 s` on a 30 Hz timer (`ply-throbber.c:53-58` and
/// `animate_at_time`), so 60 frames give every tick its own frame.
pub const RING_FRAMES: usize = 60;
/// The throbber's loop, fixed in plymouth (`THROBBER_DURATION`, 2.0 s).
pub const RING_PERIOD_SECONDS: f64 = 2.0;
/// The mark's side on screen, in logical pixels. `mark.svg` is drawn on a
/// 112-unit grid and enlarged to this.
pub const MARK_SIZE: u32 = 136;
const MARK_GRID: f64 = 112.0;
/// The tile in `mark.svg`, in its grid units; the light is clipped to it.
/// A test holds this and the drawing together.
pub const MARK_TILE: &str = r#"<rect x="8" y="8" width="96" height="96" rx="26""#;
/// Between the mark's image and the ring's.
const GAP: u32 = 64;
/// The ring's square, in logical pixels.
pub const RING_SIZE: u32 = 44;
/// The column the watermark and every frame share: the mark on top, the ring
/// at the bottom.
pub const COLUMN_WIDTH: u32 = MARK_SIZE;
pub const COLUMN_HEIGHT: u32 = MARK_SIZE + GAP + RING_SIZE;
const RING_RADIUS: f64 = 15.0;
const RING_STROKE: f64 = 3.0;
/// The shortest the arc gets, in degrees, so it never vanishes.
const RING_MIN_SWEEP: f64 = 10.0;
/// How far the arc's ends travel beyond the steady turn in one loop.
const RING_REACH: f64 = 270.0;
/// The steady turn in one loop. With the reach it makes a whole number of
/// turns (90 + 270 = 360), so the last frame leads into the first.
const RING_TURN: f64 = 90.0;

/// The still images and where each comes from. Two-step looks every one of
/// these names up in `ImageDir` (`plugin.c:1191-1217`, `ply-entry.c:87-92`,
/// `ply-capslock-icon.c:65`); `watermark.png` is made from [`MARK_SVG`].
pub const STILLS: [(&str, &str); 5] = [
    (
        "lock.png",
        include_str!("../../../packaging/boot-splash/art/lock.svg"),
    ),
    (
        "entry.png",
        include_str!("../../../packaging/boot-splash/art/entry.svg"),
    ),
    (
        "bullet.png",
        include_str!("../../../packaging/boot-splash/art/bullet.svg"),
    ),
    (
        "box.png",
        include_str!("../../../packaging/boot-splash/art/box.svg"),
    ),
    (
        "capslock.png",
        include_str!("../../../packaging/boot-splash/art/capslock.svg"),
    ),
];

/// The Better OS mark.
pub const MARK_SVG: &str = include_str!("../../../packaging/boot-splash/art/mark.svg");

/// Every splash mode two-step knows (`plugin.c:1345-1351`). Ubuntu 22.04's
/// plymouth has all but `system-reset`, and ignores that group.
pub const MODES: [&str; 7] = [
    "boot-up",
    "shutdown",
    "reboot",
    "updates",
    "system-upgrade",
    "firmware-upgrade",
    "system-reset",
];

#[derive(Debug)]
pub enum ArtError {
    Svg { name: String, reason: String },
    Png { name: String, reason: String },
    Gif(String),
    Theme(String),
}

impl fmt::Display for ArtError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Svg { name, reason } => {
                write!(formatter, "{name}: the SVG did not render: {reason}")
            }
            Self::Png { name, reason } => {
                write!(formatter, "{name}: the PNG was not written: {reason}")
            }
            Self::Gif(reason) => write!(formatter, "the GIF was not written: {reason}"),
            Self::Theme(reason) => write!(formatter, "the theme file: {reason}"),
        }
    }
}

impl std::error::Error for ArtError {}

/// One finished image: its file name and its pixels.
pub struct Image {
    pub name: String,
    pub pixmap: Pixmap,
}

impl Image {
    pub fn png(&self) -> Result<Vec<u8>, ArtError> {
        encode_png(&self.name, &self.pixmap)
    }
}

/// The theme file, read the way plymouth's key file reader reads it
/// (`libply/ply-key-file.c`): `[group]` lines, `key=value` lines, and lines
/// starting with `#` skipped.
pub struct Theme {
    groups: BTreeMap<String, BTreeMap<String, String>>,
}

impl Theme {
    pub fn parse(text: &str) -> Result<Self, ArtError> {
        let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for (number, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                if groups.contains_key(name) {
                    return Err(ArtError::Theme(format!("group [{name}] appears twice")));
                }
                groups.insert(name.to_owned(), BTreeMap::new());
                current = Some(name.to_owned());
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ArtError::Theme(format!(
                    "line {} is neither a group nor a key",
                    number + 1
                )));
            };
            let Some(group) = current.as_ref() else {
                return Err(ArtError::Theme(format!(
                    "line {} is outside any group",
                    number + 1
                )));
            };
            let entries = groups.get_mut(group).expect("the group was inserted");
            if entries
                .insert(key.trim().to_owned(), value.trim().to_owned())
                .is_some()
            {
                return Err(ArtError::Theme(format!(
                    "[{group}] sets {} twice",
                    key.trim()
                )));
            }
        }
        Ok(Self { groups })
    }

    pub fn value(&self, group: &str, key: &str) -> Option<&str> {
        self.groups.get(group)?.get(key).map(String::as_str)
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.groups.contains_key(group)
    }

    /// As `ply_key_file_get_bool`: only `1`, `y`, `yes`, and `true` are true.
    pub fn bool(&self, group: &str, key: &str) -> Option<bool> {
        self.value(group, key).map(|value| {
            ["1", "y", "yes", "true"]
                .iter()
                .any(|word| value.eq_ignore_ascii_case(word))
        })
    }

    fn double(&self, key: &str, default: f64) -> f64 {
        self.value("two-step", key)
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    }

    fn long(&self, key: &str, default: i64) -> i64 {
        self.value("two-step", key)
            .and_then(|value| match value.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16).ok(),
                None => value.parse().ok(),
            })
            .unwrap_or(default)
    }

    /// What two-step uses for a mode's end animation: true unless the mode's
    /// group says otherwise (`plugin.c:1162-1167`).
    pub fn end_animation(&self, mode: &str) -> bool {
        self.bool(mode, "UseEndAnimation").unwrap_or(true)
    }
}

/// The theme the package installs.
pub fn theme() -> Result<Theme, ArtError> {
    Theme::parse(THEME_FILE)
}

/// The part of the loop, from its start, in which the light crosses the
/// mark; for the rest it rests.
const LIGHT_SHARE: f64 = 0.6;
/// The light's brightest, as white over the tile.
const LIGHT_PEAK: f64 = 0.32;
/// Half the light band's width along the tile's diagonal, in grid units.
const LIGHT_HALF_WIDTH: f64 = 22.0;

/// One frame of the animation as SVG, a column of [`COLUMN_WIDTH`] by
/// [`COLUMN_HEIGHT`]: a band of light that crosses the mark's tile from its
/// top left once a loop, and the progress ring under it. The ring's head
/// runs ahead and its tail catches up while the whole turns slowly, as
/// WinUI's indeterminate progress ring does; over one loop both ends travel
/// exactly one turn, so frame 59 leads into frame 0, and the light is gone
/// before the loop ends.
pub fn frame_svg(frame: usize) -> String {
    let t = (frame % RING_FRAMES) as f64 / RING_FRAMES as f64;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">"#,
        w = COLUMN_WIDTH,
        h = COLUMN_HEIGHT,
    );
    if let Some(position) = light_position(t) {
        // Along the tile's diagonal, from (8, 8) to (104, 104).
        let centre = 8.0 + position * 96.0;
        let (start, end) = (centre - LIGHT_HALF_WIDTH, centre + LIGHT_HALF_WIDTH);
        svg.push_str(&format!(
            concat!(
                r#"<g transform="scale({scale})">"#,
                r#"<defs><linearGradient id="light" gradientUnits="userSpaceOnUse" x1="{s:.3}" y1="{s:.3}" x2="{e:.3}" y2="{e:.3}">"#,
                r##"<stop offset="0" stop-color="#ffffff" stop-opacity="0"/>"##,
                r##"<stop offset="0.5" stop-color="#ffffff" stop-opacity="{peak}"/>"##,
                r##"<stop offset="1" stop-color="#ffffff" stop-opacity="0"/>"##,
                "</linearGradient></defs>",
                r#"{tile} fill="url(#light)"/>"#,
                "</g>"
            ),
            scale = f64::from(MARK_SIZE) / MARK_GRID,
            s = start,
            e = end,
            peak = LIGHT_PEAK,
            tile = MARK_TILE,
        ));
    }
    let (tail, head) = ring_ends(t);
    let centre_x = f64::from(COLUMN_WIDTH) / 2.0;
    let centre_y = f64::from(COLUMN_HEIGHT - RING_SIZE) + f64::from(RING_SIZE) / 2.0;
    let point = |degrees: f64| {
        let radians = degrees.to_radians();
        (
            centre_x + RING_RADIUS * radians.sin(),
            centre_y - RING_RADIUS * radians.cos(),
        )
    };
    let (x0, y0) = point(tail);
    let (x1, y1) = point(head);
    let large = if head - tail > 180.0 { 1 } else { 0 };
    svg.push_str(&format!(
        concat!(
            r##"<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="#ffffff" stroke-opacity="0.1" stroke-width="{w}"/>"##,
            r##"<path d="M{x0:.3} {y0:.3} A{r} {r} 0 {large} 1 {x1:.3} {y1:.3}" fill="none" stroke="#ffffff" stroke-width="{w}" stroke-linecap="round"/>"##,
            "</svg>"
        ),
        cx = centre_x,
        cy = centre_y,
        r = RING_RADIUS,
        w = RING_STROKE,
        x0 = x0,
        y0 = y0,
        x1 = x1,
        y1 = y1,
        large = large,
    ));
    svg
}

/// Where the light's centre is along the tile's diagonal (0 the top-left
/// corner, 1 the bottom-right) at `t` of the loop, or `None` while it rests.
/// It starts and ends off the tile, so its arrival and its leaving show no
/// edge.
pub fn light_position(t: f64) -> Option<f64> {
    if t >= LIGHT_SHARE {
        return None;
    }
    let reach = LIGHT_HALF_WIDTH / 96.0;
    Some(-reach + (1.0 + 2.0 * reach) * ease(t / LIGHT_SHARE))
}

/// The watermark: the mark at the top of a clear column the size of a frame.
pub fn watermark() -> Result<Pixmap, ArtError> {
    let failed = |reason: String| ArtError::Svg {
        name: "watermark.png".to_owned(),
        reason,
    };
    let tree = usvg::Tree::from_str(MARK_SVG, &usvg::Options::default())
        .map_err(|error| failed(error.to_string()))?;
    let mut pixmap = Pixmap::new(COLUMN_WIDTH, COLUMN_HEIGHT)
        .ok_or_else(|| failed("it has no area".to_owned()))?;
    let scale = MARK_SIZE as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

/// The arc's tail and head in degrees clockwise from twelve o'clock, at
/// `t` in `[0, 1)` of the loop.
pub fn ring_ends(t: f64) -> (f64, f64) {
    let turn = RING_TURN * t;
    let head = turn + RING_REACH * ease((2.0 * t).min(1.0)) + RING_MIN_SWEEP;
    let tail = turn + RING_REACH * ease((2.0 * t - 1.0).max(0.0));
    (tail, head)
}

/// Smooth start and stop (a cubic ease in and out).
fn ease(x: f64) -> f64 {
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

/// Every image the theme directory holds, in file name order.
pub fn theme_images() -> Result<Vec<Image>, ArtError> {
    let mut images = vec![Image {
        name: "watermark.png".to_owned(),
        pixmap: watermark()?,
    }];
    for (name, svg) in STILLS {
        images.push(Image {
            name: name.to_owned(),
            pixmap: render_svg(name, svg)?,
        });
    }
    for frame in 0..RING_FRAMES {
        let name = ring_frame_name(frame);
        let pixmap = render_svg(&name, &frame_svg(frame))?;
        images.push(Image { name, pixmap });
    }
    images.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(images)
}

/// `throbber-0001.png` and on: two-step loads every `throbber-*.png` in
/// version order (`ply-throbber.c`, `scandir` with `versionsort`).
pub fn ring_frame_name(frame: usize) -> String {
    format!("throbber-{:04}.png", frame + 1)
}

fn render_svg(name: &str, svg: &str) -> Result<Pixmap, ArtError> {
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default()).map_err(|error| ArtError::Svg {
            name: name.to_owned(),
            reason: error.to_string(),
        })?;
    let size = tree.size().to_int_size();
    let mut pixmap = Pixmap::new(size.width(), size.height()).ok_or_else(|| ArtError::Svg {
        name: name.to_owned(),
        reason: "it has no area".to_owned(),
    })?;
    resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// Straight (not premultiplied) RGBA, as PNG and plymouth's loader want it.
fn straight_rgba(pixmap: &Pixmap) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(pixmap.data().len());
    for pixel in pixmap.pixels() {
        let colour = pixel.demultiply();
        bytes.extend_from_slice(&[colour.red(), colour.green(), colour.blue(), colour.alpha()]);
    }
    bytes
}

/// Eight-bit RGBA, maximum compression, and no chunk beyond the image: no
/// time, no text, so the same pixels make the same bytes.
pub fn encode_png(name: &str, pixmap: &Pixmap) -> Result<Vec<u8>, ArtError> {
    let failed = |error: png::EncodingError| ArtError::Png {
        name: name.to_owned(),
        reason: error.to_string(),
    };
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, pixmap.width(), pixmap.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().map_err(failed)?;
        writer
            .write_image_data(&straight_rgba(pixmap))
            .map_err(failed)?;
        writer.finish().map_err(failed)?;
    }
    Ok(bytes)
}

/// What a preview frame shows.
#[derive(Clone, Copy, Debug)]
pub enum Scene {
    /// Booting, shutting down, or rebooting: the mark and the ring at
    /// `frame`.
    Ring { frame: usize },
    /// The disk password prompt with `bullets` characters typed.
    Password { bullets: usize },
    /// An update, upgrade, or reset at `fraction` done: the mark and the bar.
    Progress { fraction: f64 },
}

/// A screen of `width` by `height` logical pixels at device scale `scale`.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub scale: u32,
}

/// The splash as two-step would lay it out on `screen`, without the text.
pub fn compose(scene: Scene, screen: Screen, images: &[Image]) -> Result<Pixmap, ArtError> {
    let theme = theme()?;
    let find = |name: &str| {
        images
            .iter()
            .find(|image| image.name == name)
            .map(|image| &image.pixmap)
            .ok_or_else(|| ArtError::Theme(format!("no image named {name}")))
    };
    let (w, h) = (f64::from(screen.width), f64::from(screen.height));
    let mut canvas = Pixmap::new(screen.width * screen.scale, screen.height * screen.scale)
        .ok_or_else(|| ArtError::Theme("the screen has no area".to_owned()))?;
    let background = theme.long("BackgroundStartColor", 0) as u32;
    canvas.fill(Color::from_rgba8(
        (background >> 16) as u8,
        (background >> 8) as u8,
        background as u8,
        255,
    ));

    // The watermark: `view_load`, `plugin.c:688-693`.
    let mark = find("watermark.png")?;
    let (ha, va) = (
        theme.double("WatermarkHorizontalAlignment", 1.0),
        theme.double("WatermarkVerticalAlignment", 0.5),
    );
    let mark_x = (w * ha - f64::from(mark.width()) * ha) as i64;
    let mark_y = (h * va - f64::from(mark.height()) * va) as i64;
    place(&mut canvas, mark, mark_x, mark_y, screen.scale);

    match scene {
        Scene::Ring { frame } => {
            // The throbber: `view_start_progress_animation`, `plugin.c:951-958`.
            let ring = find(&ring_frame_name(frame % RING_FRAMES))?;
            let x = (theme.double("HorizontalAlignment", 0.5) * w - f64::from(ring.width()) / 2.0)
                as i64;
            let y = (theme.double("VerticalAlignment", 0.5) * h - f64::from(ring.height()) / 2.0)
                as i64;
            place(&mut canvas, ring, x, y, screen.scale);
        }
        Scene::Password { bullets } => {
            // The dialog: `view_show_prompt`, with a box image.
            let (box_image, lock, entry, bullet) = (
                find("box.png")?,
                find("lock.png")?,
                find("entry.png")?,
                find("bullet.png")?,
            );
            let dha = theme.double("DialogHorizontalAlignment", 0.5);
            let dva = theme.double("DialogVerticalAlignment", 0.5);
            let box_x = ((w - f64::from(box_image.width())) * dha) as i64;
            let box_y = ((h - f64::from(box_image.height())) * dva) as i64;
            place(&mut canvas, box_image, box_x, box_y, screen.scale);
            let lock_x = box_x as f64
                + (f64::from(box_image.width()) - f64::from(lock.width() + entry.width())) / 2.0;
            let lock_y =
                box_y as f64 + (f64::from(box_image.height()) - f64::from(lock.height())) / 2.0;
            place(
                &mut canvas,
                lock,
                lock_x as i64,
                lock_y as i64,
                screen.scale,
            );
            let entry_x = lock_x as i64 + i64::from(lock.width());
            let entry_y = (box_y as f64
                + (f64::from(box_image.height()) - f64::from(entry.height())) / 2.0)
                as i64;
            place(&mut canvas, entry, entry_x, entry_y, screen.scale);
            // Bullets: `ply_entry_draw_area`.
            for index in 0..bullets {
                let x = entry_x as f64
                    + index as f64 * f64::from(bullet.width())
                    + f64::from(bullet.width()) / 2.0;
                let y = entry_y as f64 + f64::from(entry.height()) / 2.0
                    - f64::from(bullet.height()) / 2.0;
                place(&mut canvas, bullet, x as i64, y as i64, screen.scale);
            }
        }
        Scene::Progress { fraction } => {
            // The bar: `view_start_progress_animation`, `plugin.c:940-948`.
            let bar_w = theme.long("ProgressBarWidth", 400) as f64;
            let bar_h = theme.long("ProgressBarHeight", 5) as f64;
            let x = theme.double("ProgressBarHorizontalAlignment", 0.5) * (w - bar_w);
            let y = theme.double("ProgressBarVerticalAlignment", 0.5) * (h - bar_h);
            let track = theme.long("ProgressBarBackgroundColor", 0xffffff) as u32;
            let fill = theme.long("ProgressBarForegroundColor", 0) as u32;
            rectangle(&mut canvas, x, y, bar_w, bar_h, track, screen.scale);
            rectangle(
                &mut canvas,
                x,
                y,
                bar_w * fraction.clamp(0.0, 1.0),
                bar_h,
                fill,
                screen.scale,
            );
        }
    }
    Ok(canvas)
}

/// Draws a scale-1 image at logical `(x, y)`. At scale 2 it is enlarged with
/// bilinear filtering, as plymouth's pixel buffer interpolates an image whose
/// device scale is 1 onto a scale-2 display
/// (`ply_pixel_buffer_fill_with_argb32_data_at_opacity_with_clip_and_scale`).
fn place(canvas: &mut Pixmap, image: &Pixmap, x: i64, y: i64, scale: u32) {
    let scale = scale as f32;
    let quality = if scale == 1.0 {
        FilterQuality::Nearest
    } else {
        FilterQuality::Bilinear
    };
    canvas.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &PixmapPaint {
            quality,
            ..PixmapPaint::default()
        },
        Transform::from_row(scale, 0.0, 0.0, scale, x as f32 * scale, y as f32 * scale),
        None,
    );
}

fn rectangle(canvas: &mut Pixmap, x: f64, y: f64, width: f64, height: f64, rgb: u32, scale: u32) {
    let scale = f64::from(scale);
    let Some(rect) = Rect::from_xywh(
        (x * scale) as f32,
        (y * scale) as f32,
        (width * scale) as f32,
        (height * scale) as f32,
    ) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
    canvas.fill_rect(rect, &paint, Transform::identity(), None);
}

/// Cuts a centred `width` by `height` (device pixels) region out of `frame`.
pub fn crop_centre(frame: &Pixmap, width: u32, height: u32, centre_y: u32) -> Option<Pixmap> {
    let x = frame.width().saturating_sub(width) / 2;
    let y = centre_y.saturating_sub(height / 2);
    frame.clone_rect(tiny_skia::IntRect::from_xywh(
        x as i32, y as i32, width, height,
    )?)
}

/// Plymouth's 30 Hz in a GIF's hundredths of a second: 3, 3, 4, which
/// average 1/30 s.
pub const THIRTY_HZ: [u16; 3] = [3, 3, 4];

/// Reads a PNG (RGB or RGBA, eight bits) into a pixmap: for frames captured
/// from a real plymouthd.
pub fn decode_png(name: &str, bytes: &[u8]) -> Result<Pixmap, ArtError> {
    let failed = |reason: String| ArtError::Png {
        name: name.to_owned(),
        reason,
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .map_err(|error| failed(error.to_string()))?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| failed("too large".to_owned()))?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| failed(error.to_string()))?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err(failed("not eight bits".to_owned()));
    }
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => return Err(failed(format!("colour type {other:?}"))),
    };
    let mut pixmap =
        Pixmap::new(info.width, info.height).ok_or_else(|| failed("no area".to_owned()))?;
    for (pixel, source) in pixmap
        .pixels_mut()
        .iter_mut()
        .zip(buffer[..info.buffer_size()].chunks_exact(channels))
    {
        let alpha = if channels == 4 { source[3] } else { 255 };
        *pixel =
            tiny_skia::ColorU8::from_rgba(source[0], source[1], source[2], alpha).premultiply();
    }
    Ok(pixmap)
}

/// An animated GIF of `frames`, looping for ever, each shown for the next of
/// `delays` hundredths of a second in turn.
pub fn encode_gif(frames: &[Pixmap], delays: &[u16]) -> Result<Vec<u8>, ArtError> {
    if delays.is_empty() {
        return Err(ArtError::Gif("no frame delay".to_owned()));
    }
    let first = frames
        .first()
        .ok_or_else(|| ArtError::Gif("no frames".to_owned()))?;
    let (width, height) = (first.width(), first.height());
    let gif_side = |side: u32| {
        u16::try_from(side).map_err(|_| ArtError::Gif("the frame is too large".to_owned()))
    };
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, gif_side(width)?, gif_side(height)?, &[])
            .map_err(|error| ArtError::Gif(error.to_string()))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|error| ArtError::Gif(error.to_string()))?;
        for (index, frame) in frames.iter().enumerate() {
            if frame.width() != width || frame.height() != height {
                return Err(ArtError::Gif("the frames differ in size".to_owned()));
            }
            let mut rgba = straight_rgba(frame);
            let mut gif_frame =
                gif::Frame::from_rgba_speed(gif_side(width)?, gif_side(height)?, &mut rgba, 10);
            gif_frame.delay = delays[index % delays.len()];
            encoder
                .write_frame(&gif_frame)
                .map_err(|error| ArtError::Gif(error.to_string()))?;
        }
    }
    Ok(bytes)
}

/// Frames laid side by side, `columns` to a row, on the background colour.
pub fn strip(frames: &[Pixmap], columns: usize) -> Option<Pixmap> {
    let first = frames.first()?;
    let (cell_w, cell_h) = (first.width(), first.height());
    let columns = columns.max(1);
    let rows = frames.len().div_ceil(columns);
    let size = IntSize::from_wh(cell_w * columns as u32, cell_h * rows as u32)?;
    let mut sheet = Pixmap::new(size.width(), size.height())?;
    sheet.fill(Color::BLACK);
    for (index, frame) in frames.iter().enumerate() {
        let (column, row) = ((index % columns) as i32, (index / columns) as i32);
        sheet.draw_pixmap(
            column * cell_w as i32,
            row * cell_h as i32,
            frame.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    Some(sheet)
}

/// The ring's two ends at frame `frame`, for tests and the spec.
pub fn ring_ends_at(frame: usize) -> (f64, f64) {
    ring_ends((frame % RING_FRAMES) as f64 / RING_FRAMES as f64)
}

/// Degrees in a turn, for callers comparing angles.
pub const TURN: f64 = 360.0;
