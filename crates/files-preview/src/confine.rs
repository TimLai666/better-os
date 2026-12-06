//! What the drawing helper does to itself before it reads a drawing
//! (ticket 331, third review): whatever started it, and whether or not
//! bubblewrap could make a sandbox around it.
//!
//! - `no_new_privs`, so nothing it could execute gains a privilege.
//! - Landlock with every filesystem right handled and no rule, so it can open
//!   no file at all, not even `/proc/self`; on a kernel with Landlock ABI 4 or
//!   later no TCP bind or connect either, and with ABI 6 or later no
//!   abstract Unix socket or signal outside its own domain. A kernel without
//!   Landlock keeps the rest; [`Report::landlock`] says so.
//! - A seccomp allow-list of exactly what reading standard input, drawing
//!   with usvg and resvg, and writing standard output use (measured with
//!   `strace`, see `ALLOWED`); every other call answers `EPERM`: no `open`,
//!   no `socket` or `connect`, no `execve`, no `fork`, `clone` or `setsid`,
//!   no signals to anyone. A call from another architecture's table ends
//!   the process.

use crate::sandbox::{BpfFilter, RET_ALLOW, RET_ERRNO, RET_KILL_PROCESS};

/// What confinement the helper got.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    /// The Landlock ABI version applied, or why there is none.
    pub landlock: Result<i64, String>,
}

/// The calls the drawing helper may make once it has confined itself.
fn allowed() -> Vec<i64> {
    vec![
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_brk,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_getrandom,
        libc::SYS_clock_gettime,
        libc::SYS_sched_yield,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigaction,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_gettid,
        libc::SYS_getpid,
    ]
}

/// The allow-list as the bytes of a `struct sock_filter` array.
pub fn allow_list_program() -> Vec<u8> {
    let mut filter = BpfFilter::new();
    filter.require_native_architecture();
    for call in allowed() {
        filter.when_call_return(call, RET_ALLOW);
    }
    filter.ret(RET_ERRNO | libc::EPERM as u32);
    let _ = RET_KILL_PROCESS;
    filter.bytes()
}

/// Confines the calling process for drawing; see the module. `Err` when the
/// seccomp allow-list could not be installed, in which case nothing may be
/// drawn.
pub fn drawing_process() -> Result<Report, String> {
    // SAFETY: plain system calls on values owned here.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(format!("no_new_privs: {}", std::io::Error::last_os_error()));
        }
    }
    let landlock = landlock();
    let program = allow_list_program();
    let fprog = libc::sock_fprog {
        len: (program.len() / 8) as u16,
        filter: program.as_ptr() as *mut libc::sock_filter,
    };
    // SAFETY: `fprog` points into `program`, alive for the call.
    let installed = unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &fprog as *const libc::sock_fprog,
        )
    };
    if installed != 0 {
        return Err(format!("seccomp: {}", std::io::Error::last_os_error()));
    }
    Ok(Report { landlock })
}

/// Landlock with every right it knows handled and no rule: no file may be
/// opened, and, where the kernel's ABI has them, no TCP bind or connect and
/// no abstract socket or signal outside.
fn landlock() -> Result<i64, String> {
    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
        handled_access_net: u64,
        scoped: u64,
    }
    const CREATE_RULESET_VERSION: u32 = 1;
    // SAFETY: the version query takes no attribute.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    if abi < 1 {
        return Err(format!(
            "this kernel has no Landlock ({})",
            std::io::Error::last_os_error()
        ));
    }
    let mut fs = (1u64 << 13) - 1;
    if abi >= 2 {
        fs |= 1 << 13; // REFER
    }
    if abi >= 3 {
        fs |= 1 << 14; // TRUNCATE
    }
    if abi >= 5 {
        fs |= 1 << 15; // IOCTL_DEV
    }
    let attr = RulesetAttr {
        handled_access_fs: fs,
        handled_access_net: if abi >= 4 { 0b11 } else { 0 },
        scoped: if abi >= 6 { 0b11 } else { 0 },
    };
    let size = if abi >= 6 {
        24usize
    } else if abi >= 4 {
        16
    } else {
        8
    };
    // SAFETY: `attr` lives for the call and `size` covers only its fields
    // the kernel's ABI knows.
    let ruleset = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr as *const RulesetAttr,
            size,
            0u32,
        )
    };
    if ruleset < 0 {
        return Err(format!("landlock: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: `ruleset` is the descriptor just made; closed after.
    let restricted = unsafe {
        let restricted = libc::syscall(libc::SYS_landlock_restrict_self, ruleset as i32, 0u32);
        libc::close(ruleset as i32);
        restricted
    };
    if restricted != 0 {
        return Err(format!("landlock: {}", std::io::Error::last_os_error()));
    }
    Ok(abi)
}
