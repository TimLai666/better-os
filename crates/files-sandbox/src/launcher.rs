//! What the launcher accepts (ticket 331, ADR 0049).
//!
//! The launcher is the one program the `better-files-sandbox` AppArmor
//! profile lets make a user namespace on a desktop that restricts them
//! (stock Ubuntu 24.04). So it takes no bubblewrap arguments and no filter
//! from its caller: it takes one of three requests, checks every part,
//! builds the arguments with [`crate::args`] exactly as Better Files would,
//! makes gnome-desktop's seccomp filter itself
//! ([`crate::seccomp::seccomp_program`]) in a descriptor of its own, and runs
//! [`crate::args::BWRAP`] with them. Anything else is refused, and so is a
//! caller that hands it any descriptor beyond the standard three.
//!
//! ```text
//! sandbox probe
//! sandbox thumbnailer --input FILE --output-dir DIR -- PROGRAM ARGUMENT...
//! sandbox helper      --program FILE -- ARGUMENT...
//! ```

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::args;

/// One checked request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
    Probe,
    Thumbnailer {
        input: PathBuf,
        output_dir: PathBuf,
        program: Vec<String>,
    },
    Helper {
        program: PathBuf,
        arguments: Vec<String>,
    },
}

impl Request {
    /// bubblewrap's arguments for this request, with the filter read from
    /// `seccomp_fd`.
    pub fn bwrap_arguments(&self, seccomp_fd: i32) -> Vec<OsString> {
        match self {
            Request::Probe => args::probe_arguments(seccomp_fd),
            Request::Thumbnailer {
                input,
                output_dir,
                program,
            } => args::thumbnailer_arguments(program, input, output_dir, seccomp_fd),
            Request::Helper { program, arguments } => {
                args::helper_arguments(program, arguments, seccomp_fd)
            }
        }
    }

    /// The launcher's arguments for this request: what `files-preview`
    /// passes, and what [`parse`] reads back.
    pub fn launcher_arguments(&self) -> Vec<OsString> {
        let mut words: Vec<OsString> = Vec::new();
        match self {
            Request::Probe => words.push("probe".into()),
            Request::Thumbnailer {
                input,
                output_dir,
                program,
            } => {
                words.extend([
                    "thumbnailer".into(),
                    "--input".into(),
                    input.as_os_str().to_owned(),
                    "--output-dir".into(),
                    output_dir.as_os_str().to_owned(),
                    "--".into(),
                ]);
                words.extend(program.iter().map(OsString::from));
            }
            Request::Helper { program, arguments } => {
                words.extend([
                    "helper".into(),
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
/// be the caller's own and private (0700); nothing unknown or repeated is
/// accepted.
pub fn parse(arguments: &[OsString]) -> Result<Request, String> {
    let mut words = arguments.iter();
    let mode = words.next().ok_or("no request")?;
    let mut input = None;
    let mut output_dir = None;
    let mut program = None;
    let mut rest: Option<Vec<OsString>> = None;
    while let Some(word) = words.next() {
        let slot = match word.as_bytes() {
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
        let value = words
            .next()
            .cloned()
            .ok_or_else(|| format!("{name} needs a value"))?;
        if slot.replace(PathBuf::from(value)).is_some() {
            return Err(format!("{name} given twice"));
        }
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
                return Err("probe takes nothing more".into());
            }
            Ok(Request::Probe)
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
            Ok(Request::Helper { program, arguments })
        }
        other => Err(format!(
            "unknown request {}",
            OsStr::from_bytes(other).to_string_lossy()
        )),
    }
}

/// The descriptors this process holds beyond the standard three, from
/// `/proc/self/fd` (the listing's own excepted). The launcher refuses to run
/// with any: nothing its caller opened may reach bubblewrap or the sandbox.
pub fn extra_descriptors() -> Vec<i32> {
    let mut found: Vec<i32> = std::fs::read_dir("/proc/self/fd")
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    // SAFETY: F_GETFD only asks; the listing's own descriptor is closed by
    // now and drops out.
    found.retain(|fd| *fd > 2 && unsafe { libc::fcntl(*fd, libc::F_GETFD) } != -1);
    found.sort_unstable();
    found
}

/// gnome-desktop's filter in a memory file of the launcher's own, positioned
/// at its start and left open across exec for bubblewrap: the only filter a
/// sandbox made through the launcher can have.
pub fn filter_descriptor() -> Result<i32, String> {
    use std::io::{Seek, Write};
    use std::os::fd::{FromRawFd, IntoRawFd};
    // SAFETY: a name and flags; the descriptor is taken over just below.
    let fd = unsafe { libc::memfd_create(c"better-files-seccomp".as_ptr(), 0) };
    if fd < 0 {
        return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: `fd` was just made and is owned here.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(&crate::seccomp::seccomp_program())
        .and_then(|()| file.rewind())
        .map_err(|error| format!("the filter: {error}"))?;
    Ok(file.into_raw_fd())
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
