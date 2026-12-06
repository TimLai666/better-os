//! The bubblewrap arguments every Better Files sandbox is made with (ticket
//! 331): one place for the thumbnailers', the drawing helper's and the
//! probe's, used by `files-preview` and by the launcher alike, so the two can
//! never disagree about what the sandbox is.
//!
//! What the sandbox is, and gnome-desktop's lines it follows, is
//! `engineering/specs/files-preview-policy.md`, "How a thumbnailer runs".

use std::ffi::OsString;
use std::fs;
use std::path::Path;

/// The bubblewrap the package depends on.
pub const BWRAP: &str = "/usr/bin/bwrap";
/// The launcher the package installs, which the AppArmor profile
/// `better-files-sandbox` names (ADR 0049).
pub const LAUNCHER: &str = "/usr/libexec/better-files/sandbox";
/// Where the input file is seen inside the sandbox, before its extension.
pub const INPUT_INSIDE: &str = "/input";
/// Where the thumbnailer writes, inside the sandbox.
pub const OUTPUT_INSIDE: &str = "/tmp/thumbnail.png";

/// The host's system folders, read-only, as gnome-desktop binds them.
pub fn host_binds() -> Vec<String> {
    let mut words: Vec<String> = ["--ro-bind", "/usr", "/usr"].map(String::from).to_vec();
    for dir in ["bin", "lib64", "lib", "sbin"] {
        let absolute = format!("/{dir}");
        match fs::read_link(&absolute) {
            Ok(target) => words.extend([
                "--symlink".to_string(),
                target.to_string_lossy().into_owned(),
                absolute,
            ]),
            Err(_) if Path::new(&absolute).exists() => {
                words.extend(["--ro-bind".to_string(), absolute.clone(), absolute])
            }
            Err(_) => {}
        }
    }
    for path in [
        "/etc/ld.so.cache",
        "/var/cache/fontconfig",
        "/etc/alternatives",
    ] {
        words.extend(["--ro-bind-try", path, path].map(String::from));
    }
    words
}

/// The name the input is seen under inside the sandbox: [`INPUT_INSIDE`]
/// with the file's extension when it is a plain one, which some
/// thumbnailers read the type from.
pub fn input_inside(input: &Path) -> String {
    let extension = input
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned())
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 10 && ext.chars().all(|c| c.is_ascii_alphanumeric())
        });
    match extension {
        Some(ext) => format!("{INPUT_INSIDE}.{ext}"),
        None => INPUT_INSIDE.to_string(),
    }
}

/// The sandbox's fixed part: the host's system folders read-only, every
/// namespace unshared, a cleared environment, and the seccomp filter from
/// `seccomp_fd`.
pub fn base_arguments(seccomp_fd: i32) -> Vec<OsString> {
    let mut words: Vec<OsString> = host_binds().into_iter().map(OsString::from).collect();
    words.extend(
        [
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--chdir",
            "/",
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "LC_ALL",
            "C.UTF-8",
            "--setenv",
            "GIO_USE_VFS",
            "local",
        ]
        .map(OsString::from),
    );
    words.extend([
        OsString::from("--seccomp"),
        OsString::from(seccomp_fd.to_string()),
    ]);
    words
}

/// bubblewrap's arguments for running `program` (words already filled in
/// with the inside paths) on `input`, writing into `output_dir`, with the
/// seccomp filter read from file descriptor `seccomp_fd`. Paths are passed as
/// they are, not as text: a file whose name is not UTF-8 is still that file.
pub fn thumbnailer_arguments(
    program: &[String],
    input: &Path,
    output_dir: &Path,
    seccomp_fd: i32,
) -> Vec<OsString> {
    let mut words = base_arguments(seccomp_fd);
    words.extend([
        OsString::from("--bind"),
        output_dir.as_os_str().to_owned(),
        OsString::from("/tmp"),
        OsString::from("--ro-bind"),
        input.as_os_str().to_owned(),
        OsString::from(input_inside(input)),
        OsString::from("--"),
    ]);
    words.extend(program.iter().map(OsString::from));
    words
}

/// Where a helper program is seen inside the sandbox.
pub const HELPER_INSIDE: &str = "/helper";

/// bubblewrap's arguments for running `helper` (bound read-only at
/// [`HELPER_INSIDE`]) with `arguments`, with a private, empty `/tmp` it may
/// not grow past its file limit.
pub fn helper_arguments(helper: &Path, arguments: &[String], seccomp_fd: i32) -> Vec<OsString> {
    let mut words = base_arguments(seccomp_fd);
    words.extend([
        OsString::from("--tmpfs"),
        OsString::from("/tmp"),
        OsString::from("--ro-bind"),
        helper.as_os_str().to_owned(),
        OsString::from(HELPER_INSIDE),
        OsString::from("--"),
        OsString::from(HELPER_INSIDE),
    ]);
    words.extend(arguments.iter().map(OsString::from));
    words
}

/// The probe's arguments: the same sandbox around `/usr/bin/true`.
pub fn probe_arguments(seccomp_fd: i32) -> Vec<OsString> {
    let mut words = base_arguments(seccomp_fd);
    words.extend(["--", "/usr/bin/true"].map(OsString::from));
    words
}
