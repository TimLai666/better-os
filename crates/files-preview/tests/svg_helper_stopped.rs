//! A drawing whose helper stops (a crash, a limit, a time-out) is tried
//! again next time: the grid's thumbnail cache gets no fail marker for it.
//! A test binary of its own, because the helper is named once per process.

use std::fs;
use std::path::PathBuf;

use files_preview::thumbnails::{Lookup, ThumbSize, ThumbnailCache};

#[test]
fn a_drawing_whose_helper_stopped_is_not_marked_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    // A stand-in helper reached through a link the test makes: it exits with
    // a code the real one never uses, as a crash would.
    let failing = dir.path().join("helper-fails");
    std::os::unix::fs::symlink("/bin/false", &failing).unwrap();
    files_preview::svg::set_helper(PathBuf::from(&failing));
    let cache = ThumbnailCache::at(dir.path().join("thumbnails"));
    let drawing = dir.path().join("logo.svg");
    fs::write(
        &drawing,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#,
    )
    .unwrap();
    assert_eq!(cache.make(&drawing, ThumbSize::Large, &[]), None);
    assert_eq!(cache.lookup(&drawing, ThumbSize::Large), Lookup::Missing);
}
