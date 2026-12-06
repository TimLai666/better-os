//! Installed thumbnailers run in a bubblewrap sandbox, the way GNOME runs
//! them (ticket 331; `engineering/specs/files-preview-policy.md`, "Preview:
//! pictures").
//!
//! A thumbnailer is a program from another package fed a file that came from
//! anywhere, so it gets what gnome-desktop gives it
//! (`libgnome-desktop/gnome-desktop-thumbnail-script.c`, `add_bwrap` at lines
//! 676-781 and `setup_seccomp` at 352-640 of gnome-desktop `master`, read
//! 2026-12-06), and a little less:
//!
//! - `/usr` read-only, with `/bin`, `/lib`, `/lib64` and `/sbin` as the
//!   symbolic links or read-only binds they are on the host (681-713), plus
//!   `/etc/ld.so.cache`, the fontconfig cache and `/etc/alternatives`
//!   (689, 718, 743), read-only. Nothing else of the host: no home folder,
//!   no `/etc` beyond those, no runtime folder, no session bus.
//! - every namespace unshared (`--unshare-all`, 750), so no network but a
//!   loopback of its own; `--die-with-parent` (751); its own `/proc` and a
//!   minimal `/dev` (746-747); the environment cleared and set to a few
//!   plain values (gnome-desktop keeps the caller's environment for bwrap
//!   itself and passes three debugging variables, 754-756, which are not
//!   passed here).
//! - the input file bound read-only under a fixed name keeping its extension
//!   (775-777), and one private, empty folder bound at `/tmp` as the only
//!   writable place (768-770), where it writes its picture.
//! - gnome-desktop's seccomp filter (365-443, the socket families at
//!   450-458, `modify_ldt` at 556): the calls that reach outside a sandbox
//!   (keyrings, mounts, new user namespaces, `ptrace`, `perf_event_open`,
//!   terminal injection with `TIOCSTI` and `TIOCLINUX`, `personality`)
//!   answer an error, and sockets other than local, IP and netlink cannot be
//!   made. A call from another architecture's table ends the process.
//! - and, beyond gnome-desktop: a new session (`--new-session`), a limit on
//!   its address space ([`ADDRESS_SPACE_LIMIT`]), and the time limit the
//!   caller gives, after which its whole process group is killed; the
//!   sandbox's own process namespace dies with it.
//!
//! Without bubblewrap nothing is run: the caller is told the sandbox is
//! missing, in words.

use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::CancelToken;

pub use files_sandbox::args::{
    BWRAP, HELPER_INSIDE, INPUT_INSIDE, LAUNCHER, OUTPUT_INSIDE, helper_arguments, input_inside,
    thumbnailer_arguments as arguments,
};
pub use files_sandbox::launcher::Request;
pub use files_sandbox::seccomp::seccomp_program;
pub(crate) use files_sandbox::seccomp::{BpfFilter, RET_ALLOW, RET_ERRNO, RET_KILL_PROCESS};

/// The most address space a thumbnailer may map: enough for a
/// 50-megapixel decode with a few threads' arenas, not enough to take the
/// machine's memory.
pub const ADDRESS_SPACE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;

/// Why a sandboxed program did not produce a picture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunError {
    /// bubblewrap is missing or cannot make a sandbox here; the reason in
    /// words.
    NoSandbox(String),
    /// The program failed or wrote nothing.
    Failed,
    /// It ran past its time and was ended: worth trying again.
    TimedOut,
    Cancelled,
}

/// How long the probe below may take before bubblewrap is taken not to work.
pub const PROBE_DEADLINE: Duration = Duration::from_secs(5);

/// Whether bubblewrap at `bwrap` can make the sandbox on this machine: it is
/// asked to make one and run `/usr/bin/true` in it, within
/// [`PROBE_DEADLINE`]. Tried once per process for the system's bubblewrap.
///
/// On a stock Ubuntu 24.04 it cannot, for a program with no AppArmor profile
/// of its own: `kernel.apparmor_restrict_unprivileged_userns` is 1
/// (`/usr/lib/sysctl.d/10-apparmor.conf`), Ubuntu ships no profile for
/// `/usr/bin/bwrap`, so the user namespace bubblewrap makes is confined by
/// `unprivileged_userns`, which denies every capability, and bubblewrap's
/// first privileged step inside it fails (setting up the loopback, then
/// mounting). The caller then says the sandbox cannot start, and runs
/// nothing.
pub fn usable(bwrap: &Path) -> Result<(), String> {
    route(bwrap).map(|_| ())
}

/// How a sandbox is made: through the launcher the package installs, which
/// the `better-files-sandbox` AppArmor profile lets make a user namespace
/// where they are restricted (ADR 0049), or with bubblewrap directly where
/// they are not. Either way the arguments are `files_sandbox::args`'s.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Route {
    Launcher(PathBuf),
    Direct(PathBuf),
}

impl Route {
    /// The command that makes the sandbox for `request`. Directly, bubblewrap
    /// reads the filter from `seccomp_fd`; the launcher takes no filter and
    /// no descriptor from its caller and makes gnome-desktop's itself.
    pub fn command(&self, request: &Request, seccomp_fd: i32) -> Command {
        match self {
            Route::Launcher(launcher) => {
                let mut command = Command::new(launcher);
                command.args(request.launcher_arguments());
                command
            }
            Route::Direct(bwrap) => {
                let mut command = Command::new(bwrap);
                command.args(request.bwrap_arguments(seccomp_fd));
                command
            }
        }
    }

    /// How [`start`] hands the filter over on this route.
    pub fn confinement(&self) -> Confinement {
        match self {
            Route::Launcher(_) => Confinement::Launcher,
            Route::Direct(_) => Confinement::Bubblewrap,
        }
    }
}

/// The way this machine makes the sandbox, found once per process for the
/// system's bubblewrap: the launcher first where it is installed, then
/// bubblewrap itself; `Err` in words when neither can, and then nothing is
/// run.
pub fn route(bwrap: &Path) -> Result<Route, String> {
    static SYSTEM: OnceLock<Result<Route, String>> = OnceLock::new();
    if bwrap == Path::new(BWRAP) {
        SYSTEM
            .get_or_init(|| route_with(bwrap, Some(Path::new(LAUNCHER))))
            .clone()
    } else {
        route_with(bwrap, None)
    }
}

/// [`route`] with `launcher` in place of the installed one, uncached: for
/// tests.
pub fn route_with(bwrap: &Path, launcher: Option<&Path>) -> Result<Route, String> {
    let mut reasons = Vec::new();
    let candidates = launcher
        .filter(|launcher| launcher.is_file())
        .map(|launcher| Route::Launcher(launcher.to_path_buf()))
        .into_iter()
        .chain([Route::Direct(bwrap.to_path_buf())]);
    for candidate in candidates {
        match probe_route(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(why) => reasons.push(why),
        }
    }
    Err(reasons.join("; "))
}

/// Makes the probe's sandbox through `route`, within [`PROBE_DEADLINE`].
fn probe_route(route: &Route) -> Result<(), String> {
    let program = match route {
        Route::Launcher(path) | Route::Direct(path) => path.clone(),
    };
    if !program.is_file() {
        return Err(format!("{} is not installed", program.display()));
    }
    let mut started = start(
        route.confinement(),
        Limits {
            wall: PROBE_DEADLINE,
            ..THUMBNAILER_LIMITS
        },
        |_folder, fd| {
            let mut command = route.command(&Request::Probe, fd);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            command
        },
    )
    .map_err(|_| format!("{} cannot be started", program.display()))?;
    settle(&program, &mut started.child, PROBE_DEADLINE)
}

/// Runs `command` and waits at most `deadline` for it to succeed: the
/// probe [`usable`] makes, apart for tests.
pub fn probe_with(mut command: Command, deadline: Duration) -> Result<(), String> {
    let name = PathBuf::from(command.get_program());
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| format!("{} cannot be started: {error}", name.display()))?;
    settle(&name, &mut child, deadline)
}

/// Waits for the probe's `child`, in words.
fn settle(name: &Path, child: &mut std::process::Child, deadline: Duration) -> Result<(), String> {
    let status = match wait(child, deadline, None) {
        Ok(status) => status,
        Err(RunError::TimedOut) => {
            return Err(format!(
                "{} did not make a sandbox within {} seconds",
                name.display(),
                deadline.as_secs()
            ));
        }
        Err(_) => return Err(format!("{} could not be waited for", name.display())),
    };
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut std::io::Read::take(stderr, 2048), &mut said);
    }
    Err(format!(
        "{} cannot make a sandbox here: {}",
        name.display(),
        said.trim()
    ))
}

/// What one sandboxed or limited program may spend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// `RLIMIT_AS`, per process: a program that starts others is bounded by
    /// its time and by the sandbox's process namespace dying with it, not by
    /// a total.
    pub address_space: u64,
    /// `RLIMIT_CPU`, in seconds of CPU time; `None` leaves it to the wall
    /// clock.
    pub cpu_seconds: Option<u64>,
    /// `RLIMIT_FSIZE`: the largest file it may write.
    pub file_size: u64,
    /// The wall clock, after which its process group is killed.
    pub wall: Duration,
}

/// A thumbnailer's: [`ADDRESS_SPACE_LIMIT`], no file over 64 MiB (its picture
/// is far smaller), ten seconds.
pub const THUMBNAILER_LIMITS: Limits = Limits {
    address_space: ADDRESS_SPACE_LIMIT,
    cpu_seconds: None,
    file_size: 64 * 1024 * 1024,
    wall: Duration::from_secs(10),
};

/// A started program and what must live as long as it does.
pub struct Started {
    pub child: std::process::Child,
    /// The private folder holding the seccomp filter (and a thumbnailer's
    /// output); removed when dropped.
    pub folder: tempfile::TempDir,
}

/// How the filter reaches the program: bubblewrap reads it from a
/// descriptor; without bubblewrap the child installs it itself before exec.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confinement {
    /// bubblewrap run directly, reading the filter from the descriptor.
    Bubblewrap,
    /// Through the launcher, which takes no descriptor and makes its own
    /// filter: nothing above the standard three reaches it.
    Launcher,
    LimitsOnly,
}

/// Starts `command` in its own process group with `limits`, and the seccomp
/// filter: handed to bubblewrap through a descriptor (`Bubblewrap`, whose
/// arguments must name `seccomp_fd`), or installed by the child itself with
/// `no_new_privs` (`LimitsOnly`). `build` makes the command given the
/// folder and the filter's descriptor.
pub fn start(
    confinement: Confinement,
    limits: Limits,
    build: impl FnOnce(&Path, i32) -> Command,
) -> Result<Started, RunError> {
    // A folder of its own (0700, a name nobody can guess).
    let folder = tempfile::Builder::new()
        .prefix("better-files-sandbox-")
        .permissions(<fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700))
        .tempdir()
        .map_err(|_| RunError::Failed)?;
    let program = seccomp_program();
    let filter_path = folder.path().join("filter.bpf");
    fs::File::create(&filter_path)
        .and_then(|mut file| file.write_all(&program))
        .map_err(|_| RunError::Failed)?;
    let filter = fs::File::open(&filter_path).map_err(|_| RunError::Failed)?;
    let fd = filter.as_raw_fd();
    let mut command = build(folder.path(), fd);
    // Its own group, so a timeout ends what it started too.
    command.process_group(0);
    let instructions = (program.len() / 8) as u16;
    let filter_bytes = program;
    let cpu = limits.cpu_seconds;
    // SAFETY: between fork and exec only async-signal-safe calls are made:
    // `fcntl`, `setrlimit` and `prctl`/`seccomp`, on values computed before
    // the fork; nothing is allocated.
    unsafe {
        command.pre_exec(move || {
            let set = |resource: libc::__rlimit_resource_t, value: u64| {
                let limit = libc::rlimit {
                    rlim_cur: value as libc::rlim_t,
                    rlim_max: value as libc::rlim_t,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            };
            // Nothing this process holds open reaches the program: every
            // descriptor above the standard three is marked close-on-exec
            // (an inherited lock, another window's pipe), all at once where
            // the kernel can, one by one where it cannot.
            if libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
            {
                let mut highest = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                let top = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut highest) == 0 {
                    (highest.rlim_cur as i64).clamp(3, 65_536) as i32
                } else {
                    1024
                };
                for descriptor in 3..top {
                    libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
                }
            }
            set(libc::RLIMIT_AS, limits.address_space)?;
            set(libc::RLIMIT_FSIZE, limits.file_size)?;
            set(libc::RLIMIT_CORE, 0)?;
            if let Some(seconds) = cpu {
                set(libc::RLIMIT_CPU, seconds)?;
            }
            match confinement {
                Confinement::Bubblewrap => {
                    // bubblewrap reads the filter through this descriptor, so
                    // it must survive the exec; only this child sees it so.
                    if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Confinement::Launcher => {}
                Confinement::LimitsOnly => {
                    // It ends when the thread that started it does.
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let program = libc::sock_fprog {
                        len: instructions,
                        filter: filter_bytes.as_ptr() as *mut libc::sock_filter,
                    };
                    if libc::prctl(
                        libc::PR_SET_SECCOMP,
                        libc::SECCOMP_MODE_FILTER,
                        &program as *const libc::sock_fprog,
                    ) != 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                }
            }
            Ok(())
        });
    }
    let child = command.spawn().map_err(|_| RunError::Failed)?;
    drop(filter);
    Ok(Started { child, folder })
}

/// Waits for `child` at most `wall`, ending its process group on time-out or
/// when `cancel` is set. `Ok` carries its exit status.
pub fn wait(
    child: &mut std::process::Child,
    wall: Duration,
    cancel: Option<&CancelToken>,
) -> Result<std::process::ExitStatus, RunError> {
    let started = Instant::now();
    // A short program answers within a millisecond or two: look often at
    // first, then every ten milliseconds.
    let mut pause = Duration::from_micros(250);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Err(_) => return Err(RunError::Failed),
            Ok(None) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    crate::viewer::end_group(child);
                    return Err(RunError::Cancelled);
                }
                if started.elapsed() > wall {
                    crate::viewer::end_group(child);
                    return Err(RunError::TimedOut);
                }
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(10));
            }
        }
    }
}

/// Runs `program` (its words filled in with [`input_inside`] and
/// [`OUTPUT_INSIDE`]) on `input` in the sandbox, for at most `limit`, and
/// returns the folder (removed when dropped) and the PNG it wrote.
pub fn run(
    bwrap: &Path,
    program: &[String],
    input: &Path,
    limit: Duration,
    cancel: Option<&CancelToken>,
) -> Result<(tempfile::TempDir, PathBuf), RunError> {
    let route = route(bwrap).map_err(RunError::NoSandbox)?;
    if program.is_empty() {
        return Err(RunError::Failed);
    }
    let limits = Limits {
        wall: limit,
        ..THUMBNAILER_LIMITS
    };
    let mut started = start(route.confinement(), limits, |folder, fd| {
        // The only place it may write: private, as the launcher requires.
        let output_dir = folder.join("out");
        let _ = fs::create_dir(&output_dir);
        let _ = fs::set_permissions(
            &output_dir,
            <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
        );
        let mut command = route.command(
            &Request::Thumbnailer {
                input: input.to_path_buf(),
                output_dir,
                program: program.to_vec(),
            },
            fd,
        );
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    })?;
    let status = wait(&mut started.child, limits.wall, cancel)?;
    if !status.success() {
        return Err(RunError::Failed);
    }
    let picture = started.folder.path().join("out").join("thumbnail.png");
    // Only a regular file the program wrote counts; a link it left there
    // is never followed.
    match fs::symlink_metadata(&picture) {
        Ok(meta) if meta.file_type().is_file() => Ok((started.folder, picture)),
        _ => Err(RunError::Failed),
    }
}
