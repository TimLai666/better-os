//! What a picture is, and how one is decoded: the one list the preview pane,
//! the large preview window and the thumbnails all ask (ticket 331,
//! `engineering/specs/files-preview-policy.md`, "Preview: pictures").
//!
//! A kind is decoded in one of three ways. Most are decoded here by `image`
//! inside the decoder's own limits; SVG is drawn by `resvg`; HEIF, AVIF and
//! camera RAW are handed to the thumbnailer the system installed for the type,
//! out of process, because their decoders are C libraries this project does not
//! link (and HEVC is patent-encumbered). Whatever decodes it, the picture comes
//! back shrunk to the size asked for, turned the way its EXIF orientation
//! says, as RGBA.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};

use crate::thumbnails::{THUMBNAILER_TIMEOUT, Thumbnailer, run_thumbnailer};
use crate::{CancelToken, PreviewLimits};

/// A kind of picture.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PictureKind {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Webp,
    Tiff,
    Ico,
    Svg,
    Heif,
    Avif,
    Raw,
}

/// How a kind is turned into pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decoding {
    /// `image`, in this process.
    InProcess(ImageFormat),
    /// `resvg`, in this process.
    Vector,
    /// The thumbnailer installed for the type, in its own process.
    Installed,
}

/// One row of the list.
#[derive(Clone, Copy, Debug)]
pub struct KindRow {
    pub kind: PictureKind,
    /// What the pane calls it.
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub mimes: &'static [&'static str],
    pub decoding: Decoding,
}

/// Every kind of picture Better Files knows. The only list there is.
pub const KINDS: &[KindRow] = &[
    KindRow {
        kind: PictureKind::Png,
        name: "PNG",
        extensions: &["png", "apng"],
        mimes: &["image/png", "image/apng", "image/vnd.mozilla.apng"],
        decoding: Decoding::InProcess(ImageFormat::Png),
    },
    KindRow {
        kind: PictureKind::Jpeg,
        name: "JPEG",
        extensions: &["jpg", "jpeg", "jpe", "jfif"],
        mimes: &["image/jpeg", "image/pjpeg"],
        decoding: Decoding::InProcess(ImageFormat::Jpeg),
    },
    KindRow {
        kind: PictureKind::Gif,
        name: "GIF",
        extensions: &["gif"],
        mimes: &["image/gif"],
        decoding: Decoding::InProcess(ImageFormat::Gif),
    },
    KindRow {
        kind: PictureKind::Bmp,
        name: "BMP",
        extensions: &["bmp", "dib"],
        mimes: &["image/bmp", "image/x-bmp", "image/x-ms-bmp"],
        decoding: Decoding::InProcess(ImageFormat::Bmp),
    },
    KindRow {
        kind: PictureKind::Webp,
        name: "WebP",
        extensions: &["webp"],
        mimes: &["image/webp"],
        decoding: Decoding::InProcess(ImageFormat::WebP),
    },
    KindRow {
        kind: PictureKind::Tiff,
        name: "TIFF",
        extensions: &["tif", "tiff"],
        mimes: &["image/tiff"],
        decoding: Decoding::InProcess(ImageFormat::Tiff),
    },
    KindRow {
        kind: PictureKind::Ico,
        name: "ICO",
        extensions: &["ico"],
        mimes: &["image/vnd.microsoft.icon", "image/x-icon", "image/ico"],
        decoding: Decoding::InProcess(ImageFormat::Ico),
    },
    KindRow {
        kind: PictureKind::Svg,
        name: "SVG",
        extensions: &["svg"],
        mimes: &["image/svg+xml"],
        decoding: Decoding::Vector,
    },
    KindRow {
        kind: PictureKind::Heif,
        name: "HEIF",
        extensions: &["heic", "heif", "hif"],
        mimes: &[
            "image/heic",
            "image/heif",
            "image/heic-sequence",
            "image/heif-sequence",
        ],
        decoding: Decoding::Installed,
    },
    KindRow {
        kind: PictureKind::Avif,
        name: "AVIF",
        extensions: &["avif"],
        mimes: &["image/avif"],
        decoding: Decoding::Installed,
    },
    KindRow {
        kind: PictureKind::Raw,
        name: "RAW",
        extensions: &[
            "dng", "nef", "nrw", "cr2", "cr3", "crw", "arw", "srf", "sr2", "orf", "rw2", "raf",
            "pef", "srw", "x3f", "erf", "kdc", "dcr", "mrw", "raw",
        ],
        mimes: &[
            "image/x-adobe-dng",
            "image/x-nikon-nef",
            "image/x-nikon-nrw",
            "image/x-canon-cr2",
            "image/x-canon-cr3",
            "image/x-canon-crw",
            "image/x-sony-arw",
            "image/x-sony-srf",
            "image/x-sony-sr2",
            "image/x-olympus-orf",
            "image/x-panasonic-rw2",
            "image/x-panasonic-raw",
            "image/x-fuji-raf",
            "image/x-pentax-pef",
            "image/x-samsung-srw",
            "image/x-sigma-x3f",
            "image/x-epson-erf",
            "image/x-kodak-kdc",
            "image/x-kodak-dcr",
            "image/x-minolta-mrw",
        ],
        decoding: Decoding::Installed,
    },
];

impl PictureKind {
    pub fn row(self) -> &'static KindRow {
        KINDS
            .iter()
            .find(|row| row.kind == self)
            .expect("every kind has a row")
    }

    pub fn name(self) -> &'static str {
        self.row().name
    }

    pub fn decoding(self) -> Decoding {
        self.row().decoding
    }

    /// Whether the window's own image loader (GPUI's `img`) draws this kind
    /// from its file: the formats GPUI compiles in. The large preview window
    /// keeps zooming such a file sharply and animates a GIF; everything else
    /// it shows from [`decode`].
    pub fn window_can_draw(self) -> bool {
        matches!(
            self,
            PictureKind::Png
                | PictureKind::Jpeg
                | PictureKind::Gif
                | PictureKind::Bmp
                | PictureKind::Webp
                | PictureKind::Tiff
                | PictureKind::Ico
                | PictureKind::Svg
        )
    }
}

/// What kind of picture a file is: by its extension first, then by the type
/// the listing resolved. `None` for a file that is not a picture this build
/// knows (an `image/*` type outside the list included; see
/// [`is_other_picture`]).
pub fn kind_of(path: &Path, mime: Option<&str>) -> Option<PictureKind> {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !extension.is_empty()
        && let Some(row) = KINDS
            .iter()
            .find(|row| row.extensions.contains(&extension.as_str()))
    {
        return Some(row.kind);
    }
    let mime = mime?.trim().to_ascii_lowercase();
    KINDS
        .iter()
        .find(|row| row.mimes.contains(&mime.as_str()))
        .map(|row| row.kind)
}

/// Whether a file the list does not know is still a picture by its type
/// (`image/x-xcf`, `image/jxl`…): one the pane says it cannot show, rather
/// than one it has nothing to say about.
pub fn is_other_picture(path: &Path, mime: Option<&str>) -> bool {
    kind_of(path, mime).is_none()
        && mime.is_some_and(|mime| {
            mime.split('/')
                .next()
                .is_some_and(|top| top.eq_ignore_ascii_case("image"))
        })
}

/// Whether the window's own image loader shows this file as it should be
/// seen: a kind GPUI decodes, stored upright. GPUI does not read EXIF, so a
/// phone photo stored on its side is shown from [`decode`] instead. Reads the
/// header only.
pub fn window_draws_as_stored(path: &Path, kind: PictureKind) -> bool {
    if !kind.window_can_draw() {
        return false;
    }
    let Decoding::InProcess(stored) = kind.decoding() else {
        // SVG has no orientation.
        return true;
    };
    let format = match sniff(path) {
        Ok(Some(Sniffed::Raster(format))) => format,
        Ok(Some(Sniffed::Heif(_))) => return false,
        _ => stored,
    };
    let Ok(file) = File::open(path) else {
        return true;
    };
    ImageReader::with_format(BufReader::new(file), format)
        .into_decoder()
        .and_then(|mut decoder| decoder.orientation())
        .map_or(true, |orientation| {
            orientation == image::metadata::Orientation::NoTransforms
        })
}

/// A decoded picture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decoded {
    /// Shrunk to fit the edge asked for, turned upright.
    pub image: RgbaImage,
    /// The picture's own size as it is seen (after its orientation), or
    /// `None` when only a thumbnailer's smaller copy was read.
    pub source_size: Option<(u32, u32)>,
    /// What decoded it, by the content where the content said.
    pub format: &'static str,
    /// True for a drawing with no size of its own worth keeping (SVG).
    pub scalable: bool,
}

/// Why a picture was not decoded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PictureError {
    Cancelled,
    /// Over a byte limit; `limit` is the one that stopped it.
    TooLarge {
        limit: u64,
        actual: u64,
    },
    /// More pixels than the limit, by the picture's own header.
    TooManyPixels {
        limit: u64,
        actual: u64,
    },
    /// The decoder ran and refused, in its own words.
    Failed(String),
    Unreadable(String),
    /// Nothing on this computer decodes this kind.
    Unavailable,
}

/// Decodes `path` as a picture of `kind`, at most `edge` pixels on its longer
/// side, within `limits`. `programs` are the installed thumbnailers, for the
/// kinds decoded out of process. Checks `cancel` between steps and while a
/// thumbnailer runs.
pub fn decode(
    path: &Path,
    kind: PictureKind,
    edge: u32,
    limits: &PreviewLimits,
    programs: &[Thumbnailer],
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    let edge = edge.max(1);
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    // The content decides where it can: a `.jpg` that is really a HEIC goes
    // to the HEIF thumbnailer, a `.png` that is really a JPEG decodes as one.
    let sniffed = sniff(path).map_err(|error| PictureError::Unreadable(error.to_string()))?;
    let decoding = match (kind.decoding(), sniffed) {
        (_, Some(Sniffed::Raster(format))) if kind.decoding() != Decoding::Installed => {
            Decoding::InProcess(format)
        }
        (Decoding::InProcess(_), Some(Sniffed::Heif(found))) => {
            return installed(path, found, edge, limits, programs, cancel);
        }
        (decoding, _) => decoding,
    };
    match decoding {
        Decoding::InProcess(format) => raster(path, format, edge, limits, cancel),
        Decoding::Vector => vector(path, edge, limits, cancel),
        Decoding::Installed => installed(path, kind, edge, limits, programs, cancel),
    }
}

enum Sniffed {
    Raster(ImageFormat),
    Heif(PictureKind),
}

/// The file's first bytes: a raster format `image` knows, or an ISO media
/// file branded as HEIF or AVIF.
fn sniff(path: &Path) -> std::io::Result<Option<Sniffed>> {
    let mut head = [0u8; 32];
    let mut file = File::open(path)?;
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..])? {
            0 => break,
            n => read += n,
        }
    }
    let head = &head[..read];
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Ok(Some(Sniffed::Heif(PictureKind::Avif)));
        }
        if [
            b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1",
        ]
        .iter()
        .any(|known| brand == *known)
        {
            return Ok(Some(Sniffed::Heif(PictureKind::Heif)));
        }
    }
    Ok(image::guess_format(head).ok().and_then(|format| {
        KINDS
            .iter()
            .any(|row| row.decoding == Decoding::InProcess(format))
            .then_some(Sniffed::Raster(format))
    }))
}

fn decoder_limits(limits: &PreviewLimits) -> Limits {
    let side = limits.max_image_pixels.min(u64::from(u32::MAX)) as u32;
    let mut decoder_limits = Limits::default();
    decoder_limits.max_image_width = Some(side);
    decoder_limits.max_image_height = Some(side);
    decoder_limits.max_alloc = Some(limits.max_decode_bytes);
    decoder_limits
}

fn raster(
    path: &Path,
    format: ImageFormat,
    edge: u32,
    limits: &PreviewLimits,
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    let open = || {
        File::open(path)
            .map(BufReader::new)
            .map_err(|error| PictureError::Unreadable(error.to_string()))
    };
    // The header first: an image whose own header says it is too big is
    // refused before a single pixel is allocated.
    let (width, height) = ImageReader::with_format(open()?, format)
        .into_dimensions()
        .map_err(|error| failure(&error, limits.max_decode_bytes))?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > limits.max_image_pixels {
        return Err(PictureError::TooManyPixels {
            limit: limits.max_image_pixels,
            actual: pixels,
        });
    }
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    let mut reader = ImageReader::with_format(open()?, format);
    reader.limits(decoder_limits(limits));
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| failure(&error, limits.max_decode_bytes))?;
    // A file whose orientation cannot be read is shown as it is stored.
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let full = DynamicImage::from_decoder(decoder)
        .map_err(|error| failure(&error, limits.max_decode_bytes))?;
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    // Shrunk before it is turned: turning a 50-megapixel photo would copy it.
    let mut small = shrink(full, edge);
    small.apply_orientation(orientation);
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    let turned = matches!(
        orientation,
        image::metadata::Orientation::Rotate90
            | image::metadata::Orientation::Rotate270
            | image::metadata::Orientation::Rotate90FlipH
            | image::metadata::Orientation::Rotate270FlipH
    );
    Ok(Decoded {
        image: small.to_rgba8(),
        source_size: Some(if turned {
            (height, width)
        } else {
            (width, height)
        }),
        format: format_name(format),
        scalable: false,
    })
}

/// Fits `image` inside `edge` × `edge`, never enlarging it. A picture many
/// times larger is first sampled down cheaply to twice the size and then
/// filtered, which is fast and does not alias.
pub fn shrink(image: DynamicImage, edge: u32) -> DynamicImage {
    if image.width() <= edge && image.height() <= edge {
        return image;
    }
    let image = if image.width() > edge * 2 || image.height() > edge * 2 {
        image.thumbnail(edge * 2, edge * 2)
    } else {
        image
    };
    image.resize(edge, edge, FilterType::Triangle)
}

fn vector(
    path: &Path,
    edge: u32,
    limits: &PreviewLimits,
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).map_err(|error| PictureError::Unreadable(error.to_string()))?;
    if data.len() as u64 > limits.max_source_bytes {
        return Err(PictureError::TooLarge {
            limit: limits.max_source_bytes,
            actual: data.len() as u64,
        });
    }
    // Nothing an SVG names outside itself is fetched: no file beside it, no
    // embedded raster it would hand to another decoder.
    let options = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(&data, &options)
        .map_err(|error| PictureError::Failed(error.to_string()))?;
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    let size = tree.size();
    let longest = size.width().max(size.height());
    if !longest.is_finite() || longest <= 0.0 {
        return Err(PictureError::Failed("the drawing has no size".to_string()));
    }
    let scale = edge as f32 / longest;
    let width = ((size.width() * scale).round() as u32).clamp(1, edge);
    let height = ((size.height() * scale).round() as u32).clamp(1, edge);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| PictureError::Failed("the drawing has no size".to_string()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let image = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| PictureError::Failed("the drawing has no size".to_string()))?;
    Ok(Decoded {
        image,
        source_size: Some((
            size.width().round().max(1.0) as u32,
            size.height().round().max(1.0) as u32,
        )),
        format: "SVG",
        scalable: true,
    })
}

/// The thumbnailer installed for `kind`, by the types it says it takes.
pub fn program_for(kind: PictureKind, programs: &[Thumbnailer]) -> Option<&Thumbnailer> {
    let row = kind.row();
    programs.iter().find(|program| {
        program
            .mime_types
            .iter()
            .any(|mime| row.mimes.contains(&mime.as_str()))
    })
}

fn installed(
    path: &Path,
    kind: PictureKind,
    edge: u32,
    limits: &PreviewLimits,
    programs: &[Thumbnailer],
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    let program = program_for(kind, programs).ok_or(PictureError::Unavailable)?;
    let output = run_thumbnailer(program, path, edge, THUMBNAILER_TIMEOUT, Some(cancel));
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    let Some((_folder, png)) = output else {
        return Err(PictureError::Failed(format!(
            "{} did not make a picture",
            program
                .exec
                .first()
                .map_or("the thumbnailer", String::as_str)
        )));
    };
    // The thumbnailer's picture is decoded like any other file, and the
    // picture's own size is not claimed from it.
    let mut decoded = raster(&png, ImageFormat::Png, edge, limits, cancel)?;
    decoded.source_size = None;
    decoded.format = kind.name();
    Ok(decoded)
}

fn failure(error: &image::ImageError, limit: u64) -> PictureError {
    match error {
        image::ImageError::Limits(_) => PictureError::TooLarge {
            limit,
            actual: limit,
        },
        // A file that ends early is a broken picture; any other failure to
        // read is the file, not its content.
        image::ImageError::IoError(io) if io.kind() != std::io::ErrorKind::UnexpectedEof => {
            PictureError::Unreadable(io.to_string())
        }
        other => PictureError::Failed(other.to_string()),
    }
}

fn format_name(format: ImageFormat) -> &'static str {
    KINDS
        .iter()
        .find(|row| row.decoding == Decoding::InProcess(format))
        .map_or("image", |row| row.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_one_row_and_no_extension_or_type_is_in_two() {
        let mut extensions = std::collections::HashSet::new();
        let mut mimes = std::collections::HashSet::new();
        for row in KINDS {
            assert_eq!(row.kind.row().name, row.name);
            for extension in row.extensions {
                assert!(extensions.insert(*extension), "{extension} twice");
                assert_eq!(*extension, extension.to_ascii_lowercase());
            }
            for mime in row.mimes {
                assert!(mimes.insert(*mime), "{mime} twice");
            }
        }
    }

    #[test]
    fn a_file_is_a_picture_by_its_extension_then_its_type() {
        let p = Path::new;
        assert_eq!(kind_of(p("/a/IMG_0001.JPG"), None), Some(PictureKind::Jpeg));
        assert_eq!(kind_of(p("/a/x.heic"), None), Some(PictureKind::Heif));
        assert_eq!(kind_of(p("/a/x.CR3"), None), Some(PictureKind::Raw));
        assert_eq!(
            kind_of(p("/a/noext"), Some("image/webp")),
            Some(PictureKind::Webp)
        );
        assert_eq!(kind_of(p("/a/notes.txt"), Some("text/plain")), None);
        assert_eq!(kind_of(p("/a/x.xcf"), Some("image/x-xcf")), None);
        assert!(is_other_picture(p("/a/x.xcf"), Some("image/x-xcf")));
        assert!(!is_other_picture(p("/a/x.png"), Some("image/png")));
        assert!(!is_other_picture(p("/a/x.txt"), Some("text/plain")));
    }
}
