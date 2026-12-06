//! The launcher (ticket 331, ADR 0049): it makes the three sandboxes Better
//! Files asks for, exactly as `files_sandbox::args` builds them, always with
//! gnome-desktop's filter it makes itself, and refuses everything else: an
//! unknown request or option, a filter or descriptor from its caller.

use std::ffi::OsString;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use files_sandbox::launcher::{Request, parse};

fn private_dir(dir: &Path) -> std::path::PathBuf {
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o700)).unwrap();
    out
}

#[test]
fn a_request_reads_back_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.heic");
    fs::write(&input, b"x").unwrap();
    let output_dir = private_dir(dir.path());
    for request in [
        Request::Probe,
        Request::Thumbnailer {
            input: input.clone(),
            output_dir: output_dir.clone(),
            program: vec!["heif-thumbnailer".into(), "%i".into()],
        },
        Request::Helper {
            program: input.clone(),
            arguments: vec!["--draw".into(), "64".into()],
        },
    ] {
        assert_eq!(parse(&request.launcher_arguments()), Ok(request.clone()));
    }
}

#[test]
fn anything_but_the_three_requests_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.heic");
    fs::write(&input, b"x").unwrap();
    let output_dir = private_dir(dir.path());
    let open_dir = dir.path().join("open");
    fs::create_dir(&open_dir).unwrap();
    fs::set_permissions(&open_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let words = |list: &[&str]| -> Vec<OsString> { list.iter().map(OsString::from).collect() };
    let input = input.to_str().unwrap();
    let out = output_dir.to_str().unwrap();
    let open = open_dir.to_str().unwrap();
    for (case, arguments) in [
        ("nothing", words(&[])),
        (
            "bubblewrap's own options",
            words(&["--bind", "/", "/", "--", "/bin/sh"]),
        ),
        ("an unknown request", words(&["shell"])),
        (
            "a filter from the caller",
            words(&["probe", "--seccomp-fd", "3"]),
        ),
        ("a probe with more", words(&["probe", "--", "/bin/sh"])),
        ("an unknown option", words(&["probe", "--bind", "/"])),
        (
            "a repeated option",
            words(&["helper", "--program", input, "--program", input, "--"]),
        ),
        (
            "a relative input",
            words(&[
                "thumbnailer",
                "--input",
                "a.heic",
                "--output-dir",
                out,
                "--",
                "t",
            ]),
        ),
        (
            "a folder as input",
            words(&[
                "thumbnailer",
                "--input",
                out,
                "--output-dir",
                out,
                "--",
                "t",
            ]),
        ),
        (
            "an output others can enter",
            words(&[
                "thumbnailer",
                "--input",
                input,
                "--output-dir",
                open,
                "--",
                "t",
            ]),
        ),
        (
            "an output that is a file",
            words(&[
                "thumbnailer",
                "--input",
                input,
                "--output-dir",
                input,
                "--",
                "t",
            ]),
        ),
        (
            "no program",
            words(&["thumbnailer", "--input", input, "--output-dir", out, "--"]),
        ),
        (
            "a filter for a thumbnailer",
            words(&[
                "thumbnailer",
                "--seccomp-fd",
                "3",
                "--input",
                input,
                "--output-dir",
                out,
                "--",
                "t",
            ]),
        ),
        (
            "a helper given an input",
            words(&["helper", "--program", input, "--input", input, "--"]),
        ),
        (
            "a relative helper",
            words(&["helper", "--program", "helper", "--"]),
        ),
    ] {
        assert!(parse(&arguments).is_err(), "{case} was accepted");
    }
}

/// Runs the launcher with `arguments`, handing it `extra` open (close-on-exec
/// cleared) when given.
fn run_launcher(arguments: Vec<OsString>, extra: Option<&fs::File>) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(env!("CARGO_BIN_EXE_better-files-sandbox"));
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // As Better Files' own start does: nothing this test process holds (a
    // build lock it inherited, say) reaches the launcher, only `extra`.
    let extra_fd = extra.map(|file| file.as_raw_fd());
    // SAFETY: close_range and fcntl only, between fork and exec.
    unsafe {
        command.pre_exec(move || {
            libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            );
            if let Some(fd) = extra_fd {
                libc::fcntl(fd, libc::F_SETFD, 0);
            }
            Ok(())
        });
    }
    command.output().unwrap()
}

fn said(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A caller that hands the launcher any descriptor beyond the standard three
/// (an allow-all filter, an open folder) is refused before anything runs.
#[test]
fn a_descriptor_from_the_caller_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir.path().join("allow-all.bpf");
    // The 8-byte filter that allows everything, as an attacker would pass.
    fs::write(&held, [0x06, 0, 0, 0, 0x00, 0x00, 0xff, 0x7f]).unwrap();
    let file = fs::File::open(&held).unwrap();
    let refused = run_launcher(Request::Probe.launcher_arguments(), Some(&file));
    assert_eq!(refused.status.code(), Some(64), "{}", said(&refused));
    assert!(said(&refused).contains("refusing open descriptors"));
}

/// End to end, where bubblewrap can make a sandbox: the probe, a stand-in
/// thumbnailer writing where it may, `unshare -r` refused inside the sandbox
/// by the filter the launcher made itself, and a refusal with exit 64.
#[test]
fn the_launcher_makes_the_sandbox_it_is_asked_for_and_nothing_else() {
    test_prerequisites::require_that!(
        "bwrap (bubblewrap) able to make a sandbox",
        Command::new(files_sandbox::args::BWRAP)
            .args(files_sandbox::args::host_binds())
            .args(["--unshare-all", "--", "/usr/bin/true"])
            .status()
            .is_ok_and(|status| status.success())
    );
    let probe = run_launcher(Request::Probe.launcher_arguments(), None);
    assert!(probe.status.success(), "{}", said(&probe));

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("photo.heic");
    fs::write(&input, b"picture").unwrap();
    let output_dir = private_dir(dir.path());
    let made = run_launcher(
        Request::Thumbnailer {
            input: input.clone(),
            output_dir: output_dir.clone(),
            program: vec![
                "/bin/sh".into(),
                "-c".into(),
                "cp \"$1\" /tmp/thumbnail.png".into(),
                "thumbnailer".into(),
                files_sandbox::args::input_inside(&input),
            ],
        }
        .launcher_arguments(),
        None,
    );
    assert!(made.status.success(), "{}", said(&made));
    assert_eq!(
        fs::read(output_dir.join("thumbnail.png")).unwrap(),
        b"picture"
    );

    // A user namespace of its own inside the sandbox: refused by the filter.
    let unshare = run_launcher(
        Request::Helper {
            program: "/usr/bin/unshare".into(),
            arguments: vec!["-r".into(), "/usr/bin/true".into()],
        }
        .launcher_arguments(),
        None,
    );
    assert!(
        !unshare.status.success(),
        "unshare -r ran: {}",
        said(&unshare)
    );

    let refused = run_launcher(vec!["probe".into(), "--".into(), "/bin/sh".into()], None);
    assert_eq!(refused.status.code(), Some(64));
    assert!(said(&refused).starts_with("better-files-sandbox:"));
}
