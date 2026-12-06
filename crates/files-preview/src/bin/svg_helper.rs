//! The drawing helper on its own, for files-preview's tests: Better Files'
//! two programs are their own helper (`files_preview::svg::helper_main` is
//! the first thing their `main` does), and a test in this crate has neither,
//! so it names this program with `files_preview::svg::set_helper`. Not
//! packaged.

fn main() {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().collect();
    std::process::exit(files_preview::svg::helper_main(&arguments).unwrap_or(2));
}
