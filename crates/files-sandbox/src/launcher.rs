//! What the launcher accepts (ticket 331, ADR 0049).
//!
//! The launcher is the one program the `better-files-sandbox` AppArmor
//! profile lets make a user namespace on a desktop that restricts them
//! (stock Ubuntu 24.04). So it takes no bubblewrap arguments at all: it
//! takes one of three requests, checks every part, builds the arguments with
//! [`crate::args`] exactly as Better Files would, and runs
//! [`crate::args::BWRAP`] with them. Anything else is refused.
//!
//! ```text
//! sandbox probe       --seccomp-fd N
//! sandbox thumbnailer --seccomp-fd N --input FILE --output-dir DIR -- PROGRAM ARGUMENT...
//! sandbox helper      --seccomp-fd N --program FILE -- ARGUMENT...
//! ```

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::args;

/// One checked request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
    Probe {
        seccomp_fd: i32,
    },
    Thumbnailer {
        seccomp_fd: i32,
        input: PathBuf,
        output_dir: PathBuf,
        program: Vec<String>,
    },
    Helper {
        seccomp_fd: i32,
        program: PathBuf,
        arguments: Vec<String>,
    },
}

impl Request {
    /// bubblewrap's arguments for this request.
    pub fn bwrap_arguments(&self) -> Vec<OsString> {
        match self {
            Request::Probe { seccomp_fd } => args::probe_arguments(*seccomp_fd),
            Request::Thumbnailer {
                seccomp_fd,
                input,
                output_dir,
                program,
            } => args::thumbnailer_arguments(program, input, output_dir, *seccomp_fd),
            Request::Helper {
                seccomp_fd,
                program,
                arguments,
            } => args::helper_arguments(program, arguments, *seccomp_fd),
        }
    }

    /// The launcher's arguments for this request: what `files-preview`
    /// passes, and what [`parse`] reads back.
    pub fn launcher_arguments(&self) -> Vec<OsString> {
        let fd = |fd: &i32| ["--seccomp-fd".into(), OsString::from(fd.to_string())];
        let mut words: Vec<OsString> = Vec::new();
        match self {
            Request::Probe { seccomp_fd } => {
                words.push("probe".into());
                words.extend(fd(seccomp_fd));
            }
            Request::Thumbnailer {
                seccomp_fd,
                input,
                output_dir,
                program,
            } => {
                words.push("thumbnailer".into());
                words.extend(fd(seccomp_fd));
                words.extend([
                    "--input".into(),
                    input.as_os_str().to_owned(),
                    "--output-dir".into(),
                    output_dir.as_os_str().to_owned(),
                    "--".into(),
                ]);
                words.extend(program.iter().map(OsString::from));
            }
            Request::Helper {
                seccomp_fd,
                program,
                arguments,
            } => {
                words.push("helper".into());
                words.extend(fd(seccomp_fd));
                words.extend([
                    "--program".into(),
                    program.as_os_str().to_owned(),
                    "--".into(),
                ]);
                words.extend(arguments.iter().map(OsString::from));
            }
        }
        words
    }
}

/// Reads and checks the launcher's arguments (without its own name). Every
/// path must be absolute and be what it says it is; the output folder must
/// be the caller's own and private (0700); the descriptor must be open;
/// nothing unknown or repeated is accepted.
pub fn parse(arguments: &[OsString]) -> Result<Request, String> {
    let mut words = arguments.iter();
    let mode = words.next().ok_or("no request")?;
    let mut seccomp_fd = None;
    let mut input = None;
    let mut output_dir = None;
    let mut program = None;
    let mut rest: Option<Vec<OsString>> = None;
    while let Some(word) = words.next() {
        let mut value = |name: &str| {
            words
                .next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        let slot = match word.as_bytes() {
            b"--seccomp-fd" => {
                let text = value("--seccomp-fd")?;
                let fd: i32 = text
                    .to_str()
                    .and_then(|text| text.parse().ok())
                    .filter(|fd| (3..=1023).contains(fd))
                    .ok_or("--seccomp-fd must be a descriptor number from 3 to 1023")?;
                if seccomp_fd.replace(fd).is_some() {
                    return Err("--seccomp-fd given twice".into());
                }
                continue;
            }
            b"--input" => &mut input,
            b"--output-dir" => &mut output_dir,
            b"--program" => &mut program,
            b"--" => {
                rest = Some(words.by_ref().cloned().collect());
                break;
            }
            _ => return Err(format!("unknown argument {}", word.to_string_lossy())),
        };
        let name = word.to_string_lossy().into_owned();
        if slot.replace(PathBuf::from(value(&name)?)).is_some() {
            return Err(format!("{name} given twice"));
        }
    }
    let seccomp_fd = seccomp_fd.ok_or("--seccomp-fd is required")?;
    // SAFETY: F_GETFD only asks about a number.
    if unsafe { libc::fcntl(seccomp_fd, libc::F_GETFD) } == -1 {
        return Err(format!("descriptor {seccomp_fd} is not open"));
    }
    let text = |words: Vec<OsString>| -> Result<Vec<String>, String> {
        words
            .into_iter()
            .map(|word| {
                word.into_string()
                    .map_err(|_| "a program's words must be text".to_string())
            })
            .collect()
    };
    match mode.as_bytes() {
        b"probe" => {
            if input.is_some() || output_dir.is_some() || program.is_some() || rest.is_some() {
                return Err("probe takes only --seccomp-fd".into());
            }
            Ok(Request::Probe { seccomp_fd })
        }
        b"thumbnailer" => {
            if program.is_some() {
                return Err("thumbnailer takes no --program".into());
            }
            let input = input.ok_or("--input is required")?;
            regular_file(&input, "--input")?;
            let output_dir = output_dir.ok_or("--output-dir is required")?;
            private_folder(&output_dir)?;
            let program = text(rest.ok_or("the thumbnailer's words are required after --")?)?;
            if program.is_empty() {
                return Err("the thumbnailer's words are required after --".into());
            }
            Ok(Request::Thumbnailer {
                seccomp_fd,
                input,
                output_dir,
                program,
            })
        }
        b"helper" => {
            if input.is_some() || output_dir.is_some() {
                return Err("helper takes no --input or --output-dir".into());
            }
            let program = program.ok_or("--program is required")?;
            regular_file(&program, "--program")?;
            let arguments = text(rest.unwrap_or_default())?;
            Ok(Request::Helper {
                seccomp_fd,
                program,
                arguments,
            })
        }
        other => Err(format!(
            "unknown request {}",
            OsStr::from_bytes(other).to_string_lossy()
        )),
    }
}

fn regular_file(path: &Path, name: &str) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("{name} must be an absolute path"));
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        _ => Err(format!("{name} must be a regular file")),
    }
}

/// The output folder: absolute, a real folder (not a link), the caller's
/// own, and nobody else's to enter.
fn private_folder(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("--output-dir must be an absolute path".into());
    }
    let meta =
        std::fs::symlink_metadata(path).map_err(|_| "--output-dir must be a folder".to_string())?;
    // SAFETY: getuid cannot fail.
    let me = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != me || meta.mode() & 0o077 != 0 {
        return Err("--output-dir must be a private folder of the caller's own".into());
    }
    Ok(())
}
