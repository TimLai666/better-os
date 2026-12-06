//! `better-boot-splash-art theme <dir> [direction]` writes a direction's
//! theme file and PNG images into `<dir>` (the package's direction when none
//! is named); `packaging/build-deb.sh` runs it. The rest are design aids:
//! `preview <dir> [direction]` writes this tool's composition of the splash
//! (stills, the loop as a GIF at 30 Hz, a strip of its frames) at scale 1 and
//! 2, which is not plymouth's drawing and has no text; `gif <out> <WxH>
//! <frames...>` cuts the centre of frames captured from a real plymouthd (at
//! 15 per second) into a looping GIF; `svg <in.svg> <out.png> <scale>`
//! renders one SVG; `sheet <out> <columns> <pictures...>` lays same-sized
//! pictures side by side; `default` prints the package's direction.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use boot_splash_art::{
    ArtError, Direction, FRAMES, Image, Scene, Screen, THIRTY_HZ, compose, crop_centre, decode_png,
    default_direction, direction, encode_gif, encode_png, render_scaled, strip, theme_images,
};

const USAGE: &str = "Usage: better-boot-splash-art theme <dir> [direction] | preview <dir> [direction] | gif <out.gif> <WxH> <frame.png>... | svg <in.svg> <out.png> <scale> | sheet <out.png> <columns> <picture.png>... | default";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [command, directory] if command == "theme" => {
            write_theme(Path::new(directory), default_direction())
        }
        [command, directory, name] if command == "theme" => {
            named(name).and_then(|direction| write_theme(Path::new(directory), direction))
        }
        [command, directory] if command == "preview" => {
            write_preview(Path::new(directory), default_direction())
        }
        [command, directory, name] if command == "preview" => {
            named(name).and_then(|direction| write_preview(Path::new(directory), direction))
        }
        [command, output, size, frames @ ..] if command == "gif" && !frames.is_empty() => {
            write_capture_gif(Path::new(output), size, frames)
        }
        [command, input, output, scale] if command == "svg" => {
            write_svg(Path::new(input), Path::new(output), scale)
        }
        [command, output, columns, pictures @ ..] if command == "sheet" && !pictures.is_empty() => {
            write_sheet(Path::new(output), columns, pictures)
        }
        [command] if command == "default" => {
            println!("{}", default_direction().name);
            Ok(())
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
    Usage(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Art(error) => write!(formatter, "{error}"),
            Self::Write(path, error) => write!(formatter, "{}: {error}", path.display()),
            Self::Usage(message) => write!(formatter, "{message}"),
        }
    }
}

impl From<ArtError> for Failure {
    fn from(error: ArtError) -> Self {
        Self::Art(error)
    }
}

fn named(name: &str) -> Result<&'static Direction, Failure> {
    direction(name).ok_or_else(|| Failure::Usage(format!("no direction named {name}")))
}

fn write(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), Failure> {
    let path = directory.join(name);
    std::fs::write(&path, bytes).map_err(|error| Failure::Write(path, error))
}

fn create(directory: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(directory)
        .map_err(|error| Failure::Write(directory.to_path_buf(), error))
}

fn write_theme(directory: &Path, direction: &Direction) -> Result<(), Failure> {
    create(directory)?;
    for image in theme_images(direction)? {
        write(directory, &image.name, &image.png()?)?;
    }
    write(
        directory,
        &format!("{}.plymouth", boot_splash_art::THEME_NAME),
        direction.theme_file.as_bytes(),
    )
}

fn write_preview(directory: &Path, direction: &Direction) -> Result<(), Failure> {
    create(directory)?;
    let images: Vec<Image> = theme_images(direction)?;
    let layout = direction.layout;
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
            ("boot", Scene::Animation { frame: 12 }),
            ("password", Scene::Password { bullets: 9 }),
            ("updates", Scene::Progress { fraction: 0.42 }),
        ];
        for (name, scene) in stills {
            let frame = compose(direction, scene, screen, &images)?;
            write(
                directory,
                &format!("{name}-{label}.png"),
                &encode_png(name, &frame)?,
            )?;
        }
        // The loop, cut to the column and a margin.
        let (crop_w, crop_h, centre_y) = (
            screen.scale * (layout.width + 96),
            screen.scale * (layout.height + 96),
            screen.scale * screen.height / 2,
        );
        let mut frames = Vec::with_capacity(FRAMES);
        for frame in 0..FRAMES {
            let full = compose(direction, Scene::Animation { frame }, screen, &images)?;
            frames.push(crop_centre(&full, crop_w, crop_h, centre_y).ok_or_else(|| {
                Failure::Art(ArtError::Theme("the crop is outside the screen".to_owned()))
            })?);
        }
        write(
            directory,
            &format!("loop-{label}.gif"),
            &encode_gif(&frames, &THIRTY_HZ)?,
        )?;
        let sheet = strip(&frames, 10)
            .ok_or_else(|| Failure::Art(ArtError::Theme("no frames to lay out".to_owned())))?;
        write(
            directory,
            &format!("strip-{label}.png"),
            &encode_png("strip", &sheet)?,
        )?;
    }
    Ok(())
}

/// Frames captured from a real plymouthd at 15 per second, cut to their
/// centre `size` (`WxH`, device pixels) and written as a looping GIF.
fn write_capture_gif(output: &Path, size: &str, frames: &[String]) -> Result<(), Failure> {
    let bad_size = || Failure::Usage(format!("{size} is not WxH"));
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
        cut.push(
            crop_centre(&frame, width, height, centre_y)
                .ok_or_else(|| Failure::Usage(format!("{name} is smaller than {size}")))?,
        );
    }
    // 15 per second: 7, 7, 6 hundredths average 1/15 s.
    let bytes = encode_gif(&cut, &[7, 7, 6])?;
    std::fs::write(output, bytes).map_err(|error| Failure::Write(output.to_path_buf(), error))
}

fn write_svg(input: &Path, output: &Path, scale: &str) -> Result<(), Failure> {
    let scale: f32 = scale
        .parse()
        .map_err(|_| Failure::Usage(format!("{scale} is not a number")))?;
    let svg = std::fs::read_to_string(input)
        .map_err(|error| Failure::Write(input.to_path_buf(), error))?;
    let pixmap = render_scaled(&svg, scale)?;
    std::fs::write(output, encode_png("svg", &pixmap)?)
        .map_err(|error| Failure::Write(output.to_path_buf(), error))
}

/// Same-sized pictures (real plymouth captures) laid side by side,
/// `columns` to a row.
fn write_sheet(output: &Path, columns: &str, pictures: &[String]) -> Result<(), Failure> {
    let columns: usize = columns
        .parse()
        .map_err(|_| Failure::Usage(format!("{columns} is not a number")))?;
    let mut decoded = Vec::with_capacity(pictures.len());
    for name in pictures {
        let path = Path::new(name);
        let bytes =
            std::fs::read(path).map_err(|error| Failure::Write(path.to_path_buf(), error))?;
        decoded.push(decode_png(name, &bytes)?);
    }
    if decoded.iter().any(|picture| {
        picture.width() != decoded[0].width() || picture.height() != decoded[0].height()
    }) {
        return Err(Failure::Usage("the pictures differ in size".to_owned()));
    }
    let sheet =
        strip(&decoded, columns).ok_or_else(|| Failure::Usage("nothing to lay out".to_owned()))?;
    std::fs::write(output, encode_png("sheet", &sheet)?)
        .map_err(|error| Failure::Write(output.to_path_buf(), error))
}
