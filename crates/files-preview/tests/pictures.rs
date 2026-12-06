//! Pictures in the preview (ticket 331): every kind the one list names, each
//! failure, and the rule that the pane, the large preview window and the
//! thumbnails share one list.
//!
//! Every picture is made here with `image`'s own encoders, so the repository
//! carries no photo of anyone. HEIF, AVIF and camera RAW are decoded by an
//! installed thumbnailer; a stand-in thumbnailer (a checked-in shell script
//! run by `/bin/sh`, never a file the test wrote) copies a checked-in 64 × 48
//! red PNG, so the out-of-process path is exercised without the host's
//! programs.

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

/// The stand-in thumbnailer: writes a 64 × 48 red PNG where `%o` says,
/// whatever it is given (`tests/fixtures/fake-thumbnailer.sh`).
fn fake_thumbnailer(mimes: &[&str]) -> Thumbnailer {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-thumbnailer.sh");
    Thumbnailer {
        try_exec: None,
        exec: vec![
            "/bin/sh".into(),
            script.display().to_string(),
            "%i".into(),
            "%o".into(),
            "%s".into(),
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
    assert!(picture::window_draws_as_stored(&path, PictureKind::Gif));
}

#[test]
fn an_svg_is_drawn_to_fill_the_size_asked_for_and_fetches_nothing() {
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
    assert!(!picture::window_draws_as_stored(&path, PictureKind::Jpeg));

    let upright = dir.path().join("upright.jpg");
    fs::write(&upright, jpeg_with_orientation(&halves(40, 20), 1)).unwrap();
    assert!(picture::window_draws_as_stored(&upright, PictureKind::Jpeg));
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
        assert_eq!(row.kind.window_can_draw(), !out_of_process, "{}", row.name);
    }
}
