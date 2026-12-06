//! The launcher (ticket 331, ADR 0049): it makes the three sandboxes Better
//! Files asks for, exactly as `files_sandbox::args` builds them, and refuses
//! everything else.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use files_sandbox::launcher::{Request, parse};

/// A descriptor holding the filter, open in this process (close-on-exec
/// cleared for the launcher's run in `run_launcher`).
fn filter_file(dir: &Path) -> fs::File {
    let path = dir.join("filter.bpf");
    fs::File::create(&path)
        .unwrap()
        .write_all(&files_sandbox::seccomp::seccomp_program())
        .unwrap();
    fs::File::open(&path).unwrap()
}

fn private_dir(dir: &Path) -> std::path::PathBuf {
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o700)).unwrap();
    out
}

#[test]
fn a_request_reads_back_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let filter = filter_file(dir.path());
    let fd = filter.as_raw_fd();
    let input = dir.path().join("a.heic");
    fs::write(&input, b"x").unwrap();
    let output_dir = private_dir(dir.path());
    for request in [
        Request::Probe { seccomp_fd: fd },
        Request::Thumbnailer {
            seccomp_fd: fd,
            input: input.clone(),
            output_dir: output_dir.clone(),
            program: vec!["heif-thumbnailer".into(), "%i".into()],
        },
        Request::Helper {
            seccomp_fd: fd,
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
    let filter = filter_file(dir.path());
    let fd = filter.as_raw_fd().to_string();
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
        ("an unknown request", words(&["shell", "--seccomp-fd", &fd])),
        ("no filter", words(&["probe"])),
        (
            "a closed descriptor",
            words(&["probe", "--seccomp-fd", "999"]),
        ),
        (
            "a standard descriptor",
            words(&["probe", "--seccomp-fd", "1"]),
        ),
        (
            "a probe with more",
            words(&["probe", "--seccomp-fd", &fd, "--", "/bin/sh"]),
        ),
        (
            "an unknown option",
            words(&["probe", "--seccomp-fd", &fd, "--bind", "/"]),
        ),
        (
            "a repeated option",
            words(&["probe", "--seccomp-fd", &fd, "--seccomp-fd", &fd]),
        ),
        (
            "a relative input",
            words(&[
                "thumbnailer",
                "--seccomp-fd",
                &fd,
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
                "--seccomp-fd",
                &fd,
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
                "--seccomp-fd",
                &fd,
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
                "--seccomp-fd",
                &fd,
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
            words(&[
                "thumbnailer",
                "--seccomp-fd",
                &fd,
                "--input",
                input,
                "--output-dir",
                out,
                "--",
            ]),
        ),
        (
            "a helper given an input",
            words(&[
                "helper",
                "--seccomp-fd",
                &fd,
                "--program",
                input,
                "--input",
                input,
                "--",
            ]),
        ),
        (
            "a relative helper",
            words(&["helper", "--seccomp-fd", &fd, "--program", "helper", "--"]),
        ),
    ] {
        assert!(parse(&arguments).is_err(), "{case} was accepted");
    }
}

fn run_launcher(arguments: Vec<OsString>, filter: &fs::File) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    let fd = filter.as_raw_fd();
    let mut command = Command::new(env!("CARGO_BIN_EXE_better-files-sandbox"));
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: fcntl only, between fork and exec.
    unsafe {
        command.pre_exec(move || {
            libc::fcntl(fd, libc::F_SETFD, 0);
            Ok(())
        });
    }
    command.output().unwrap()
}

/// End to end, where bubblewrap can make a sandbox: the probe, a stand-in
/// thumbnailer writing where it may, and a refusal with exit 64 that runs
/// nothing.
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
    let dir = tempfile::tempdir().unwrap();
    let filter = filter_file(dir.path());
    let fd = filter.as_raw_fd();
    let probe = run_launcher(
        Request::Probe { seccomp_fd: fd }.launcher_arguments(),
        &filter,
    );
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    // bubblewrap reads the filter to its end: each run gets its own.
    drop(filter);
    fs::remove_file(dir.path().join("filter.bpf")).unwrap();
    let filter = filter_file(dir.path());
    let fd = filter.as_raw_fd();

    let input = dir.path().join("photo.heic");
    fs::write(&input, b"picture").unwrap();
    let output_dir = private_dir(dir.path());
    let made = run_launcher(
        Request::Thumbnailer {
            seccomp_fd: fd,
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
        &filter,
    );
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    assert_eq!(
        fs::read(output_dir.join("thumbnail.png")).unwrap(),
        b"picture"
    );
    drop(filter);
    fs::remove_file(dir.path().join("filter.bpf")).unwrap();
    let filter = filter_file(dir.path());
    let fd = filter.as_raw_fd();

    let refused = run_launcher(
        vec![
            "probe".into(),
            "--seccomp-fd".into(),
            fd.to_string().into(),
            "--".into(),
            "/bin/sh".into(),
        ],
        &filter,
    );
    assert_eq!(refused.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&refused.stderr).starts_with("better-files-sandbox:"));
}
