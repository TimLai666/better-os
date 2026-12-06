//! The Better OS boot splash's images, made from their sources, and preview
//! frames drawn with plymouth two-step's own layout rules
//! (`engineering/specs/boot-splash.md`, `design/boot-splash/`).
//!
//! There are three design directions ([`DIRECTIONS`], in [`directions`]);
//! the package carries the one `packaging/boot-splash/directions/DEFAULT`
//! names. Each is a theme file in `packaging/boot-splash/directions/` and a
//! set of images made here: the shared stills are
//! `packaging/boot-splash/art/*.svg`, and each direction's mark and its 60
//! animation frames are a formula ([`directions::Direction::mark_body`]).
//! `packaging/build-deb.sh` runs this crate's binary to write them into the
//! package. The output depends on nothing but this source: no image has
//! text (the wordmark is drawn as strokes), so no installed font is read,
//! and the PNG encoder writes no time or metadata.
//!
//! The previews are this tool's composition, not plymouth's: they place the
//! images where two-step 24.004.60 places them and scale them as its pixel
//! buffer does at a device scale of 2, but they draw no text.

pub mod directions;

use std::collections::BTreeMap;
use std::fmt;

pub use directions::{DIRECTIONS, Direction, Layout, Motion, Place};
use resvg::tiny_skia::{
    self, Color, FilterQuality, IntSize, Paint, Pixmap, PixmapPaint, Rect, Transform,
};
use resvg::usvg;

/// The theme's name: the directory under `/usr/share/plymouth/themes` and
/// the `.plymouth` file's base name, which the initramfs hook requires to
/// match (`/usr/share/initramfs-tools/hooks/plymouth`, `THEME_NAME`).
pub const THEME_NAME: &str = "better-os";

/// Frames in one loop. Two-step's throbber shows frame
/// `n * (t mod 2 s) / 2 s` on a 30 Hz timer (`ply-throbber.c:53-58` and
/// `animate_at_time`), so 60 frames give every tick its own frame.
pub const FRAMES: usize = 60;
/// The throbber's loop, fixed in plymouth (`THROBBER_DURATION`, 2.0 s).
pub const LOOP_SECONDS: f64 = 2.0;

/// The wordmark "Better OS", drawn as strokes (no font ships).
pub const WORDMARK_SVG: &str = include_str!("../../../packaging/boot-splash/art/wordmark.svg");

/// The images every direction shares, and where each comes from. Two-step
/// looks every one of these names up in `ImageDir` (`plugin.c:1191-1217`,
/// `ply-entry.c:87-92`, `ply-capslock-icon.c:65`). There is no `box.png`:
/// the password field stands on the background without a card
/// (`view_show_prompt` places the padlock and the field without one).
pub const STILLS: [(&str, &str); 4] = [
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
        "capslock.png",
        include_str!("../../../packaging/boot-splash/art/capslock.svg"),
    ),
];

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

/// The name of the direction the package carries, in the one file
/// `packaging/build-deb.sh` and this crate read.
pub const DEFAULT_FILE: &str = include_str!("../../../packaging/boot-splash/directions/DEFAULT");

/// The direction named `name`.
pub fn direction(name: &str) -> Option<&'static Direction> {
    DIRECTIONS.iter().find(|direction| direction.name == name)
}

/// The direction the package carries. A test holds `DEFAULT` to a known
/// direction.
pub fn default_direction() -> &'static Direction {
    direction(DEFAULT_FILE.trim())
        .expect("packaging/boot-splash/directions/DEFAULT names a direction")
}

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

    pub fn double(&self, key: &str, default: f64) -> f64 {
        self.value("two-step", key)
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    }

    pub fn long(&self, key: &str, default: i64) -> i64 {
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

impl Direction {
    pub fn theme(&self) -> Result<Theme, ArtError> {
        Theme::parse(self.theme_file)
    }

    /// The flat colour under the mark, as `#rrggbb`: the theme's background,
    /// which must be one colour (a test holds it).
    pub fn background(&self) -> Result<String, ArtError> {
        let value = self.theme()?.long("BackgroundStartColor", 0);
        Ok(format!("#{:06x}", value & 0xff_ffff))
    }
}

/// `throbber-0001.png` and on: two-step loads every `throbber-*.png` in
/// version order (`ply-throbber.c`, `scandir` with `versionsort`).
pub fn frame_name(frame: usize) -> String {
    format!("throbber-{:04}.png", frame + 1)
}

/// The moment of the loop frame `frame` shows, in `[0, 1)`.
pub fn frame_time(frame: usize) -> f64 {
    (frame % FRAMES) as f64 / FRAMES as f64
}

fn column_svg(direction: &Direction, body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">{body}</svg>"#,
        w = direction.layout.width,
        h = direction.layout.height,
    )
}

/// One frame of `direction`'s animation as SVG: the mark's box covered with
/// the background colour, then the mark at that moment. Nothing else in the
/// column is drawn, so messages and the wordmark show through.
pub fn frame_svg(direction: &Direction, frame: usize) -> Result<String, ArtError> {
    let mark = direction.layout.mark;
    let cover = format!(
        r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{fill}"/>"#,
        x = mark.x,
        y = mark.y,
        w = mark.width,
        h = mark.height,
        fill = direction.background()?,
    );
    Ok(column_svg(
        direction,
        &format!("{cover}{}", direction.mark_group(Some(frame_time(frame)))),
    ))
}

fn parse_svg(name: &str, svg: &str) -> Result<usvg::Tree, ArtError> {
    usvg::Tree::from_str(svg, &usvg::Options::default()).map_err(|error| ArtError::Svg {
        name: name.to_owned(),
        reason: error.to_string(),
    })
}

fn blank(name: &str, width: u32, height: u32) -> Result<Pixmap, ArtError> {
    Pixmap::new(width, height).ok_or_else(|| ArtError::Svg {
        name: name.to_owned(),
        reason: "it has no area".to_owned(),
    })
}

fn render_svg(name: &str, svg: &str) -> Result<Pixmap, ArtError> {
    let tree = parse_svg(name, svg)?;
    let size = tree.size().to_int_size();
    let mut pixmap = blank(name, size.width(), size.height())?;
    resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// The watermark: the still mark and the wordmark in a clear column the size
/// of every frame.
pub fn watermark(direction: &Direction) -> Result<Pixmap, ArtError> {
    let word = direction.layout.wordmark;
    let grid = directions::WORDMARK_GRID;
    let inner = WORDMARK_SVG
        .split_once('>')
        .and_then(|(_, rest)| rest.rsplit_once("</svg>"))
        .map(|(inner, _)| inner)
        .ok_or_else(|| ArtError::Svg {
            name: "wordmark.svg".to_owned(),
            reason: "it is not one <svg> element".to_owned(),
        })?;
    let body = format!(
        r#"{mark}<g opacity="{opacity}" transform="translate({x} {y}) scale({sx} {sy})">{inner}</g>"#,
        mark = direction.mark_group(None),
        opacity = direction.layout.wordmark_opacity,
        x = word.x,
        y = word.y,
        sx = word.width / grid.0,
        sy = word.height / grid.1,
    );
    render_svg("watermark.png", &column_svg(direction, &body))
}

/// Every image `direction`'s theme directory holds, in file name order.
pub fn theme_images(direction: &Direction) -> Result<Vec<Image>, ArtError> {
    let mut images = vec![Image {
        name: "watermark.png".to_owned(),
        pixmap: watermark(direction)?,
    }];
    for (name, svg) in STILLS {
        images.push(Image {
            name: name.to_owned(),
            pixmap: render_svg(name, svg)?,
        });
    }
    for frame in 0..FRAMES {
        let name = frame_name(frame);
        let pixmap = render_svg(&name, &frame_svg(direction, frame)?)?;
        images.push(Image { name, pixmap });
    }
    images.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(images)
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

/// What a preview frame shows.
#[derive(Clone, Copy, Debug)]
pub enum Scene {
    /// Booting, shutting down, or restarting, at animation frame `frame`.
    Animation { frame: usize },
    /// The disk password prompt with `bullets` characters typed.
    Password { bullets: usize },
    /// An update, upgrade, or reset at `fraction` done.
    Progress { fraction: f64 },
}

/// A screen of `width` by `height` logical pixels at device scale `scale`.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub scale: u32,
}

fn rgb(value: i64) -> (u8, u8, u8) {
    let value = value as u32;
    ((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// The splash of `direction` as two-step would lay it out on `screen`,
/// without the text.
pub fn compose(
    direction: &Direction,
    scene: Scene,
    screen: Screen,
    images: &[Image],
) -> Result<Pixmap, ArtError> {
    let theme = direction.theme()?;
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
    // The background: the theme's two colours top to bottom, then
    // background.png scaled to the screen over them (`view_load`).
    let (top, bottom) = (
        rgb(theme.long("BackgroundStartColor", 0)),
        rgb(theme.long("BackgroundEndColor", 0)),
    );
    let rows = canvas.height();
    for row in 0..rows {
        let f = f64::from(row) / f64::from(rows.max(1));
        let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * f) as u8;
        let mut paint = Paint::default();
        paint.set_color_rgba8(
            mix(top.0, bottom.0),
            mix(top.1, bottom.1),
            mix(top.2, bottom.2),
            255,
        );
        if let Some(rect) = Rect::from_xywh(0.0, row as f32, canvas.width() as f32, 1.0) {
            canvas.fill_rect(rect, &paint, Transform::identity(), None);
        }
    }
    if let Ok(background) = find("background.png") {
        canvas.draw_pixmap(
            0,
            0,
            background.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            },
            Transform::from_scale(
                canvas.width() as f32 / background.width() as f32,
                canvas.height() as f32 / background.height() as f32,
            ),
            None,
        );
    }

    // The watermark (`plugin.c:688-693`).
    let mark = find("watermark.png")?;
    let (ha, va) = (
        theme.double("WatermarkHorizontalAlignment", 1.0),
        theme.double("WatermarkVerticalAlignment", 0.5),
    );
    let mark_x = (w * ha - f64::from(mark.width()) * ha) as i64;
    let mark_y = (h * va - f64::from(mark.height()) * va) as i64;
    place(&mut canvas, mark, mark_x, mark_y, screen.scale);

    match scene {
        Scene::Animation { frame } => {
            // The throbber (`plugin.c:951-958`).
            let image = find(&frame_name(frame % FRAMES))?;
            let x = (theme.double("HorizontalAlignment", 0.5) * w - f64::from(image.width()) / 2.0)
                as i64;
            let y = (theme.double("VerticalAlignment", 0.5) * h - f64::from(image.height()) / 2.0)
                as i64;
            place(&mut canvas, image, x, y, screen.scale);
        }
        Scene::Password { bullets } => {
            // The dialog without a box image (`view_show_prompt`): the
            // padlock and the field side by side, as one area.
            let (lock, entry, bullet) =
                (find("lock.png")?, find("entry.png")?, find("bullet.png")?);
            let dha = theme.double("DialogHorizontalAlignment", 0.5);
            let dva = theme.double("DialogVerticalAlignment", 0.5);
            let dialog_w = f64::from(lock.width() + entry.width());
            let dialog_h = f64::from(lock.height().max(entry.height()));
            let dialog_x = ((w - dialog_w) * dha) as i64;
            let dialog_y = ((h - dialog_h) * dva) as i64;
            let lock_y = dialog_y as f64 + (dialog_h - f64::from(lock.height())) / 2.0;
            place(&mut canvas, lock, dialog_x, lock_y as i64, screen.scale);
            let entry_x = dialog_x + i64::from(lock.width());
            let entry_y = (dialog_y as f64 + (dialog_h - f64::from(entry.height())) / 2.0) as i64;
            place(&mut canvas, entry, entry_x, entry_y, screen.scale);
            // Bullets (`ply_entry_draw_area`).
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
            // The bar (`plugin.c:940-948`).
            let bar_w = theme.long("ProgressBarWidth", 400) as f64;
            let bar_h = theme.long("ProgressBarHeight", 5) as f64;
            let x = theme.double("ProgressBarHorizontalAlignment", 0.5) * (w - bar_w);
            let y = theme.double("ProgressBarVerticalAlignment", 0.5) * (h - bar_h);
            let track = theme.long("ProgressBarBackgroundColor", 0xffffff);
            let fill = theme.long("ProgressBarForegroundColor", 0);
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

fn rectangle(
    canvas: &mut Pixmap,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    colour: i64,
    scale: u32,
) {
    let scale = f64::from(scale);
    let Some(rect) = Rect::from_xywh(
        (x * scale) as f32,
        (y * scale) as f32,
        (width * scale) as f32,
        (height * scale) as f32,
    ) else {
        return;
    };
    let (r, g, b) = rgb(colour);
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, 255);
    canvas.fill_rect(rect, &paint, Transform::identity(), None);
}

/// Cuts a `width` by `height` (device pixels) region centred across and on
/// `centre_y` out of `frame`.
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

/// Pictures laid side by side, `columns` to a row, on black.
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

/// Renders any SVG at `scale` (a design aid: `better-boot-splash-art svg`).
pub fn render_scaled(svg: &str, scale: f32) -> Result<Pixmap, ArtError> {
    let tree = parse_svg("svg", svg)?;
    let size = tree.size();
    let mut pixmap = blank(
        "svg",
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}
