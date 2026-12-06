//! `better-files-sandbox`, installed as `/usr/libexec/better-files/sandbox`
//! (ticket 331, ADR 0049): the one program the `better-files-sandbox`
//! AppArmor profile lets make a user namespace. It checks its request
//! (`files_sandbox::launcher::parse`) and runs `/usr/bin/bwrap` with the
//! arguments that request stands for, with an empty environment; anything
//! else is refused with exit 64. It never runs anything outside bubblewrap.

use std::os::unix::process::CommandExt;

fn main() {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let request = match files_sandbox::launcher::parse(&arguments) {
        Ok(request) => request,
        Err(why) => {
            eprintln!("better-files-sandbox: {why}");
            std::process::exit(64);
        }
    };
    let error = std::process::Command::new(files_sandbox::args::BWRAP)
        .args(request.bwrap_arguments())
        .env_clear()
        .exec();
    eprintln!(
        "better-files-sandbox: {} could not be run: {error}",
        files_sandbox::args::BWRAP
    );
    std::process::exit(65);
}
