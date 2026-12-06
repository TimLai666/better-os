//! Ticket 330: the running system's drive is drawn with the running
//! distribution's own logo, the icon its os-release names (`LOGO=`), found
//! by the shared icon theme rule, and with no logo at all otherwise.

use better_core::host::os_release_field;
use better_core::icon_theme::{IconSearch, distribution_logo};

const ZORIN: &str = "NAME=\"Zorin OS\"\nID=zorin\nID_LIKE=\"ubuntu debian\"\nLOGO=zorin-logo\n";
const UBUNTU: &str = "NAME=\"Ubuntu\"\nID=ubuntu\nLOGO=ubuntu-logo\n";
const NONE: &str = "NAME=\"Plain Linux\"\nID=plain\n";

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"8\" r=\"8\"/></svg>\n";

fn share() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    // Zorin OS ships its logo in pixmaps.
    std::fs::create_dir_all(root.path().join("pixmaps")).unwrap();
    std::fs::write(root.path().join("pixmaps/zorin-logo.svg"), SVG).unwrap();
    // A theme that keeps a distribution's logo with the places.
    let places = root.path().join("icons/hicolor/scalable/places");
    std::fs::create_dir_all(&places).unwrap();
    std::fs::write(places.join("ubuntu-logo.svg"), SVG).unwrap();
    root
}

fn logo(os_release: &str, search: &IconSearch) -> Option<std::path::PathBuf> {
    distribution_logo(os_release_field(os_release, "LOGO").as_deref(), search)
}

#[test]
fn zorin_and_ubuntu_find_their_own_logo() {
    let root = share();
    let search = IconSearch::new(vec![root.path().to_path_buf()], Vec::new());
    assert_eq!(
        logo(ZORIN, &search),
        Some(root.path().join("pixmaps/zorin-logo.svg"))
    );
    assert_eq!(
        logo(UBUNTU, &search),
        Some(
            root.path()
                .join("icons/hicolor/scalable/places/ubuntu-logo.svg")
        )
    );
}

#[test]
fn no_logo_named_or_none_found_is_no_logo() {
    let root = share();
    let search = IconSearch::new(vec![root.path().to_path_buf()], Vec::new());
    assert_eq!(logo(NONE, &search), None);
    assert_eq!(logo("LOGO=fedora-logo-icon\n", &search), None);
    // A path is not an icon name: os-release cannot point the lookup at a
    // file of its own choosing.
    let path = root.path().join("pixmaps/zorin-logo.svg");
    assert_eq!(logo(&format!("LOGO={}\n", path.display()), &search), None);
    assert_eq!(logo("LOGO=../pixmaps/zorin-logo\n", &search), None);
    // The same machine with no icons at all.
    let empty = tempfile::tempdir().unwrap();
    let bare = IconSearch::new(vec![empty.path().to_path_buf()], Vec::new());
    assert_eq!(logo(ZORIN, &bare), None);
}
