//! `better-files-sandbox`, installed as `/usr/libexec/better-files/sandbox`
//! (ticket 331, ADR 0049): the one program the `better-files-sandbox`
//! AppArmor profile lets make a user namespace. It refuses to run with any
//! descriptor beyond the standard three, checks its request
//! (`files_sandbox::launcher::parse`), makes gnome-desktop's seccomp filter
//! itself in a memory file, and runs `/usr/bin/bwrap` with the arguments that
//! request stands for and an empty environment; anything else is refused
//! with exit 64. It never runs anything outside bubblewrap, and it is built
//! statically, so no `LD_PRELOAD` or library path of its caller's is loaded
//! into it.

use std::os::unix::process::CommandExt;

fn refuse(why: &str) -> ! {
    eprintln!("better-files-sandbox: {why}");
    std::process::exit(64);
}

fn main() {
    let extra = files_sandbox::launcher::extra_descriptors();
    if !extra.is_empty() {
        refuse(&format!(
            "refusing open descriptors {extra:?} from the caller"
        ));
    }
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let request = match files_sandbox::launcher::parse(&arguments) {
        Ok(request) => request,
        Err(why) => refuse(&why),
    };
    let filter = match files_sandbox::launcher::filter_descriptor() {
        Ok(fd) => fd,
        Err(why) => {
            eprintln!("better-files-sandbox: {why}");
            std::process::exit(65);
        }
    };
    let error = std::process::Command::new(files_sandbox::args::BWRAP)
        .args(request.bwrap_arguments(filter))
        .env_clear()
        .exec();
    eprintln!(
        "better-files-sandbox: {} could not be run: {error}",
        files_sandbox::args::BWRAP
    );
    std::process::exit(65);
}
