//! The seccomp filters: gnome-desktop's for everything in the sandbox, and
//! the builder `files-preview` makes the drawing helper's allow-list with.

const BPF_LD_W_ABS: u16 = 0x20;
const BPF_JEQ_K: u16 = 0x15;
const BPF_JGE_K: u16 = 0x35;
const BPF_JSET_K: u16 = 0x45;
const BPF_RET_K: u16 = 0x06;
pub const RET_ALLOW: u32 = 0x7fff_0000;
pub const RET_KILL_PROCESS: u32 = 0x8000_0000;
pub const RET_ERRNO: u32 = 0x0005_0000;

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
#[derive(Default)]
pub struct BpfFilter(Vec<(u16, u8, u8, u32)>);

/// The private name the filters below use.
type Filter = BpfFilter;

impl BpfFilter {
    pub fn new() -> Self {
        Self(Vec::new())
    }
    fn load(&mut self, offset: u32) {
        self.0.push((BPF_LD_W_ABS, 0, 0, offset));
    }
    pub fn ret(&mut self, value: u32) {
        self.0.push((BPF_RET_K, 0, 0, value));
    }
    /// If the accumulator is `k`, return `value`; else go on.
    fn when_equal_return(&mut self, k: u32, value: u32) {
        self.0.push((BPF_JEQ_K, 0, 1, k));
        self.ret(value);
    }
    /// Ends the process on another architecture's call table (and, on
    /// x86-64, refuses the x32 table), then loads the call number.
    pub fn require_native_architecture(&mut self) {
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
    pub fn when_call_return(&mut self, call: i64, value: u32) {
        self.when_equal_return(call as u32, value);
    }
    /// The program as the bytes of a `struct sock_filter` array.
    pub fn bytes(&self) -> Vec<u8> {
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
