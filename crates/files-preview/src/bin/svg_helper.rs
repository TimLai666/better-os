//! The drawing helper on its own, for files-preview's tests: Better Files'
//! two programs are their own helper (`files_preview::svg::helper_main` is
//! the first thing their `main` does), and a test in this crate has neither,
//! so it names this program with `files_preview::svg::set_helper`. Not
//! packaged.
//!
//! With `--probe FILE` it reports, from inside, what a drawing helper can
//! reach: the descriptors it was handed, then, after confining itself
//! exactly as the helper does, its seccomp and `no_new_privs` state and
//! whether it can read `FILE`, make an internet socket, start a program or
//! start a process.

use std::io::{Read, Write};

fn main() {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if arguments.get(1).is_some_and(|flag| flag == "--probe") {
        std::process::exit(probe(arguments.get(2)));
    }
    std::process::exit(files_preview::svg::helper_main(&arguments).unwrap_or(2));
}

fn probe(file: Option<&std::ffi::OsString>) -> i32 {
    let mut lines = Vec::new();
    let mut descriptors: Vec<u32> = std::fs::read_dir("/proc/self/fd")
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    descriptors.sort_unstable();
    // The listing's own descriptor is gone by now; drop what is not open.
    descriptors.retain(|fd| {
        // SAFETY: F_GETFD on a number only asks.
        unsafe { libc::fcntl(*fd as i32, libc::F_GETFD) != -1 }
    });
    lines.push(format!(
        "fds {}",
        descriptors
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    ));
    // Opened before, read after: /proc writes the state at the time of the
    // read.
    let mut status = std::fs::File::open("/proc/self/status").ok();
    let report = files_preview::confine::drawing_process();
    lines.push(format!("confined {}", report.is_ok()));
    if let Ok(report) = &report {
        lines.push(format!("landlock {:?}", report.landlock.is_ok()));
    }
    let mut text = String::new();
    if let Some(status) = status.as_mut() {
        let _ = status.read_to_string(&mut text);
    }
    for key in ["Seccomp:", "NoNewPrivs:"] {
        let value = text
            .lines()
            .find(|line| line.starts_with(key))
            .map(|line| line[key.len()..].trim().to_string())
            .unwrap_or_default();
        lines.push(format!("{} {value}", key.trim_end_matches(':')));
    }
    let readable = file.is_some_and(|file| std::fs::read(file).is_ok());
    lines.push(format!("file-readable {readable}"));
    lines.push(format!(
        "proc-readable {}",
        std::fs::read("/proc/self/status").is_ok()
    ));
    // SAFETY: plain system calls; anything made is closed.
    let socket = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd >= 0 {
            libc::close(fd);
        }
        fd >= 0
    };
    lines.push(format!("inet-socket {socket}"));
    // SAFETY: a fork the child of which only exits; execv of a constant.
    let forked = unsafe {
        let pid = libc::fork();
        if pid == 0 {
            libc::_exit(0);
        }
        pid > 0
    };
    lines.push(format!("fork {forked}"));
    let program = c"/usr/bin/true";
    let argv = [program.as_ptr(), std::ptr::null()];
    // SAFETY: argv is a null-terminated array of C strings alive here; on
    // success this process is replaced, which the test sees as no report.
    let exec_errno = unsafe {
        libc::execv(program.as_ptr(), argv.as_ptr());
        *libc::__errno_location()
    };
    lines.push(format!("exec-refused {}", exec_errno != 0));
    let mut out = std::io::stdout().lock();
    let _ = out.write_all((lines.join("\n") + "\n").as_bytes());
    let _ = out.flush();
    0
}
