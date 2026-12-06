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

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::CancelToken;

/// The bubblewrap the package depends on.
pub const BWRAP: &str = "/usr/bin/bwrap";

/// The most address space a thumbnailer may map: enough for a
/// 50-megapixel decode with a few threads' arenas, not enough to take the
/// machine's memory.
pub const ADDRESS_SPACE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;

/// Where the input file is seen inside the sandbox, before its extension.
pub const INPUT_INSIDE: &str = "/input";
/// Where the thumbnailer writes, inside the sandbox.
pub const OUTPUT_INSIDE: &str = "/tmp/thumbnail.png";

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
    static SYSTEM: OnceLock<Result<(), String>> = OnceLock::new();
    let probe = || {
        if !bwrap.is_file() {
            return Err(format!("{} is not installed", bwrap.display()));
        }
        // The same sandbox a real run makes (its own /proc and /dev, a new
        // session, the seccomp filter), around `true`.
        let mut started = start(
            Confinement::Bubblewrap,
            Limits {
                wall: PROBE_DEADLINE,
                ..THUMBNAILER_LIMITS
            },
            |_folder, fd| {
                let mut words = base_arguments(fd);
                words.extend(["--", "/usr/bin/true"].map(OsString::from));
                let mut command = Command::new(bwrap);
                command
                    .args(words)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());
                command
            },
        )
        .map_err(|_| format!("{} cannot be started", bwrap.display()))?;
        settle(bwrap, &mut started.child, PROBE_DEADLINE)
    };
    if bwrap == Path::new(BWRAP) {
        SYSTEM.get_or_init(probe).clone()
    } else {
        probe()
    }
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

/// The host's system folders, read-only, as gnome-desktop binds them.
fn host_binds() -> Vec<String> {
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

/// The sandbox's fixed part: the host's system folders read-only, every
/// namespace unshared, a cleared environment, and the seccomp filter from
/// `seccomp_fd`.
fn base_arguments(seccomp_fd: i32) -> Vec<OsString> {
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
pub fn arguments(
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
    Bubblewrap,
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
    usable(bwrap).map_err(RunError::NoSandbox)?;
    if program.is_empty() {
        return Err(RunError::Failed);
    }
    let limits = Limits {
        wall: limit,
        ..THUMBNAILER_LIMITS
    };
    let mut started = start(Confinement::Bubblewrap, limits, |folder, fd| {
        let output_dir = folder.join("out");
        let _ = fs::create_dir(&output_dir);
        let mut command = Command::new(bwrap);
        command
            .args(arguments(program, input, &output_dir, fd))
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

// --- seccomp ----------------------------------------------------------------

const BPF_LD_W_ABS: u16 = 0x20;
const BPF_JEQ_K: u16 = 0x15;
const BPF_JGE_K: u16 = 0x35;
const BPF_JSET_K: u16 = 0x45;
const BPF_RET_K: u16 = 0x06;
pub(crate) const RET_ALLOW: u32 = 0x7fff_0000;
pub(crate) const RET_KILL_PROCESS: u32 = 0x8000_0000;
pub(crate) const RET_ERRNO: u32 = 0x0005_0000;

#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: u32 = 0xC000_00B7;

/// Offsets into `struct seccomp_data`.
const NR: u32 = 0;
const ARCH: u32 = 4;
const fn arg_low(index: u32) -> u32 {
    16 + 8 * index
}

/// The calls that answer EPERM whatever their arguments
/// (gnome-desktop-thumbnail-script.c 365-395, 440-443, 556).
fn denied() -> Vec<i64> {
    let mut calls = vec![
        libc::SYS_syslog,
        libc::SYS_acct,
        libc::SYS_quotactl,
        libc::SYS_add_key,
        libc::SYS_keyctl,
        libc::SYS_request_key,
        libc::SYS_move_pages,
        libc::SYS_mbind,
        libc::SYS_get_mempolicy,
        libc::SYS_set_mempolicy,
        libc::SYS_migrate_pages,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_perf_event_open,
        libc::SYS_ptrace,
    ];
    #[cfg(target_arch = "x86_64")]
    calls.extend([libc::SYS_uselib, libc::SYS_modify_ldt]);
    calls
}

/// The calls that answer ENOSYS, so a program falls back to an older one
/// the filter can see into (416-428).
fn not_implemented() -> Vec<i64> {
    vec![
        libc::SYS_clone3,
        libc::SYS_open_tree,
        libc::SYS_move_mount,
        libc::SYS_fsopen,
        libc::SYS_fsconfig,
        libc::SYS_fsmount,
        libc::SYS_fspick,
        libc::SYS_mount_setattr,
    ]
}

/// The socket families that may be made (450-458).
const SOCKET_FAMILIES: [u32; 5] = [
    libc::AF_UNSPEC as u32,
    libc::AF_UNIX as u32,
    libc::AF_INET as u32,
    libc::AF_INET6 as u32,
    libc::AF_NETLINK as u32,
];

/// A classic BPF program for seccomp, built one comparison at a time.
pub(crate) struct BpfFilter(Vec<(u16, u8, u8, u32)>);

/// The private name the filters below use.
type Filter = BpfFilter;

impl BpfFilter {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }
    fn load(&mut self, offset: u32) {
        self.0.push((BPF_LD_W_ABS, 0, 0, offset));
    }
    pub(crate) fn ret(&mut self, value: u32) {
        self.0.push((BPF_RET_K, 0, 0, value));
    }
    /// If the accumulator is `k`, return `value`; else go on.
    fn when_equal_return(&mut self, k: u32, value: u32) {
        self.0.push((BPF_JEQ_K, 0, 1, k));
        self.ret(value);
    }
    /// Ends the process on another architecture's call table (and, on
    /// x86-64, refuses the x32 table), then loads the call number.
    pub(crate) fn require_native_architecture(&mut self) {
        self.load(ARCH);
        self.0.push((BPF_JEQ_K, 1, 0, AUDIT_ARCH));
        self.ret(RET_KILL_PROCESS);
        self.load(NR);
        #[cfg(target_arch = "x86_64")]
        {
            self.0.push((BPF_JGE_K, 0, 1, 0x4000_0000));
            self.ret(RET_ERRNO | libc::ENOSYS as u32);
        }
    }
    /// With the call number loaded: if it is `call`, return `value`.
    pub(crate) fn when_call_return(&mut self, call: i64, value: u32) {
        self.when_equal_return(call as u32, value);
    }
    /// The program as the bytes of a `struct sock_filter` array.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|(code, jt, jf, k)| {
                let mut bytes = Vec::with_capacity(8);
                bytes.extend_from_slice(&code.to_ne_bytes());
                bytes.push(*jt);
                bytes.push(*jf);
                bytes.extend_from_slice(&k.to_ne_bytes());
                bytes
            })
            .collect()
    }
}

/// The filter as the bytes of a `struct sock_filter` array, which bubblewrap
/// reads from `--seccomp FD`.
pub fn seccomp_program() -> Vec<u8> {
    let mut filter = Filter::new();
    // Another architecture's call table is not this one: end the process.
    // The x32 table shares the architecture and sets bit 30.
    filter.require_native_architecture();
    for call in denied() {
        filter.when_equal_return(call as u32, RET_ERRNO | libc::EPERM as u32);
    }
    for call in not_implemented() {
        filter.when_equal_return(call as u32, RET_ERRNO | libc::ENOSYS as u32);
    }
    // personality: only plain Linux (442).
    filter
        .0
        .push((BPF_JEQ_K, 0, 4, libc::SYS_personality as u32));
    filter.load(arg_low(0));
    filter.when_equal_return(0, RET_ALLOW);
    filter.ret(RET_ERRNO | libc::EPERM as u32);
    filter.load(NR);
    // clone with CLONE_NEWUSER (399-402): the flags are the first argument
    // on both architectures built.
    filter.0.push((BPF_JEQ_K, 0, 3, libc::SYS_clone as u32));
    filter.load(arg_low(0));
    filter
        .0
        .push((BPF_JSET_K, 0, 1, libc::CLONE_NEWUSER as u32));
    filter.ret(RET_ERRNO | libc::EPERM as u32);
    filter.load(NR);
    // ioctl TIOCSTI and TIOCLINUX (406-410).
    filter.0.push((BPF_JEQ_K, 0, 5, libc::SYS_ioctl as u32));
    filter.load(arg_low(1));
    filter.when_equal_return(libc::TIOCSTI as u32, RET_ERRNO | libc::EPERM as u32);
    filter.when_equal_return(libc::TIOCLINUX as u32, RET_ERRNO | libc::EPERM as u32);
    filter.load(NR);
    // socket: only the families above (594-613).
    let families = SOCKET_FAMILIES.len() as u8;
    filter
        .0
        .push((BPF_JEQ_K, 0, families + 2, libc::SYS_socket as u32));
    filter.load(arg_low(0));
    for (index, family) in SOCKET_FAMILIES.iter().enumerate() {
        // Equal: jump over the remaining comparisons and the refusal to the
        // final allow.
        let skip = (SOCKET_FAMILIES.len() - index) as u8;
        filter.0.push((BPF_JEQ_K, skip, 0, *family));
    }
    filter.ret(RET_ERRNO | libc::EAFNOSUPPORT as u32);
    filter.ret(RET_ALLOW);
    filter.bytes()
}
