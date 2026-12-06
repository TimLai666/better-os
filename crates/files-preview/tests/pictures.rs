//! Pictures in the preview (ticket 331): every kind the one list names, each
//! failure, and the rule that the pane, the large preview window and the
//! thumbnails share one list.
//!
//! Every picture is made here with `image`'s own encoders, so the repository
//! carries no photo of anyone. HEIF, AVIF and camera RAW are decoded by an
//! installed thumbnailer, which runs only in the bubblewrap sandbox; the
//! stand-in thumbnailer is `/bin/sh -c` with the script in its arguments
//! (never a file the test wrote), printing a checked-in 64 × 48 red PNG,
//! since the sandbox sees nothing of the repository. The tests that run one
//! need bubblewrap: a skip on a developer's machine without it, a failure
//! under CI (ticket 177).

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use app_catalog_core::MimeType;
use files_preview::picture::{self, Decoding, KINDS, PictureKind};
use files_preview::thumbnails::Thumbnailer;
use files_preview::viewer::{ViewKind, view_kind};
use files_preview::{
    CancelToken, DegradeReason, ImagePreview, ImageProvider, Preview, PreviewEngine, PreviewError,
    PreviewLimits, PreviewProvider, PreviewRequest, PreviewService,
};
use image::{ImageEncoder, Rgba, RgbaImage};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Left half red, right half blue: which way it ends up shows the
/// orientation.
fn halves(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _| {
        if x < width / 2 { Rgba(RED) } else { Rgba(BLUE) }
    })
}

fn encode(image: &RgbaImage, format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    match format {
        image::ImageFormat::Jpeg => {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95)
                .write_image(
                    &image::DynamicImage::ImageRgba8(image.clone()).to_rgb8(),
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .unwrap();
        }
        other => image
            .write_to(&mut bytes, other)
            .unwrap_or_else(|error| panic!("{other:?}: {error}")),
    }
    bytes.into_inner()
}

/// A JPEG with an EXIF APP1 segment carrying `orientation`, as a phone
/// writes it.
fn jpeg_with_orientation(image: &RgbaImage, orientation: u16) -> Vec<u8> {
    let plain = encode(image, image::ImageFormat::Jpeg);
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM\0\x2a\0\0\0\x08"); // big-endian, IFD at 8
    tiff.extend_from_slice(&1u16.to_be_bytes()); // one entry
    tiff.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_be_bytes()); // one value
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let mut out = plain[..2].to_vec(); // SOI
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&plain[2..]);
    out
}

fn pixel(preview: &ImagePreview, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * preview.width + x) * 4) as usize;
    preview.rgba[at..at + 4].try_into().unwrap()
}

fn near(actual: [u8; 4], expected: [u8; 4]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(a, e)| (i16::from(*a) - i16::from(e)).abs() < 40)
}

/// Drawings are drawn by a helper program; in this crate's tests it is the
/// crate's own stand-in for Better Files' programs.
fn use_test_helper() {
    files_preview::svg::set_helper(PathBuf::from(env!(
        "CARGO_BIN_EXE_files-preview-svg-helper"
    )));
}

fn preview_of(path: &Path, mime: Option<&str>, edge: u32) -> Result<Preview, PreviewError> {
    preview_with(path, mime, edge, Vec::new())
}

fn preview_with(
    path: &Path,
    mime: Option<&str>,
    edge: u32,
    programs: Vec<Thumbnailer>,
) -> Result<Preview, PreviewError> {
    let request = PreviewRequest::file(path)
        .with_mime(mime.and_then(MimeType::parse))
        .with_limits(PreviewLimits {
            thumbnail_edge: edge,
            ..PreviewLimits::default()
        });
    let provider = ImageProvider::new(programs);
    assert!(
        provider.handles(&request),
        "{} is a picture",
        path.display()
    );
    provider.generate(&request, &CancelToken::new())
}

fn image_of(path: &Path, mime: Option<&str>, edge: u32) -> ImagePreview {
    match preview_of(path, mime, edge) {
        Ok(Preview::Image(image)) => image,
        other => panic!("{}: expected a picture, got {other:?}", path.display()),
    }
}

/// The stand-in thumbnailer: prints a 64 × 48 red PNG where `%o` says,
/// after checking it can read `%i`, inside the sandbox.
fn fake_thumbnailer(mimes: &[&str]) -> Thumbnailer {
    let png = include_bytes!("fixtures/red-64x48.png");
    let escaped: String = png.iter().map(|byte| format!("\\{byte:03o}")).collect();
    Thumbnailer {
        try_exec: None,
        exec: vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("test -r \"$1\" || exit 9; printf '{escaped}' > \"$2\""),
            "thumbnailer".into(),
            "%i".into(),
            "%o".into(),
        ],
        mime_types: mimes.iter().map(|mime| mime.to_string()).collect(),
    }
}

fn hanging_thumbnailer(mimes: &[&str]) -> Thumbnailer {
    Thumbnailer {
        try_exec: None,
        exec: vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()],
        mime_types: mimes.iter().map(|mime| mime.to_string()).collect(),
    }
}

/// Whether bubblewrap can make a sandbox here; a skip on a developer's
/// machine without it, a failure under CI.
macro_rules! require_sandbox {
    () => {
        test_prerequisites::require!(
            "bwrap (bubblewrap) able to make a sandbox",
            files_preview::sandbox::usable(Path::new(files_preview::sandbox::BWRAP))
        )
    };
}

// --- Every kind ------------------------------------------------------------

#[test]
fn every_kind_decoded_in_process_shows_its_picture() {
    let dir = tempfile::tempdir().unwrap();
    let picture = halves(40, 20);
    for (name, format, label) in [
        ("a.png", image::ImageFormat::Png, "PNG"),
        ("a.jpg", image::ImageFormat::Jpeg, "JPEG"),
        ("a.bmp", image::ImageFormat::Bmp, "BMP"),
        ("a.webp", image::ImageFormat::WebP, "WebP"),
        ("a.tiff", image::ImageFormat::Tiff, "TIFF"),
        ("a.ico", image::ImageFormat::Ico, "ICO"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, encode(&picture, format)).unwrap();
        let image = image_of(&path, None, 512);
        assert_eq!(image.format, label, "{name}");
        assert_eq!(image.source_size, Some((40, 20)), "{name}");
        assert_eq!(
            (image.width, image.height),
            (40, 20),
            "{name}: never enlarged"
        );
        assert!(near(pixel(&image, 2, 10), RED), "{name}: left is red");
        assert!(near(pixel(&image, 37, 10), BLUE), "{name}: right is blue");
        assert!(!image.scalable);
    }
}

#[test]
fn an_animated_gif_shows_its_first_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("moving.gif");
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .unwrap();
        let frames =
            [RED, BLUE].map(|color| image::Frame::new(RgbaImage::from_pixel(16, 16, Rgba(color))));
        encoder.encode_frames(frames).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    let image = image_of(&path, Some("image/gif"), 512);
    assert_eq!(image.format, "GIF");
    assert!(
        near(pixel(&image, 8, 8), RED),
        "the first frame, not the last"
    );
    // The large preview window animates it from the file itself.
    assert_eq!(view_kind(&path, Some("image/gif")), ViewKind::Image);
    assert!(picture::window_draws_as_stored(
        &path,
        PictureKind::Gif,
        &PreviewLimits::default()
    ));
}

#[test]
fn an_svg_is_drawn_to_fill_the_size_asked_for_and_fetches_nothing() {
    use_test_helper();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mark.svg");
    let secret = dir.path().join("secret.png");
    fs::write(&secret, encode(&halves(4, 4), image::ImageFormat::Png)).unwrap();
    fs::write(
        &path,
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10">
                 <rect width="10" height="10" fill="#ff0000"/>
                 <rect x="10" width="10" height="10" fill="#0000ff"/>
                 <image href="{}" xlink:href="{}" width="20" height="10"/>
               </svg>"##,
            secret.display(),
            secret.display()
        ),
    )
    .unwrap();
    let image = image_of(&path, Some("image/svg+xml"), 400);
    assert_eq!(image.format, "SVG");
    assert!(image.scalable);
    assert_eq!(
        (image.width, image.height),
        (400, 200),
        "drawn at the size asked"
    );
    assert_eq!(image.source_size, Some((20, 10)));
    // The file beside it was not drawn over the shapes.
    assert!(near(pixel(&image, 50, 100), RED));
    assert!(near(pixel(&image, 350, 100), BLUE));
}

#[test]
fn heif_avif_and_raw_are_decoded_by_the_installed_thumbnailer() {
    require_sandbox!();
    let dir = tempfile::tempdir().unwrap();
    for (name, mime, label) in [
        ("IMG_0001.HEIC", "image/heic", "HEIF"),
        ("photo.avif", "image/avif", "AVIF"),
        ("DSC_0001.NEF", "image/x-nikon-nef", "RAW"),
        ("negative.dng", "image/x-adobe-dng", "RAW"),
    ] {
        let path = dir.path().join(name);
        // A DNG is a TIFF inside: it must still go to the RAW thumbnailer
        // rather than being read as a TIFF of its sensor data.
        let content = if name.ends_with(".dng") {
            encode(&halves(8, 8), image::ImageFormat::Tiff)
        } else {
            b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec()
        };
        fs::write(&path, content).unwrap();
        let programs = vec![fake_thumbnailer(&[mime])];
        let Ok(Preview::Image(image)) = preview_with(&path, Some(mime), 512, programs) else {
            panic!("{name}: no picture")
        };
        assert_eq!(image.format, label, "{name}");
        assert_eq!((image.width, image.height), (64, 48), "{name}");
        assert_eq!(
            image.source_size, None,
            "{name}: the thumbnailer's copy is not the picture's own size"
        );
        assert!(near(pixel(&image, 3, 3), RED));
    }
}

#[test]
fn a_kind_with_no_installed_thumbnailer_says_preview_is_not_available() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("IMG_0002.heic");
    fs::write(&path, b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").unwrap();
    let error = preview_of(&path, Some("image/heic"), 512).unwrap_err();
    assert_eq!(
        error,
        PreviewError::Degraded(DegradeReason::UnsupportedPicture)
    );
    // Through the engine: a metadata preview carrying that reason, never an
    // empty one.
    let preview = PreviewEngine::default()
        .preview(
            &PreviewRequest::file(&path).with_mime(MimeType::parse("image/heic")),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(
        preview.degrade_reason(),
        Some(&DegradeReason::UnsupportedPicture)
    );
}

#[test]
fn a_heic_named_jpg_goes_to_the_heif_thumbnailer() {
    require_sandbox!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exported.jpg");
    fs::write(&path, b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").unwrap();
    let programs = vec![fake_thumbnailer(&["image/heic"])];
    let Ok(Preview::Image(image)) = preview_with(&path, Some("image/jpeg"), 512, programs) else {
        panic!("no picture")
    };
    assert_eq!(image.format, "HEIF");
}

#[test]
fn an_image_type_outside_the_list_says_so_rather_than_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layers.xcf");
    fs::write(&path, b"gimp xcf v011\0").unwrap();
    let preview = PreviewEngine::default()
        .preview(
            &PreviewRequest::file(&path).with_mime(MimeType::parse("image/x-xcf")),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(
        preview.degrade_reason(),
        Some(&DegradeReason::UnsupportedPicture)
    );
}

// --- Photos as phones make them ----------------------------------------------

#[test]
fn a_phone_photo_stored_on_its_side_is_shown_upright() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("IMG_1234.JPG");
    // Stored 40 wide and 20 tall; orientation 6 says turn it 90° clockwise.
    fs::write(&path, jpeg_with_orientation(&halves(40, 20), 6)).unwrap();
    let image = image_of(&path, Some("image/jpeg"), 512);
    assert_eq!((image.width, image.height), (20, 40), "upright, so tall");
    assert_eq!(
        image.source_size,
        Some((20, 40)),
        "the dimensions as the photo is seen"
    );
    // The stored left (red) is now the top.
    assert!(near(pixel(&image, 10, 4), RED), "top is red");
    assert!(near(pixel(&image, 10, 35), BLUE), "bottom is blue");
    // GPUI does not read EXIF, so the large window shows the decoded copy.
    assert!(!picture::window_draws_as_stored(
        &path,
        PictureKind::Jpeg,
        &PreviewLimits::default()
    ));

    let upright = dir.path().join("upright.jpg");
    fs::write(&upright, jpeg_with_orientation(&halves(40, 20), 1)).unwrap();
    assert!(picture::window_draws_as_stored(
        &upright,
        PictureKind::Jpeg,
        &PreviewLimits::default()
    ));
    // A picture over the pixel limit is never handed to the window's own
    // loader, which has none: the bounded decoder refuses it in words.
    assert!(!picture::window_draws_as_stored(
        &upright,
        PictureKind::Jpeg,
        &PreviewLimits {
            max_image_pixels: 100,
            ..PreviewLimits::default()
        }
    ));
}

#[test]
fn a_twelve_megapixel_photo_is_shrunk_to_the_pane_off_the_window_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("IMG_4032.jpg");
    let photo = RgbaImage::from_fn(4032, 3024, |x, y| {
        Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
    });
    fs::write(&path, jpeg_with_orientation(&photo, 6)).unwrap();
    assert!(fs::metadata(&path).unwrap().len() > 1_000_000, "several MB");

    let service = PreviewService::default();
    let started = Instant::now();
    let id = service.request(
        PreviewRequest::file(&path)
            .with_mime(MimeType::parse("image/jpeg"))
            .with_limits(PreviewLimits {
                thumbnail_edge: 768,
                ..PreviewLimits::default()
            }),
    );
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "asking does not decode"
    );
    let outcome = service.wait().unwrap();
    assert_eq!(outcome.id, id);
    let Some(Preview::Image(image)) = outcome.preview else {
        panic!("no picture: {:?}", outcome.preview)
    };
    assert_eq!(image.source_size, Some((3024, 4032)));
    assert_eq!(
        (image.width, image.height),
        (576, 768),
        "fits 768, kept upright"
    );
    assert_eq!(
        image.rgba.len(),
        576 * 768 * 4,
        "only the shrunk copy is kept"
    );
}

#[test]
fn a_screenshot_png_fits_the_edge_keeping_its_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Screenshot.png");
    fs::write(&path, encode(&halves(2880, 1800), image::ImageFormat::Png)).unwrap();
    let image = image_of(&path, Some("image/png"), 1024);
    assert_eq!((image.width, image.height), (1024, 640));
    assert_eq!(image.source_size, Some((2880, 1800)));
}

// --- Failures --------------------------------------------------------------

#[test]
fn a_broken_photo_says_it_could_not_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.jpg");
    let whole = encode(&halves(64, 64), image::ImageFormat::Jpeg);
    fs::write(&path, &whole[..whole.len() / 3]).unwrap();
    let error = preview_of(&path, Some("image/jpeg"), 512).unwrap_err();
    assert!(
        matches!(
            error,
            PreviewError::Degraded(DegradeReason::DecodeFailed(_))
        ),
        "{error:?}"
    );
}

#[test]
fn a_picture_over_the_pixel_limit_is_refused_in_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.png");
    fs::write(&path, encode(&halves(100, 100), image::ImageFormat::Png)).unwrap();
    let request = PreviewRequest::file(&path).with_limits(PreviewLimits {
        max_image_pixels: 5_000,
        ..PreviewLimits::default()
    });
    assert_eq!(
        ImageProvider::default()
            .generate(&request, &CancelToken::new())
            .unwrap_err(),
        PreviewError::Degraded(DegradeReason::TooManyPixels {
            limit: 5_000,
            actual: 10_000
        })
    );
}

#[test]
fn a_thumbnailer_that_hangs_is_ended_when_the_selection_moves_on() {
    require_sandbox!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slow.heic");
    fs::write(&path, b"\0\0\0\x18ftypheic").unwrap();
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    let started = Instant::now();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        stopper.cancel();
    });
    let result = picture::decode(
        &path,
        PictureKind::Heif,
        256,
        &PreviewLimits::default(),
        &[hanging_thumbnailer(&["image/heic"])],
        &cancel,
    );
    canceller.join().unwrap();
    assert_eq!(result, Err(picture::PictureError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A worker held in a read that does not return (a remote folder whose server
/// went away) does not hold the next picture: the next request gets a new
/// worker, and their number is bounded.
#[test]
fn a_stuck_read_does_not_stop_the_next_picture() {
    struct Stuck;
    impl PreviewProvider for Stuck {
        fn id(&self) -> &'static str {
            "stuck"
        }
        fn handles(&self, request: &PreviewRequest) -> bool {
            request.path.ends_with("on-dead-server.jpg")
        }
        fn generate(
            &self,
            _request: &PreviewRequest,
            _cancel: &CancelToken,
        ) -> Result<Preview, PreviewError> {
            // A read the kernel does not return from, which no token reaches.
            std::thread::sleep(Duration::from_secs(4));
            Err(PreviewError::NotHandled)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let stuck = dir.path().join("on-dead-server.jpg");
    let fine = dir.path().join("here.png");
    fs::write(&stuck, b"x").unwrap();
    fs::write(&fine, encode(&halves(4, 4), image::ImageFormat::Png)).unwrap();
    let service = PreviewService::new(std::sync::Arc::new(PreviewEngine::new(vec![
        Box::new(Stuck),
        Box::new(ImageProvider::default()),
    ])));
    service.request(PreviewRequest::file(&stuck));
    std::thread::sleep(files_preview::service::STUCK_AFTER + Duration::from_millis(200));
    let started = Instant::now();
    let id = service.request(PreviewRequest::file(&fine));
    let outcome = loop {
        let outcome = service.wait().unwrap();
        if outcome.id == id {
            break outcome;
        }
    };
    assert!(matches!(outcome.preview, Some(Preview::Image(_))));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "answered while the other read was still held: {:?}",
        started.elapsed()
    );
    assert!(service.live_workers() <= files_preview::service::MAX_WORKERS);
}

// --- One list ----------------------------------------------------------------

fn every_name() -> Vec<(PathBuf, Option<&'static str>)> {
    let mut names = Vec::new();
    for row in KINDS {
        for extension in row.extensions {
            names.push((PathBuf::from(format!("/x/a.{extension}")), None));
            names.push((
                PathBuf::from(format!("/x/A.{}", extension.to_uppercase())),
                None,
            ));
        }
        for mime in row.mimes {
            names.push((PathBuf::from("/x/no-extension"), Some(*mime)));
        }
    }
    for (name, mime) in [
        ("notes.txt", Some("text/plain")),
        ("main.rs", Some("text/rust")),
        ("song.mp3", Some("audio/mpeg")),
        ("clip.mp4", Some("video/mp4")),
        ("paper.pdf", Some("application/pdf")),
        ("archive.zip", None),
        ("layers.xcf", Some("image/x-xcf")),
        ("photo.jxl", Some("image/jxl")),
        ("blob", None),
    ] {
        names.push((PathBuf::from(format!("/x/{name}")), mime));
    }
    names
}

/// The pane (`ImageProvider`), the large preview window (`view_kind`) and the
/// thumbnails (`picture::kind_of`, which the grid's worker asks) agree on
/// every name and type: the pane shows a picture exactly when the window
/// does.
#[test]
fn the_pane_the_window_and_the_thumbnails_share_one_list() {
    let provider = ImageProvider::default();
    for (path, mime) in every_name() {
        let kind = picture::kind_of(&path, mime);
        let request = PreviewRequest::file(&path).with_mime(mime.and_then(MimeType::parse));
        let pane_claims_picture = provider.handles(&request);
        let window_shows_picture = view_kind(&path, mime) == ViewKind::Image;
        assert_eq!(
            window_shows_picture,
            kind.is_some(),
            "{} {mime:?}: the window and the list disagree",
            path.display()
        );
        assert_eq!(
            pane_claims_picture,
            kind.is_some() || picture::is_other_picture(&path, mime),
            "{} {mime:?}: the pane and the list disagree",
            path.display()
        );
    }
}

/// No file keeps a list of picture extensions or types of its own: the list
/// is `picture::KINDS` and nothing else (AGENTS.md, "a rule two places need
/// lives in one place").
#[test]
fn no_other_file_keeps_its_own_list_of_pictures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for crate_dir in ["files-preview/src", "files-gui/src"] {
        let mut stack = vec![root.join(crate_dir)];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name == "picture.rs" || name.ends_with("tests.rs") || name == "tests.rs" {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap_or_default();
                for needle in [
                    "\"webp\"",
                    "\"jpeg\"",
                    "\"jpg\"",
                    "\"heic\"",
                    "\"image/jpeg\"",
                    "\"image/webp\"",
                    "\"image/heic\"",
                ] {
                    if text.contains(needle) {
                        offenders.push(format!("{}: {needle}", path.display()));
                    }
                }
            }
        }
    }
    assert!(offenders.is_empty(), "lists of their own: {offenders:#?}");
}

#[test]
fn only_heif_avif_and_raw_leave_the_process() {
    for row in KINDS {
        let out_of_process = matches!(row.decoding, Decoding::Installed);
        assert_eq!(
            out_of_process,
            matches!(
                row.kind,
                PictureKind::Heif | PictureKind::Avif | PictureKind::Raw
            ),
            "{}",
            row.name
        );
        // SVG is drawn by the bounded decoder in the window too (ticket 331).
        assert_eq!(
            row.kind.window_can_draw(),
            !out_of_process && row.kind != PictureKind::Svg,
            "{}",
            row.name
        );
    }
}

// --- Drawings that would take the program down (review of PR 46) -----------

fn svg_error(path: &Path) -> picture::PictureError {
    use_test_helper();
    picture::decode(
        path,
        PictureKind::Svg,
        512,
        &PreviewLimits::default(),
        &[],
        &CancelToken::new(),
    )
    .unwrap_err()
}

/// A 64 MiB SVGZ unpacking to gigabytes: usvg would unpack it whole. It is
/// unpacked here no further than the limit, and refused in words.
#[test]
fn an_svgz_that_unpacks_past_the_limit_is_refused_without_unpacking_it() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bomb.svg");
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    packed
        .write_all(b"<svg xmlns=\"http://www.w3.org/2000/svg\">")
        .unwrap();
    let filler = vec![b' '; 1024 * 1024];
    for _ in 0..64 {
        packed.write_all(&filler).unwrap();
    }
    let packed = packed.finish().unwrap();
    assert!(
        packed.len() < 1024 * 1024,
        "small on disk: {}",
        packed.len()
    );
    fs::write(&path, &packed).unwrap();
    let started = Instant::now();
    assert_eq!(
        svg_error(&path),
        picture::PictureError::TooLargeUnpacked {
            limit: files_preview::svg::MAX_SVG_TEXT
        }
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    // A small SVGZ still draws.
    use_test_helper();
    let small = dir.path().join("small.svgz");
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed
        .write_all(br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##)
        .unwrap();
    fs::write(&small, packed.finish().unwrap()).unwrap();
    let decoded = picture::decode(
        &small,
        PictureKind::Svg,
        64,
        &PreviewLimits::default(),
        &[],
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(decoded.image.dimensions(), (64, 64));
}

/// An SVG larger than the source limit is not read past it.
#[test]
fn an_svg_over_the_source_limit_is_refused_by_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.svg");
    fs::write(&path, vec![b' '; 4096]).unwrap();
    let error = picture::decode(
        &path,
        PictureKind::Svg,
        64,
        &PreviewLimits {
            max_source_bytes: 1024,
            ..PreviewLimits::default()
        },
        &[],
        &CancelToken::new(),
    )
    .unwrap_err();
    assert_eq!(
        error,
        picture::PictureError::TooLarge {
            limit: 1024,
            actual: 4096
        }
    );
}

/// Ten `<use>`s each naming ten of the one before stand for ten billion
/// elements in a few hundred bytes; usvg would build them.
#[test]
fn a_drawing_whose_uses_multiply_is_refused_before_it_is_built() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("laughs.svg");
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><defs><rect id="l0" width="1" height="1"/>"#,
    );
    for level in 1..=10 {
        svg.push_str(&format!("<g id=\"l{level}\">"));
        for _ in 0..10 {
            svg.push_str(&format!("<use xlink:href=\"#l{}\"/>", level - 1));
        }
        svg.push_str("</g>");
    }
    svg.push_str("</defs><use xlink:href=\"#l10\"/></svg>");
    fs::write(&path, svg).unwrap();
    let started = Instant::now();
    assert_eq!(svg_error(&path), picture::PictureError::TooComplex);
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// The ordinary way of drawing a shape twice, defined first and used after,
/// is drawn; the refusal of multiplying uses above does not catch it.
#[test]
fn a_drawing_that_defines_a_shape_and_uses_it_is_drawn() {
    use_test_helper();
    let dir = tempfile::tempdir().unwrap();
    for (name, body) in [
        (
            "defs-then-use.svg",
            r##"<defs><rect id="r" width="5" height="10" fill="#ff0000"/></defs><use xlink:href="#r"/><use href="#r" x="5" fill="#0000ff"/>"##,
        ),
        (
            "use-then-defs.svg",
            r##"<use xlink:href="#r"/><use href="#r" x="5"/><defs><rect id="r" width="5" height="10" fill="#ff0000"/></defs>"##,
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(
            &path,
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#
            ),
        )
        .unwrap();
        let image = image_of(&path, Some("image/svg+xml"), 100);
        assert_eq!((image.width, image.height), (100, 100), "{name}");
        assert!(
            near(pixel(&image, 25, 50), RED),
            "{name}: the shape is drawn"
        );
        assert!(near(pixel(&image, 75, 50), RED), "{name}: and used again");
    }
}

/// Ten thousand nested groups in 40 KB overflow usvg's and its parser's
/// stack; the nesting is counted from the text first and the drawing refused
/// before anything parses it.
#[test]
fn a_drawing_nested_past_the_limit_is_refused_before_anything_parses_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.svg");
    fs::write(
        &path,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}{}</svg>"#,
            "<g>".repeat(10_000),
            "</g>".repeat(10_000)
        ),
    )
    .unwrap();
    let started = Instant::now();
    assert_eq!(svg_error(&path), picture::PictureError::TooComplex);
    assert!(started.elapsed() < Duration::from_secs(2));
    // A drawing nested to the limit is still drawn.
    let fine = dir.path().join("nested.svg");
    let depth = files_preview::svg::MAX_SVG_DEPTH - 1;
    fs::write(
        &fine,
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}<rect width="10" height="10" fill="#ff0000"/>{}</svg>"##,
            "<g>".repeat(depth - 1),
            "</g>".repeat(depth - 1)
        ),
    )
    .unwrap();
    assert!(near(
        pixel(&image_of(&fine, Some("image/svg+xml"), 20), 10, 10),
        RED
    ));
}

/// A drawing that would hold a worker for many seconds (stroke widths,
/// masks, patterns and filters an estimate misses) is ended by the helper's
/// CPU and wall-clock limits: the preview says it stopped, the program goes
/// on.
#[test]
fn a_drawing_that_takes_too_long_is_ended_and_said_to_have_stopped() {
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><defs><filter id="b" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="40"/><feGaussianBlur stdDeviation="40"/></filter></defs>"#,
    );
    for _ in 0..2_000 {
        svg.push_str(
            r#"<rect width="10" height="10" stroke="red" stroke-width="5000" filter="url(#b)"/>"#,
        );
    }
    svg.push_str("</svg>");
    let limits = files_preview::sandbox::Limits {
        cpu_seconds: Some(1),
        wall: Duration::from_secs(2),
        ..files_preview::svg::HELPER_LIMITS
    };
    let started = Instant::now();
    let result = files_preview::svg::draw_with(
        Path::new(files_preview::sandbox::BWRAP),
        Path::new(env!("CARGO_BIN_EXE_files-preview-svg-helper")),
        svg.into_bytes(),
        2048,
        &CancelToken::new(),
        limits,
    );
    assert!(
        matches!(result, Err(picture::PictureError::Stopped(_))),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(6));
    assert!(matches!(
        result.unwrap_err().degrade_reason(),
        Some(DegradeReason::Stopped(_))
    ));
}

/// A helper that crashes, or answers with anything but one whole frame,
/// costs that preview and nothing else.
#[test]
fn a_helper_that_fails_or_lies_costs_only_the_preview() {
    let text = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#.to_vec();
    let dir = tempfile::tempdir().unwrap();
    // Stand-ins reached through links the test makes: one that exits with a
    // code the helper never uses, one that answers with noise.
    let failing = dir.path().join("helper-fails");
    std::os::unix::fs::symlink("/bin/false", &failing).unwrap();
    let noisy = dir.path().join("helper-noise");
    std::os::unix::fs::symlink("/bin/echo", &noisy).unwrap();
    let missing_bwrap = dir.path().join("no-bwrap");
    for bwrap in [
        Path::new(files_preview::sandbox::BWRAP),
        missing_bwrap.as_path(),
    ] {
        let failed = files_preview::svg::draw_with(
            bwrap,
            &failing,
            text.clone(),
            64,
            &CancelToken::new(),
            files_preview::svg::HELPER_LIMITS,
        );
        assert!(
            matches!(failed, Err(picture::PictureError::Stopped(_))),
            "{failed:?}"
        );
        let lied = files_preview::svg::draw_with(
            bwrap,
            &noisy,
            text.clone(),
            64,
            &CancelToken::new(),
            files_preview::svg::HELPER_LIMITS,
        );
        // A malformed answer is the helper's failure, not the drawing's:
        // stopped, tried again, no fail marker (third review).
        assert!(
            matches!(lied, Err(picture::PictureError::Stopped(ref why)) if why.contains("malformed")),
            "{lied:?}"
        );
    }
    // Without bubblewrap the real helper still draws, under its limits and
    // its own seccomp filter.
    let drawn = files_preview::svg::draw_with(
        &missing_bwrap,
        Path::new(env!("CARGO_BIN_EXE_files-preview-svg-helper")),
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##.to_vec(),
        16,
        &CancelToken::new(),
        files_preview::svg::HELPER_LIMITS,
    )
    .unwrap();
    assert_eq!(drawn.image.dimensions(), (16, 16));
}

/// An animation is handed to the window's own loader only when every frame
/// at full size fits what one decode may allocate; otherwise the window
/// shows the first frame from the bounded decoder.
#[test]
fn an_animation_too_large_for_the_decode_budget_is_not_handed_to_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("three.gif");
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        let frames = [RED, BLUE, RED]
            .map(|color| image::Frame::new(RgbaImage::from_pixel(20, 10, Rgba(color))));
        encoder.encode_frames(frames).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    assert_eq!(
        picture::animation_frames(&path, image::ImageFormat::Gif),
        Some(3)
    );
    let fits = PreviewLimits {
        max_decode_bytes: 20 * 10 * 4 * 3,
        ..PreviewLimits::default()
    };
    assert!(picture::window_draws_as_stored(
        &path,
        PictureKind::Gif,
        &fits
    ));
    let does_not = PreviewLimits {
        max_decode_bytes: 20 * 10 * 4 * 3 - 1,
        ..PreviewLimits::default()
    };
    assert!(!picture::window_draws_as_stored(
        &path,
        PictureKind::Gif,
        &does_not
    ));

    let webp = dir.path().join("still.webp");
    fs::write(&webp, encode(&halves(8, 8), image::ImageFormat::WebP)).unwrap();
    assert_eq!(
        picture::animation_frames(&webp, image::ImageFormat::WebP),
        Some(1)
    );
    // A WebP with three animation frames, chunks written by hand.
    let mut riff = b"WEBP".to_vec();
    for kind in [b"VP8X", b"ANIM", b"ANMF", b"ANMF", b"ANMF"] {
        riff.extend_from_slice(kind);
        riff.extend_from_slice(&3u32.to_le_bytes());
        riff.extend_from_slice(&[0, 0, 0, 0]);
    }
    let mut animated = b"RIFF".to_vec();
    animated.extend_from_slice(&(riff.len() as u32).to_le_bytes());
    animated.extend_from_slice(&riff);
    let animated_path = dir.path().join("moving.webp");
    fs::write(&animated_path, animated).unwrap();
    assert_eq!(
        picture::animation_frames(&animated_path, image::ImageFormat::WebP),
        Some(3)
    );
}

/// A file whose name is not UTF-8 is handed to the thumbnailer as itself.
#[test]
fn a_file_whose_name_is_not_utf8_reaches_the_thumbnailer() {
    require_sandbox!();
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(std::ffi::OsStr::from_bytes(b"caf\xe9.heic"));
    fs::write(&path, b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").unwrap();
    let Ok(Preview::Image(image)) = preview_with(
        &path,
        Some("image/heic"),
        512,
        vec![fake_thumbnailer(&["image/heic"])],
    ) else {
        panic!("no picture")
    };
    assert_eq!((image.width, image.height), (64, 48));
}

/// The decoder's allocation limit is its own reason, not a file size.
#[test]
fn a_picture_needing_more_memory_than_allowed_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.png");
    fs::write(&path, encode(&halves(100, 100), image::ImageFormat::Png)).unwrap();
    let error = picture::decode(
        &path,
        PictureKind::Png,
        64,
        &PreviewLimits {
            max_decode_bytes: 1_000,
            ..PreviewLimits::default()
        },
        &[],
        &CancelToken::new(),
    )
    .unwrap_err();
    assert_eq!(
        error,
        picture::PictureError::NeedsMoreMemory { limit: 1_000 }
    );
    assert_eq!(
        error.degrade_reason(),
        Some(DegradeReason::NeedsMoreMemory { limit: 1_000 })
    );
}

// --- The thumbnailer sandbox ---------------------------------------------------

/// Without bubblewrap nothing is run: the kind says the sandbox is missing.
#[test]
fn without_bubblewrap_no_thumbnailer_is_run() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.heic");
    let ran = dir.path().join("ran");
    fs::write(&input, b"x").unwrap();
    let program = Thumbnailer {
        try_exec: None,
        exec: vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("touch '{}'", ran.display()),
        ],
        mime_types: vec!["image/heic".into()],
    };
    let result = files_preview::thumbnails::run_thumbnailer_with(
        &dir.path().join("no-such-bwrap"),
        &program,
        &input,
        128,
        Duration::from_secs(5),
        None,
    );
    assert!(
        matches!(result, Err(files_preview::sandbox::RunError::NoSandbox(ref why)) if why.contains("not installed")),
        "{result:?}"
    );
    assert!(!ran.exists(), "the program never ran outside a sandbox");
}

/// Inside the sandbox the thumbnailer sees `/usr`, its input read-only and
/// one writable folder: not the person's files, not the network, and it
/// cannot make a user namespace of its own.
#[test]
fn a_thumbnailer_sees_only_its_input_and_its_output_folder() {
    require_sandbox!();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("photo.heic");
    fs::write(&input, b"input").unwrap();
    let secret = dir.path().join("secret.txt");
    fs::write(&secret, b"private").unwrap();
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
    let script = format!(
        r#"set -u
fail() {{ echo "$1" > /tmp/thumbnail.png; exit 0; }}
test "$(cat "$1")" = input || fail "input not readable"
echo x 2>/dev/null >> "$1" && fail "input writable"
test -e '{secret}' && fail "the person's files are visible"
test -e '{home}' && fail "home is visible"
touch /usr/x 2>/dev/null && fail "/usr writable"
tail -n +3 /proc/net/dev | grep -v ' lo:' | grep -q . && fail "a network besides loopback"
unshare -U true 2>/dev/null && fail "a user namespace could be made"
grep -q '^Seccomp:[[:space:]]*2' /proc/self/status || fail "no seccomp filter"
test "$(ulimit -v)" = 4194304 || fail "no address-space limit"
echo ok > /tmp/thumbnail.png"#,
        secret = secret.display(),
        home = home,
    );
    let program = Thumbnailer {
        try_exec: None,
        exec: vec![
            "/bin/sh".into(),
            "-c".into(),
            script,
            "thumbnailer".into(),
            "%i".into(),
        ],
        mime_types: vec!["image/heic".into()],
    };
    let (_folder, output) = files_preview::thumbnails::run_thumbnailer(
        &program,
        &input,
        128,
        Duration::from_secs(20),
        None,
    )
    .expect("the program ran");
    assert_eq!(fs::read_to_string(&output).unwrap().trim(), "ok");
}

/// A `.jpg` that is really a HEIC, in the grid: with a thumbnailer it gets
/// its thumbnail; with none it gets no fail marker, so it is tried again
/// once one is installed.
#[test]
fn a_picture_nothing_here_can_decode_is_not_marked_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    let cache = files_preview::thumbnails::ThumbnailCache::at(dir.path().join("thumbnails"));
    let photo = dir.path().join("exported.jpg");
    fs::write(&photo, b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").unwrap();
    assert_eq!(
        cache.make(&photo, files_preview::thumbnails::ThumbSize::Large, &[]),
        None
    );
    assert_eq!(
        cache.lookup(&photo, files_preview::thumbnails::ThumbSize::Large),
        files_preview::thumbnails::Lookup::Missing,
        "no fail marker"
    );
    require_sandbox!();
    let made = cache.make(
        &photo,
        files_preview::thumbnails::ThumbSize::Large,
        &[fake_thumbnailer(&["image/heic"])],
    );
    assert!(made.is_some());
}

// --- The large window's worker -----------------------------------------------

/// Stepping to another file cancels the one being read, on one worker.
#[test]
fn the_large_window_reads_the_file_it_stops_on_and_cancels_the_rest() {
    use files_preview::service::NewestWins;
    let runner: NewestWins<u32, u32> = NewestWins::new("test-window", |job, cancel| {
        if *job == 1 {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return None;
        }
        Some(*job * 10)
    });
    let first = runner.request(1);
    std::thread::sleep(Duration::from_millis(50));
    let second = runner.request(2);
    let mut answers = Vec::new();
    while answers.len() < 2 {
        answers.push(runner.wait().unwrap());
    }
    let first = answers.iter().find(|done| done.id == first).unwrap();
    let second = answers.iter().find(|done| done.id == second).unwrap();
    assert_eq!(first.output, None, "the superseded file was cancelled");
    assert_eq!(second.output, Some(20));
    assert_eq!(runner.live_workers(), 1);
}

/// How long the SVG limits let one drawing hold the worker, for the spec:
/// run with `cargo test --release -p files-preview --test pictures --
/// --ignored --nocapture measure_svg`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_svg_limits() {
    use_test_helper();
    let dir = tempfile::tempdir().unwrap();
    let time = |name: &str, svg: String| {
        let path = dir.path().join(name);
        fs::write(&path, svg).unwrap();
        let started = Instant::now();
        let result = picture::decode(
            &path,
            PictureKind::Svg,
            2048,
            &PreviewLimits::default(),
            &[],
            &CancelToken::new(),
        );
        println!(
            "{name}: {:?} in {:?}",
            result.map(|decoded| decoded.image.dimensions()),
            started.elapsed()
        );
    };
    // A million small shapes, near the text limit: refused by count.
    let mut many =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">"#);
    while many.len() < 8 * 1024 * 1024 - 100 {
        many.push_str(r#"<rect width="1" height="1"/>"#);
    }
    many.push_str("</svg>");
    time("million-shapes", many);
    // Just under the element limit, each shape a small square.
    let mut under =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">"#);
    for index in 0..99_000 {
        under.push_str(&format!(
            r#"<rect x="{}" y="{}" width="3" height="3" fill="blue"/>"#,
            index % 1000,
            (index / 1000) * 10
        ));
    }
    under.push_str("</svg>");
    time("ninety-nine-thousand-small-shapes", under);
    // Plain full-size shapes up to the work limit.
    let mut fills =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">"#);
    for _ in 0..70 {
        fills.push_str(r#"<rect width="1000" height="1000" fill="red" opacity="0.5"/>"#);
    }
    fills.push_str("</svg>");
    time("seventy-full-size-shapes", fills);
    // Blurred full-size shapes up to the work limit.
    for count in [1, 2, 3, 4, 8] {
        let mut blur = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><defs><filter id="b" x="0" y="0" width="1" height="1"><feGaussianBlur stdDeviation="60"/></filter></defs>"#,
        );
        for _ in 0..count {
            blur.push_str(r#"<rect width="1000" height="1000" fill="red" filter="url(#b)"/>"#);
        }
        blur.push_str("</svg>");
        time(&format!("{count}-blurred-full-size-shapes"), blur);
    }
}

/// The system's own HEIF thumbnailer through the sandbox, on a real AVIF or
/// HEIC named by `BETTER_OS_REAL_HEIF`: run by hand with `--ignored`, since
/// no encoder makes one in a test.
#[test]
#[ignore = "needs a real HEIF file and the system's heif-thumbnailer"]
fn the_system_heif_thumbnailer_works_in_the_sandbox() {
    let path = PathBuf::from(std::env::var_os("BETTER_OS_REAL_HEIF").expect("BETTER_OS_REAL_HEIF"));
    let programs = files_preview::thumbnails::load_thumbnailers(&[
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
    ]);
    let kind = picture::kind_of(&path, None).unwrap();
    let decoded = picture::decode(
        &path,
        kind,
        512,
        &PreviewLimits::default(),
        &programs,
        &CancelToken::new(),
    )
    .unwrap();
    println!("{} → {:?}", path.display(), decoded.image.dimensions());
}

/// Where bubblewrap cannot make the sandbox (stock Ubuntu 24.04 for a
/// program with no AppArmor profile of its own), or hangs, nothing is run,
/// the caller is told in words, and the probe gives up within its deadline.
#[test]
fn a_bubblewrap_that_cannot_make_the_sandbox_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.heic");
    let ran = dir.path().join("ran");
    fs::write(&input, b"x").unwrap();
    let program = Thumbnailer {
        try_exec: None,
        exec: vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("touch '{}'", ran.display()),
        ],
        mime_types: vec!["image/heic".into()],
    };
    // A stand-in reached through a link the test makes, never a file it
    // wrote, that fails as bubblewrap does there.
    let failing = dir.path().join("bwrap-fails");
    std::os::unix::fs::symlink("/bin/false", &failing).unwrap();
    let result = files_preview::thumbnails::run_thumbnailer_with(
        &failing,
        &program,
        &input,
        128,
        Duration::from_secs(30),
        None,
    );
    assert!(
        matches!(result, Err(files_preview::sandbox::RunError::NoSandbox(ref why)) if why.contains("cannot make a sandbox")),
        "{result:?}"
    );
    // One that never answers is given up on at the deadline.
    let started = Instant::now();
    let mut sleeper = std::process::Command::new("/bin/sleep");
    sleeper.arg("30");
    let hung = files_preview::sandbox::probe_with(sleeper, Duration::from_millis(300));
    assert!(
        hung.as_ref()
            .is_err_and(|why| why.contains("did not make a sandbox")),
        "{hung:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!ran.exists(), "the program never ran outside a sandbox");
}

/// From inside the drawing helper, in both modes: it was handed only the
/// standard three descriptors (not a lock or a pipe this process holds), and
/// once it has confined itself it has seccomp and `no_new_privs`, cannot read
/// the person's file or `/proc`, make an internet socket, start a process or
/// run a program.
#[test]
fn the_drawing_helper_reaches_nothing_from_inside() {
    let dir = tempfile::tempdir().unwrap();
    let personal = dir.path().join("diary.txt");
    fs::write(&personal, b"private").unwrap();
    // A descriptor this process holds open without close-on-exec, as an
    // inherited lock would be.
    let held = fs::File::open(&personal).unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: clears close-on-exec on a descriptor this test owns.
    unsafe {
        libc_fcntl_clear_cloexec(held.as_raw_fd());
    }
    let helper = Path::new(env!("CARGO_BIN_EXE_files-preview-svg-helper"));
    let missing_bwrap = dir.path().join("no-bwrap");
    let mut modes = vec![(
        missing_bwrap.clone(),
        files_preview::sandbox::Confinement::LimitsOnly,
    )];
    if files_preview::sandbox::usable(Path::new(files_preview::sandbox::BWRAP)).is_ok() {
        modes.push((
            PathBuf::from(files_preview::sandbox::BWRAP),
            files_preview::sandbox::Confinement::Bubblewrap,
        ));
    }
    for (bwrap, expected) in modes {
        let answer = files_preview::svg::run_helper(
            &bwrap,
            helper,
            &["--probe".to_string(), personal.display().to_string()],
            Vec::new(),
            4096,
            &CancelToken::new(),
            files_preview::svg::HELPER_LIMITS,
        )
        .unwrap();
        assert_eq!(answer.confinement, expected);
        let report = String::from_utf8_lossy(&answer.output).to_string();
        let line = |key: &str| {
            report
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{key} ")))
                .unwrap_or_else(|| panic!("{expected:?}: no {key} in {report:?} ({})", answer.said))
                .to_string()
        };
        assert_eq!(
            line("fds"),
            "0 1 2",
            "{expected:?}: only the standard three"
        );
        assert_eq!(line("confined"), "true", "{expected:?}");
        assert_eq!(line("Seccomp"), "2", "{expected:?}");
        assert_eq!(line("NoNewPrivs"), "1", "{expected:?}");
        assert_eq!(line("file-readable"), "false", "{expected:?}");
        assert_eq!(line("proc-readable"), "false", "{expected:?}");
        assert_eq!(line("inet-socket"), "false", "{expected:?}");
        assert_eq!(line("fork"), "false", "{expected:?}");
        assert_eq!(line("exec-refused"), "true", "{expected:?}");
    }
    drop(held);
}

/// Clears close-on-exec on `fd`.
unsafe fn libc_fcntl_clear_cloexec(fd: i32) {
    // SAFETY: the caller owns `fd`.
    unsafe {
        let _ = libc::fcntl(fd, libc::F_SETFD, 0);
    }
}

/// Nesting hidden in an internal entity, which the raw-text count cannot
/// see, is refused from the parsed tree, as too complex (a fail marker), not
/// as a stopped helper retried on every view.
#[test]
fn nesting_hidden_in_an_entity_is_refused_as_too_complex() {
    use_test_helper();
    // Each entity wraps the one before in thirty groups; nine of them stand
    // for 270 levels in a body that shows none (the parser allows ten levels
    // of references).
    let wrap = |inner: &str| format!("{}{inner}{}", "<g>".repeat(30), "</g>".repeat(30));
    let mut entities = format!("<!ENTITY e0 \"{}\">", wrap(""));
    for level in 1..=8 {
        entities.push_str(&format!(
            "<!ENTITY e{level} \"{}\">",
            wrap(&format!("&e{};", level - 1))
        ));
    }
    let svg = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE svg [{entities}]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">&e8;</svg>"
    );
    assert!(files_preview::svg::nesting_depth(&svg) < files_preview::svg::MAX_SVG_DEPTH);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entities.svg");
    fs::write(&path, svg).unwrap();
    assert_eq!(svg_error(&path), picture::PictureError::TooComplex);
}

/// What starting one helper per drawing costs over a folder of icons, for
/// the spec: `cargo test --release -p files-preview --test pictures --
/// --ignored --nocapture measure_thousand_icons`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_thousand_icons() {
    use_test_helper();
    let dir = tempfile::tempdir().unwrap();
    let icon = dir.path().join("icon.svg");
    fs::write(
        &icon,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M4 4h16v16H4z" fill="#3584e4"/><circle cx="12" cy="12" r="5" fill="#fff"/></svg>"##,
    )
    .unwrap();
    for (name, bwrap) in [
        ("sandbox", PathBuf::from(files_preview::sandbox::BWRAP)),
        ("limits only", dir.path().join("no-bwrap")),
    ] {
        let text = fs::read(&icon).unwrap();
        let started = Instant::now();
        for _ in 0..1000 {
            files_preview::svg::draw_with(
                &bwrap,
                Path::new(env!("CARGO_BIN_EXE_files-preview-svg-helper")),
                text.clone(),
                256,
                &CancelToken::new(),
                files_preview::svg::HELPER_LIMITS,
            )
            .unwrap();
        }
        println!("{name}: 1000 icons in {:?}", started.elapsed());
    }
}

/// Where the launcher is installed but cannot make the sandbox (its profile
/// not loaded, AppArmor absent), bubblewrap is tried directly; where neither
/// can, nothing is run, with both reasons.
#[test]
fn a_launcher_that_cannot_make_the_sandbox_falls_back_and_never_runs_unsandboxed() {
    use files_preview::sandbox::{Route, route_with};
    let dir = tempfile::tempdir().unwrap();
    let failing = dir.path().join("launcher-fails");
    std::os::unix::fs::symlink("/bin/false", &failing).unwrap();
    let missing_bwrap = dir.path().join("no-bwrap");
    let neither = route_with(&missing_bwrap, Some(&failing));
    assert!(
        neither
            .as_ref()
            .is_err_and(|why| why.contains("launcher-fails") && why.contains("not installed")),
        "{neither:?}"
    );
    require_sandbox!();
    assert_eq!(
        route_with(Path::new(files_preview::sandbox::BWRAP), Some(&failing)),
        Ok(Route::Direct(PathBuf::from(files_preview::sandbox::BWRAP)))
    );
}
