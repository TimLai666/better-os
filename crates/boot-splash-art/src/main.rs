//! `better-boot-splash-art theme <dir>` writes the boot splash's PNG images
//! into `<dir>`; `packaging/build-deb.sh` runs it. `better-boot-splash-art
//! preview <dir>` writes this tool's composition of the splash (stills, the
//! ring's loop as a GIF, and a strip of its frames) at scale 1 and 2, for
//! review; it is not plymouth's drawing and has no text. `gif <out> <WxH>
//! <frames...>` cuts the centre of frames captured from a real plymouthd (at
//! 15 per second) into a looping GIF.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use boot_splash_art::{
    ArtError, COLUMN_HEIGHT, Image, RING_FRAMES, Scene, Screen, THIRTY_HZ, compose, crop_centre,
    decode_png, encode_gif, encode_png, strip, theme_images,
};

const USAGE: &str = "Usage: better-boot-splash-art theme <dir> | preview <dir> | gif <out.gif> <WxH> <frame.png>...";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [command, directory] if command == "theme" => write_theme(Path::new(directory)),
        [command, directory] if command == "preview" => write_preview(Path::new(directory)),
        [command, output, size, frames @ ..] if command == "gif" && !frames.is_empty() => {
            write_capture_gif(Path::new(output), size, frames)
        }
        [flag] if flag == "--help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("better-boot-splash-art: {error}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug)]
enum Failure {
    Art(ArtError),
    Write(PathBuf, std::io::Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Art(error) => write!(formatter, "{error}"),
            Self::Write(path, error) => write!(formatter, "{}: {error}", path.display()),
        }
    }
}

impl From<ArtError> for Failure {
    fn from(error: ArtError) -> Self {
        Self::Art(error)
    }
}

fn write(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), Failure> {
    let path = directory.join(name);
    std::fs::write(&path, bytes).map_err(|error| Failure::Write(path, error))
}

fn create(directory: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(directory)
        .map_err(|error| Failure::Write(directory.to_path_buf(), error))
}

fn write_theme(directory: &Path) -> Result<(), Failure> {
    create(directory)?;
    for image in theme_images()? {
        write(directory, &image.name, &image.png()?)?;
    }
    Ok(())
}

fn write_preview(directory: &Path) -> Result<(), Failure> {
    create(directory)?;
    let images: Vec<Image> = theme_images()?;
    // A 1920x1080 panel at scale 1 and a 2880x1800 one at scale 2.
    let screens = [
        (
            "1x",
            Screen {
                width: 1920,
                height: 1080,
                scale: 1,
            },
        ),
        (
            "2x",
            Screen {
                width: 1440,
                height: 900,
                scale: 2,
            },
        ),
    ];
    for (label, screen) in screens {
        let stills = [
            ("boot", Scene::Ring { frame: 14 }),
            ("password", Scene::Password { bullets: 9 }),
            ("updates", Scene::Progress { fraction: 0.42 }),
        ];
        for (name, scene) in stills {
            let frame = compose(scene, screen, &images)?;
            write(
                directory,
                &format!("{name}-{label}.png"),
                &encode_png(name, &frame)?,
            )?;
        }
        // The loop, cut to the mark and the ring.
        let (crop_w, crop_h, centre_y) = (
            screen.scale * 320,
            screen.scale * (COLUMN_HEIGHT + 96),
            screen.scale * screen.height / 2,
        );
        let mut frames = Vec::with_capacity(RING_FRAMES);
        for frame in 0..RING_FRAMES {
            let full = compose(Scene::Ring { frame }, screen, &images)?;
            frames.push(crop_centre(&full, crop_w, crop_h, centre_y).ok_or_else(|| {
                Failure::Art(ArtError::Theme("the crop is outside the screen".to_owned()))
            })?);
        }
        write(
            directory,
            &format!("ring-loop-{label}.gif"),
            &encode_gif(&frames, &THIRTY_HZ)?,
        )?;
        let sheet = strip(&frames, 10)
            .ok_or_else(|| Failure::Art(ArtError::Theme("no frames to lay out".to_owned())))?;
        write(
            directory,
            &format!("ring-strip-{label}.png"),
            &encode_png("strip", &sheet)?,
        )?;
    }
    Ok(())
}

/// Frames captured from a real plymouthd at 15 per second, cut to their
/// centre `size` (`WxH`, device pixels) and written as a looping GIF.
fn write_capture_gif(output: &Path, size: &str, frames: &[String]) -> Result<(), Failure> {
    let bad_size = || Failure::Art(ArtError::Theme(format!("{size} is not WxH")));
    let (width, height) = size.split_once('x').ok_or_else(bad_size)?;
    let (width, height): (u32, u32) = (
        width.parse().map_err(|_| bad_size())?,
        height.parse().map_err(|_| bad_size())?,
    );
    let mut cut = Vec::with_capacity(frames.len());
    for name in frames {
        let path = Path::new(name);
        let bytes =
            std::fs::read(path).map_err(|error| Failure::Write(path.to_path_buf(), error))?;
        let frame = decode_png(name, &bytes)?;
        let centre_y = frame.height() / 2;
        cut.push(crop_centre(&frame, width, height, centre_y).ok_or_else(|| {
            Failure::Art(ArtError::Theme(format!("{name} is smaller than {size}")))
        })?);
    }
    // 15 per second: 7, 7, 6 hundredths average 1/15 s.
    let bytes = encode_gif(&cut, &[7, 7, 6])?;
    std::fs::write(output, bytes).map_err(|error| Failure::Write(output.to_path_buf(), error))
}
