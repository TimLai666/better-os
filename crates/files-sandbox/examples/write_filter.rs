//! Writes the sandbox's seccomp filter to standard output, for a shell check
//! that hands it to the launcher (`--seccomp-fd`), as CI's AppArmor step
//! does.

use std::io::Write;

fn main() {
    std::io::stdout()
        .write_all(&files_sandbox::seccomp::seccomp_program())
        .expect("standard output");
}
