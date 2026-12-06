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

    /// Whether the window's own image loader (GPUI's `img`) may draw this
    /// kind from its file: raster formats GPUI compiles in. The large preview
    /// window keeps zooming such a file sharply and animates a GIF;
    /// everything else it shows from [`decode`]. SVG is not one: GPUI's own
    /// usvg would unpack an SVGZ and build every `<use>` without the limits
    /// [`decode`] applies.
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
/// seen and within the limits: a kind GPUI decodes, stored upright, with no
/// more pixels than `limits` allow (GPUI decodes with no limit of its own).
/// GPUI does not read EXIF, so a phone photo stored on its side is shown
/// from [`decode`] instead, as is anything over the limit, which [`decode`]
/// then refuses in words. Reads the header only.
pub fn window_draws_as_stored(path: &Path, kind: PictureKind, limits: &PreviewLimits) -> bool {
    if !kind.window_can_draw() {
        return false;
    }
    let Decoding::InProcess(stored) = kind.decoding() else {
        return false;
    };
    let format = match sniff(path) {
        Ok(Some(Sniffed::Raster(format))) => format,
        Ok(Some(Sniffed::Heif(_))) => return false,
        _ => stored,
    };
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(mut decoder) = ImageReader::with_format(BufReader::new(file), format).into_decoder()
    else {
        return false;
    };
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > limits.max_image_pixels {
        return false;
    }
    // GPUI decodes every frame of an animation at full size and keeps them
    // all: the whole animation must fit what one decode may allocate.
    let frames = match format {
        ImageFormat::Gif | ImageFormat::WebP => match animation_frames(path, format) {
            Some(frames) => frames,
            None => return false,
        },
        _ => 1,
    };
    if u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4)
        .saturating_mul(frames)
        > limits.max_decode_bytes
    {
        return false;
    }
    decoder
        .orientation()
        .is_ok_and(|orientation| orientation == image::metadata::Orientation::NoTransforms)
}

/// How many frames a GIF or WebP holds, counted from its block and chunk
/// headers without decoding a pixel; `None` for a file that does not read as
/// one. A WebP without animation is one frame.
pub fn animation_frames(path: &Path, format: ImageFormat) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    match format {
        ImageFormat::Gif => gif_frames(&bytes),
        ImageFormat::WebP => webp_frames(&bytes),
        _ => Some(1),
    }
}

fn gif_frames(bytes: &[u8]) -> Option<u64> {
    let mut at = 6usize;
    let flags = *bytes.get(at + 4)?;
    at += 7;
    if flags & 0x80 != 0 {
        at += 3 * (1usize << ((flags & 0x07) + 1));
    }
    // Data sub-blocks: a length byte, that many bytes, until a zero length.
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let length = *bytes.get(at)? as usize;
            at += 1;
            if length == 0 {
                return Some(at);
            }
            at += length;
        }
    };
    let mut frames = 0u64;
    loop {
        match *bytes.get(at)? {
            0x3B => return Some(frames),
            0x21 => at = skip_blocks(at + 2)?,
            0x2C => {
                let flags = *bytes.get(at + 9)?;
                at += 10;
                if flags & 0x80 != 0 {
                    at += 3 * (1usize << ((flags & 0x07) + 1));
                }
                at = skip_blocks(at + 1)?;
                frames += 1;
            }
            _ => return None,
        }
    }
}

fn webp_frames(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let mut at = 12usize;
    let mut frames = 0u64;
    while at + 8 <= bytes.len() {
        let kind = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        if kind == b"ANMF" {
            frames += 1;
        }
        // Chunks are padded to an even length.
        at = at
            .checked_add(8)?
            .checked_add(size)?
            .checked_add(size & 1)?;
    }
    Some(frames.max(1))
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
    /// The decoder would need more memory than `limit` bytes.
    NeedsMoreMemory {
        limit: u64,
    },
    /// A compressed drawing that unpacks to more than `limit` bytes. How
    /// much more is not known: unpacking stopped at the limit.
    TooLargeUnpacked {
        limit: u64,
    },
    /// A drawing with more elements, or more drawing work, than a preview
    /// may spend.
    TooComplex,
    /// The decoder ran and refused, in its own words.
    Failed(String),
    Unreadable(String),
    /// Nothing on this computer decodes this kind.
    Unavailable,
    /// The kind is decoded by an installed thumbnailer, which runs only in a
    /// sandbox, and the sandbox (bubblewrap) cannot be started.
    NoSandbox(String),
    /// The program decoding it (a thumbnailer, the drawing helper) ran past
    /// its time or was ended by a limit before it answered: not the file's
    /// fault as far as anyone knows, so it is tried again next time and no
    /// fail marker is left.
    Stopped(String),
}

impl PictureError {
    /// What the preview says for this refusal; `None` for a cancelled one,
    /// which says nothing. The one mapping the pane and the large preview
    /// window share.
    pub fn degrade_reason(self) -> Option<crate::DegradeReason> {
        use crate::DegradeReason as R;
        Some(match self {
            PictureError::Cancelled => return None,
            PictureError::TooLarge { limit, actual } => R::TooLarge { limit, actual },
            PictureError::TooManyPixels { limit, actual } => R::TooManyPixels { limit, actual },
            PictureError::NeedsMoreMemory { limit } => R::NeedsMoreMemory { limit },
            PictureError::TooLargeUnpacked { limit } => R::TooLargeUnpacked { limit },
            PictureError::TooComplex => R::TooComplex,
            PictureError::Failed(message) => R::DecodeFailed(message),
            PictureError::Unreadable(message) => R::Unreadable(message),
            PictureError::Unavailable => R::UnsupportedPicture,
            PictureError::NoSandbox(reason) => R::NoSandbox(reason),
            PictureError::Stopped(reason) => R::Stopped(reason),
        })
    }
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
    // The allocation limit, checked here: a decoder taken with
    // `into_decoder` applies only the limits it checks itself, and
    // `from_decoder` allocates the whole picture without asking.
    if decoder.total_bytes() > limits.max_decode_bytes {
        return Err(PictureError::NeedsMoreMemory {
            limit: limits.max_decode_bytes,
        });
    }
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

/// A drawing, drawn out of process ([`crate::svg`]).
fn vector(
    path: &Path,
    edge: u32,
    limits: &PreviewLimits,
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    crate::svg::draw(path, edge, limits, cancel)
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
    let png = match run_thumbnailer(program, path, edge, THUMBNAILER_TIMEOUT, Some(cancel)) {
        Ok(made) => made,
        Err(crate::sandbox::RunError::Cancelled) => return Err(PictureError::Cancelled),
        Err(crate::sandbox::RunError::TimedOut) => {
            return Err(PictureError::Stopped(format!(
                "{} ran past its time",
                program
                    .exec
                    .first()
                    .map_or("the thumbnailer", String::as_str)
            )));
        }
        Err(crate::sandbox::RunError::NoSandbox(reason)) => {
            return Err(PictureError::NoSandbox(reason));
        }
        Err(crate::sandbox::RunError::Failed) => {
            return Err(PictureError::Failed(format!(
                "{} did not make a picture",
                program
                    .exec
                    .first()
                    .map_or("the thumbnailer", String::as_str)
            )));
        }
    };
    let (_folder, png) = png;
    // The thumbnailer's picture is decoded like any other file, and the
    // picture's own size is not claimed from it.
    let mut decoded = raster(&png, ImageFormat::Png, edge, limits, cancel)?;
    decoded.source_size = None;
    decoded.format = kind.name();
    Ok(decoded)
}

fn failure(error: &image::ImageError, limit: u64) -> PictureError {
    match error {
        // The decoder does not say how much it wanted, so the refusal says
        // only what was allowed.
        image::ImageError::Limits(_) => PictureError::NeedsMoreMemory { limit },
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
