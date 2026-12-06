//! Ticket 35's view-model tests: Applications, Open With, devices, preview,
//! and search.
//!
//! None of them opens a window, and none of them touches the host's installed
//! applications or its plugged-in disks. The catalog is built from desktop-file
//! fixtures, the launcher is `app-catalog-platform`'s own recording spawner, and
//! the device link is a fake driven by the test — so what is proven is the
//! production path with exactly one thing replaced in each case.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use app_catalog_core::{
    Catalog, CatalogBuilder, DesktopId, DirectoryRank, EntryScope, ExecutableProbe, LaunchTarget,
    MimeType, SourceKind,
};
use app_catalog_platform::{RecordingSpawner, SessionEnvironment};
use files_core::{DirectoryModel, Entry, EntryKind, HiddenPreference, Location, SortOrder};
use files_operations::{ArchiveFormat, EngineConfig, JobEngine};
use files_platform::{MountTable, ReaderConfig, UserDirectories};
use storage_core::{DeviceStateKind, RemovalPolicy};
use storage_service::protocol::{BlockerReport, DeviceReport, StateReport, UnsafeRemovalReport};

use crate::apps::{CatalogHandle, ExecutableSummary, LaunchReport};
use crate::bookmarks::BookmarkStore;
use crate::devices::{
    CollectionMode, DeviceInventory, DeviceLink, DeviceNotice, MountedDevice, UnsafeRemoval,
    is_under, row_from, state_label,
};
use crate::i18n::{EN_US, ZH_TW};
use crate::openwith::{ChooserRequest, DefaultSource, OpenRoute, SessionDefaults, route_open_file};
use crate::prefs::{FilesPreferences, PreferenceStore};
use crate::preview::{PreviewPanel, PreviewSlot};
use crate::reader::FilesReader;
use crate::session::{DeviceEvent, FilesSession, Notice, PendingDialog, SessionSetup};

// --- Catalog fixtures ----------------------------------------------------

const EDITOR: &str = "[Desktop Entry]\nType=Application\nName=Text Editor\nName[zh_TW]=文字編輯器\nComment=Edits text\nExec=editor %F\nMimeType=text/plain;text/markdown;\nCategories=Utility;TextEditor;\nActions=new-window;\n\n[Desktop Action new-window]\nName=New Window\nExec=editor --new-window\n";
const VIEWER: &str = "[Desktop Entry]\nType=Application\nName=Image Viewer\nExec=viewer %f\nMimeType=image/png;\nCategories=Graphics;\n";
const DAEMON: &str =
    "[Desktop Entry]\nType=Application\nName=Background Daemon\nExec=daemon\nNoDisplay=true\n";

struct AlwaysResolves;

impl ExecutableProbe for AlwaysResolves {
    fn resolve(&self, program: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/usr/bin").join(program))
    }
}

fn catalog_with(entries: &[(&str, &str)]) -> Catalog {
    let probe = AlwaysResolves;
    let mut builder = CatalogBuilder::new(&probe);
    let directory = DirectoryRank {
        rank: 0,
        scope: EntryScope::System,
    };
    for (id, contents) in entries {
        builder.add_entry(
            DesktopId::new(*id).expect("desktop id"),
            PathBuf::from(format!("/usr/share/applications/{id}")),
            &directory,
            contents.as_bytes(),
        );
    }
    builder.build()
}

fn full_catalog() -> CatalogHandle {
    CatalogHandle::with_catalog(
        SessionEnvironment::default(),
        catalog_with(&[
            ("org.example.Editor.desktop", EDITOR),
            ("org.example.Viewer.desktop", VIEWER),
            ("org.example.Daemon.desktop", DAEMON),
        ]),
    )
}

fn id(value: &str) -> DesktopId {
    DesktopId::new(value).expect("desktop id")
}

fn mime(value: &str) -> MimeType {
    MimeType::parse(value).expect("mime type")
}

// --- The fake device link ------------------------------------------------

/// A link the test drives directly.
///
/// It records what the window asked for and hands back whatever the test
/// queued, which is how a disconnect, a failed mount, and an unsafe removal are
/// all reachable without a real disk.
struct FakeLink {
    mode: Mutex<CollectionMode>,
    queued: Mutex<Vec<DeviceNotice>>,
    calls: Mutex<Vec<String>>,
    /// `None` until the fake's first device list, as a real link starts.
    mounted: Mutex<Option<Vec<MountedDevice>>>,
    /// A path whose existence is recorded with every started notice, which is
    /// how a test proves the notice came before the job's first write.
    watched: Mutex<Option<PathBuf>>,
    refuse_started: std::sync::atomic::AtomicBool,
}

impl FakeLink {
    fn new(mode: CollectionMode) -> Arc<Self> {
        Arc::new(Self {
            mode: Mutex::new(mode),
            queued: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            mounted: Mutex::new(Some(Vec::new())),
            watched: Mutex::new(None),
            refuse_started: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn mount(&self, object_path: &str, mount_point: &std::path::Path) {
        self.mounted
            .lock()
            .unwrap()
            .get_or_insert_with(Vec::new)
            .push(MountedDevice {
                object_path: object_path.to_string(),
                mount_point: mount_point.to_path_buf(),
            });
    }

    /// Takes the device list away, as if the link had not had one yet.
    fn take_inventory(&self) -> Option<Vec<MountedDevice>> {
        self.mounted.lock().unwrap().take()
    }

    fn set_inventory(&self, inventory: Option<Vec<MountedDevice>>) {
        *self.mounted.lock().unwrap() = inventory;
    }

    fn watch(&self, path: PathBuf) {
        *self.watched.lock().unwrap() = Some(path);
    }

    fn push(&self, notice: DeviceNotice) {
        self.queued.lock().unwrap().push(notice);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl DeviceLink for Arc<FakeLink> {
    fn mode(&self) -> CollectionMode {
        self.mode.lock().unwrap().clone()
    }
    fn request_mount(&self, object_path: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("mount {object_path}"));
    }
    fn request_eject(&self, object_path: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("eject {object_path}"));
    }
    fn request_refresh(&self) {
        self.calls.lock().unwrap().push("refresh".to_string());
    }
    fn poll(&self) -> Vec<DeviceNotice> {
        std::mem::take(&mut *self.queued.lock().unwrap())
    }
    fn mounted_devices(&self) -> Option<Vec<MountedDevice>> {
        self.mounted.lock().unwrap().clone()
    }
    fn operation_started(&self, object_path: &str, operation: &str) -> Result<(), String> {
        let written = self
            .watched
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|path| path.exists());
        self.calls.lock().unwrap().push(format!(
            "started {object_path} {operation} written={written}"
        ));
        if self
            .refuse_started
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err("the service is not answering".to_string());
        }
        Ok(())
    }
    fn operation_completed(&self, object_path: &str, operation: &str) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("completed {object_path} {operation}"));
        Ok(())
    }
    fn request_erase(&self, request: crate::devices::EraseRequest) {
        self.calls.lock().unwrap().push(match request {
            crate::devices::EraseRequest::Format {
                object_path,
                filesystem,
                label,
                ..
            } => format!("format {object_path} {} {label}", filesystem.udisks_type()),
            crate::devices::EraseRequest::WriteImage {
                object_path, image, ..
            } => {
                format!("write image {object_path} {}", image.display())
            }
        });
    }

    fn request_policy(&self, request: crate::policy::PolicyRequest) {
        self.calls.lock().unwrap().push(format!(
            "policy {} {} [{}]",
            request.object_path,
            request.policy.as_str(),
            request.acknowledged_risks.join(",")
        ));
    }
}

// --- Device report fixtures ----------------------------------------------

fn report(object_path: &str, mount_point: Option<&str>, state: StateReport) -> DeviceReport {
    DeviceReport {
        object_path: object_path.to_string(),
        device_path: "/dev/sdb1".to_string(),
        display_name: "USB Drive".to_string(),
        identity: "uuid:A1B2-C3D4".to_string(),
        identity_confidence: "stable".to_string(),
        filesystem: Some("vfat".to_string()),
        mount_point: mount_point.map(str::to_string),
        policy: RemovalPolicy::DirectRemoval,
        state,
        // On a drive the window has read and found free (see `rig`).
        drive: Some("/drives/a-stick".to_string()),
        drive_name: None,
        size: 0,
        whole_disk: false,
        erasing: false,
    }
}

/// Which drives hold the running system, as a window's own drive scan would
/// have read them: `held` is at `/`, every other drive is free.
fn system_drives(held: &[&str]) -> storage_platform::SystemDrives {
    let devices: Vec<storage_platform::PlatformDevice> = held
        .iter()
        .map(|drive| {
            let mut device = storage_platform::fake::usb_stick("/b/root", "/dev/sdz2", "root");
            device.drive.as_mut().unwrap().object_path = drive.to_string();
            device.mount_point = Some("/".into());
            device
        })
        .collect();
    storage_platform::SystemDrives::find(
        &devices,
        Some(&storage_platform::SystemSources::default()),
    )
}

fn ready() -> StateReport {
    StateReport::ReadyToUnplug {
        proven_at_millis: 1,
        flush_scope: Some("filesystem".to_string()),
        fully_corroborated: true,
        mounted: true,
    }
}

// --- Sessions ------------------------------------------------------------

struct Rig {
    _root: tempfile::TempDir,
    home: PathBuf,
    spawner: Arc<RecordingSpawner>,
    link: Arc<FakeLink>,
    catalog: CatalogHandle,
}

/// A session with a real catalog, a recording launcher, and a fake link.
fn rig(defaults: Vec<(String, DesktopId)>, mode: CollectionMode) -> (Rig, FilesSession) {
    rig_sized(defaults, mode, crate::app_sizes::ApplicationSizes::none())
}

/// [`rig`], with the Applications view's sizes read by `sizes`.
fn rig_sized(
    defaults: Vec<(String, DesktopId)>,
    mode: CollectionMode,
    sizes: crate::app_sizes::ApplicationSizes,
) -> (Rig, FilesSession) {
    let root = tempfile::tempdir().expect("temp dir");
    let home = root.path().join("home");
    fs::create_dir_all(home.join("Documents")).unwrap();
    fs::write(home.join("Documents/notes.txt"), b"hello world").unwrap();
    fs::write(home.join("Documents/photo.png"), b"not really a png").unwrap();
    fs::write(home.join("Documents/.secret"), b"hidden").unwrap();

    let catalog = full_catalog();
    let reader = Arc::new(
        FilesReader::new(ReaderConfig::new(), None, catalog.clone()).with_application_sizes(sizes),
    );
    let spawner = Arc::new(RecordingSpawner::new());
    let link = FakeLink::new(mode);
    let engine = Arc::new(JobEngine::new(EngineConfig {
        store: None,
        // A clash answered in a test never reaches the person's trash.
        displaced_trash: Some(root.path().join("Trash")),
        ..EngineConfig::default()
    }));

    let mut session = FilesSession::new(SessionSetup {
        start: Location::local(home.join("Documents")).unwrap(),
        preferences: FilesPreferences::default(),
        preference_store: PreferenceStore::at_path(root.path().join("prefs.json")),
        view_store: crate::settings_store::ViewStateStore::at_path(root.path().join("views.json")),
        bookmark_store: BookmarkStore::at_path(root.path().join("bookmarks")),
        directories: UserDirectories::from_values(Some(&home), None),
        mounts: MountTable::new(Vec::new()),
        reader,
        engine,
        catalog: catalog.clone(),
        defaults: Box::new(SessionDefaults::fixed(defaults)),
        spawner: Box::new(SharedSpawner(spawner.clone())),
        link: Box::new(link.clone()),
        preview: PreviewPanel::default(),
    });
    // As a window's drive scan finds a machine whose system is on no stick.
    session.devices.set_system(system_drives(&[]));
    (
        Rig {
            _root: root,
            home,
            spawner,
            link,
            catalog,
        },
        session,
    )
}

/// Lets the test keep a handle on the spawner the session owns.
struct SharedSpawner(Arc<RecordingSpawner>);

impl app_catalog_platform::ProcessSpawner for SharedSpawner {
    fn spawn(
        &self,
        invocation: &app_catalog_core::Invocation,
    ) -> Result<(), app_catalog_platform::PlatformError> {
        self.0.spawn(invocation)
    }
}

fn plain() -> (Rig, FilesSession) {
    rig(Vec::new(), CollectionMode::Service)
}

fn settle(session: &mut FilesSession) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while session.is_listing() && std::time::Instant::now() < deadline {
        session.pump();
        std::thread::yield_now();
    }
    session.pump();
    assert!(!session.is_listing(), "the listing never finished");
}

// =========================================================================
// Applications
// =========================================================================

#[test]
fn the_applications_location_lists_real_applications_by_localized_name() {
    let (_rig, mut session) = plain();
    session.navigate_to(Location::Applications);
    settle(&mut session);

    let names: Vec<String> = session
        .pane()
        .model()
        .iter_visible()
        .map(|entry| entry.name.clone())
        .collect();
    // The `NoDisplay` daemon is excluded; the two real applications are not.
    assert_eq!(names, ["Image Viewer", "Text Editor"]);

    // Every row is an application, and none of them has a path.
    for entry in session.pane().model().iter_visible() {
        assert_eq!(entry.kind, EntryKind::Application);
        assert_eq!(
            entry.as_local_path(),
            None,
            "no row exposes a .desktop file as if it were the application"
        );
    }
}

/// Sizes from a fixture, by desktop entry file name: the Editor is a
/// package, the Viewer has no owner. Counts how many applications it was
/// asked about.
fn fixture_sizes(asked: Arc<std::sync::atomic::AtomicUsize>) -> crate::app_sizes::ApplicationSizes {
    use files_core::{ApplicationSize, ApplicationSizeSource, ApplicationSizeUnknown};
    crate::app_sizes::ApplicationSizes::with_sizer(Arc::new(move |queries| {
        asked.fetch_add(queries.len(), std::sync::atomic::Ordering::SeqCst);
        queries
            .iter()
            .map(
                |query| match query.entry_path.file_name().and_then(|n| n.to_str()) {
                    Some("org.example.Editor.desktop") => ApplicationSize::Known {
                        bytes: 5 * 1024 * 1024,
                        source: ApplicationSizeSource::DebianPackage {
                            package: "editor".to_string(),
                        },
                        data: None,
                    },
                    _ => ApplicationSize::Unknown(ApplicationSizeUnknown::NoOwner),
                },
            )
            .collect()
    }))
}

fn sizes_by_name(session: &FilesSession) -> Vec<(String, files_core::ApplicationSize)> {
    session
        .pane()
        .model()
        .iter_visible()
        .map(|entry| match &entry.body {
            files_core::EntryBody::Application(facts) => (entry.name.clone(), facts.size.clone()),
            _ => panic!("not an application row"),
        })
        .collect()
}

#[test]
fn application_sizes_arrive_after_the_listing_are_read_once_and_sort() {
    use files_core::{ApplicationSize, ApplicationSizeUnknown};
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (_rig, mut session) = rig_sized(
        Vec::new(),
        CollectionMode::Service,
        fixture_sizes(Arc::clone(&asked)),
    );
    session.navigate_to(Location::Applications);
    settle(&mut session);
    // The listing does not wait for them.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while sizes_by_name(&session)
        .iter()
        .any(|(_, size)| *size == ApplicationSize::Pending)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the sizes never arrived"
        );
        session.pump();
        std::thread::yield_now();
    }
    let sizes = sizes_by_name(&session);
    assert_eq!(sizes[0].0, "Image Viewer");
    assert_eq!(
        sizes[0].1,
        ApplicationSize::Unknown(ApplicationSizeUnknown::NoOwner)
    );
    assert_eq!(sizes[1].1.bytes(), Some(5 * 1024 * 1024));
    // Every catalog record, the hidden daemon included, was asked about once.
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 3);

    // A size sort puts the measured one first and the unknown one after it.
    session.set_sort_key(files_core::SortKey::Size);
    let names: Vec<String> = sizes_by_name(&session)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(names, ["Text Editor", "Image Viewer"]);
    // Descending too: the one with no size stays after it.
    session.toggle_sort_direction();
    let names: Vec<String> = sizes_by_name(&session)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(names, ["Text Editor", "Image Viewer"]);
    session.toggle_sort_direction();

    // Listing again uses what is kept rather than asking again.
    session.reload();
    settle(&mut session);
    for _ in 0..20 {
        session.pump();
    }
    assert_eq!(sizes_by_name(&session)[0].1.bytes(), Some(5 * 1024 * 1024));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[test]
fn a_catalog_change_forgets_the_sizes_it_had() {
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (rig, mut session) = rig_sized(
        Vec::new(),
        CollectionMode::Service,
        fixture_sizes(Arc::clone(&asked)),
    );
    session.navigate_to(Location::Applications);
    settle(&mut session);
    let wait_for = |session: &mut FilesSession, count: usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while asked.load(std::sync::atomic::Ordering::SeqCst) < count
            || sizes_by_name(session)
                .iter()
                .any(|(_, size)| *size == files_core::ApplicationSize::Pending)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the sizes never arrived"
            );
            session.pump();
            std::thread::yield_now();
        }
    };
    wait_for(&mut session, 3);
    rig.catalog.replace(catalog_with(&[
        ("org.example.Editor.desktop", EDITOR),
        ("org.example.Viewer.desktop", VIEWER),
    ]));
    session.reload();
    settle(&mut session);
    wait_for(&mut session, 5);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 5);
}

#[test]
fn a_no_display_application_appears_only_when_hidden_entries_are_shown() {
    let (_rig, mut session) = plain();
    session.navigate_to(Location::Applications);
    settle(&mut session);
    // Hidden entries are a view setting of the place being looked at.
    session.toggle_hidden();
    settle(&mut session);
    let names: Vec<String> = session
        .pane()
        .model()
        .iter_visible()
        .map(|entry| entry.name.clone())
        .collect();
    assert!(names.contains(&"Background Daemon".to_string()));
}

#[test]
fn opening_an_application_row_launches_it_through_its_desktop_definition() {
    let (rig, mut session) = plain();
    session.navigate_to(Location::Applications);
    settle(&mut session);

    // "Image Viewer" sorts first.
    session.apply_selection(crate::content::SelectionInput::Click(1), 1);
    session.dispatch(crate::keys::Command::Open, 1, 10);

    let calls = rig.spawner.calls();
    assert_eq!(calls.len(), 1, "exactly one process was started");
    assert_eq!(calls[0].program, "editor");
    assert!(
        calls[0].arguments.is_empty(),
        "no file was passed, and no shell string was built: {:?}",
        calls[0]
    );
    assert_eq!(
        session.notice,
        Some(Notice::Launch(LaunchReport::Started {
            name: "Text Editor".to_string(),
            processes: 1
        }))
    );
    assert_eq!(
        session.location(),
        &Location::Applications,
        "launching does not navigate anywhere"
    );
}

#[test]
fn launching_an_application_that_was_uninstalled_says_so_rather_than_failing_silently() {
    let (rig, mut session) = plain();
    // The application is removed from the catalog between the row being drawn
    // and the click, which is exactly what an uninstall looks like.
    rig.catalog.replace(catalog_with(&[]));
    session.launch_application(&id("org.example.Editor.desktop"), None, &[]);
    assert_eq!(
        session.notice,
        Some(Notice::Launch(LaunchReport::NoSuchApplication {
            desktop_id: "org.example.Editor.desktop".to_string()
        }))
    );
    assert!(rig.spawner.calls().is_empty());
}

#[test]
fn view_details_reveals_source_metadata_including_where_the_entry_came_from() {
    let (_rig, mut session) = plain();
    session.show_details(&id("org.example.Editor.desktop"));
    let details = session.details.clone().expect("details");

    assert_eq!(details.name, "Text Editor");
    assert_eq!(details.comment.as_deref(), Some("Edits text"));
    assert_eq!(details.source_kind, SourceKind::Native);
    assert_eq!(details.scope, EntryScope::System);
    assert_eq!(
        details.source_path, "/usr/share/applications/org.example.Editor.desktop",
        "the diagnostic names the file, under a heading that says it is one"
    );
    assert_eq!(
        details.executable,
        ExecutableSummary::Resolved("/usr/bin/editor".to_string())
    );
    // The catalog normalizes the declared list, so the order is its order.
    assert_eq!(details.mime_types, ["text/markdown", "text/plain"]);
    assert_eq!(details.categories, ["Utility", "TextEditor"]);
    assert_eq!(
        details.actions,
        [("new-window".to_string(), "New Window".to_string())]
    );
    assert!(details.visible);

    session.close_details();
    assert!(session.details.is_none());
}

#[test]
fn open_new_window_uses_a_declared_action_and_nothing_else() {
    let (rig, mut session) = plain();
    session.open_new_window(&id("org.example.Editor.desktop"));
    let calls = rig.spawner.calls();
    assert_eq!(calls[0].arguments, ["--new-window"]);

    // The viewer declares no action, so Open New Window starts it normally
    // rather than inventing a flag.
    session.open_new_window(&id("org.example.Viewer.desktop"));
    let calls = rig.spawner.calls();
    assert_eq!(calls[1].program, "viewer");
    assert!(calls[1].arguments.is_empty());
}

#[test]
fn a_catalog_reload_is_visible_to_the_next_listing() {
    let (rig, mut session) = plain();
    session.navigate_to(Location::Applications);
    settle(&mut session);
    assert_eq!(session.pane().model().visible_len(), 2);

    let before = session.catalog_generation();
    rig.catalog
        .replace(catalog_with(&[("org.example.Editor.desktop", EDITOR)]));
    assert!(
        session.catalog_generation() > before,
        "the generation moves, which is what the window watches"
    );

    session.reload();
    settle(&mut session);
    let names: Vec<String> = session
        .pane()
        .model()
        .iter_visible()
        .map(|entry| entry.name.clone())
        .collect();
    assert_eq!(names, ["Text Editor"]);
}

#[test]
fn the_localized_name_follows_the_session_locale() {
    let zh = app_catalog_core::Locale::parse("zh_TW").expect("locale");
    let catalog = catalog_with(&[("org.example.Editor.desktop", EDITOR)]);
    let record = catalog.records().next().unwrap();
    assert_eq!(record.display_name(None), "Text Editor");
    assert_eq!(record.display_name(Some(&zh)), "文字編輯器");
}

// =========================================================================
// Open With
// =========================================================================

#[test]
fn double_click_uses_the_effective_default_handler() {
    let catalog = full_catalog();
    let handlers =
        SessionDefaults::fixed([("text/plain".to_string(), id("org.example.Editor.desktop"))]);
    let (route, source) = route_open_file(Some(&mime("text/plain")), &handlers, &catalog);
    assert_eq!(
        route,
        OpenRoute::LaunchWith {
            desktop_id: id("org.example.Editor.desktop"),
            mime: mime("text/plain")
        }
    );
    assert_eq!(source, DefaultSource::UserAssociation);
}

#[test]
fn a_file_type_with_no_default_opens_the_chooser_rather_than_doing_nothing() {
    let catalog = full_catalog();
    let handlers = SessionDefaults::fixed([]);
    let (route, source) = route_open_file(Some(&mime("text/plain")), &handlers, &catalog);
    assert_eq!(
        route,
        OpenRoute::AskChooser {
            mime: mime("text/plain")
        }
    );
    assert_eq!(source, DefaultSource::None);
}

#[test]
fn an_association_naming_an_uninstalled_application_is_told_apart_from_no_association() {
    let catalog = full_catalog();
    let handlers =
        SessionDefaults::fixed([("text/plain".to_string(), id("org.example.Gone.desktop"))]);
    let (route, source) = route_open_file(Some(&mime("text/plain")), &handlers, &catalog);
    assert!(matches!(route, OpenRoute::AskChooser { .. }));
    assert_eq!(
        source,
        DefaultSource::AssociationMissingApplication,
        "the two empty-looking cases are not the same and only one is worth saying"
    );
}

#[test]
fn a_file_whose_type_is_unknown_reports_that_rather_than_guessing_one() {
    let catalog = full_catalog();
    let handlers = SessionDefaults::fixed([]);
    let (route, source) = route_open_file(None, &handlers, &catalog);
    assert_eq!(route, OpenRoute::NoMimeType);
    assert_eq!(source, DefaultSource::None);
}

#[test]
fn opening_a_file_with_a_default_launches_it_with_the_file_as_an_argument() {
    let (rig, mut session) = rig(
        vec![("text/plain".to_string(), id("org.example.Editor.desktop"))],
        CollectionMode::Service,
    );
    let path = files_core::LocalPath::new(rig.home.join("Documents/notes.txt")).unwrap();
    session.open_file(&path, Some(&mime("text/plain")));

    let calls = rig.spawner.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, "editor");
    assert_eq!(
        calls[0].arguments,
        [rig.home.join("Documents/notes.txt").display().to_string()],
        "the file is an argument in a vector, never concatenated into a string"
    );
    assert!(session.chooser.is_none());
}

#[test]
fn the_chooser_is_embedded_with_the_files_resolved_mime_type() {
    let (rig, mut session) = plain();
    let path = files_core::LocalPath::new(rig.home.join("Documents/notes.txt")).unwrap();
    session.open_file(&path, Some(&mime("text/plain")));

    let request = session.chooser.clone().expect("the chooser was opened");
    assert_eq!(request.mime, mime("text/plain"));
    assert_eq!(request.display_name, "notes.txt");
    assert_eq!(
        request.target(),
        LaunchTarget::path(rig.home.join("Documents/notes.txt")).unwrap()
    );
    assert!(
        rig.spawner.calls().is_empty(),
        "opening the chooser launches nothing"
    );

    session.close_chooser(true);
    assert!(session.chooser.is_none());
}

#[test]
fn the_explicit_open_with_action_asks_even_when_a_default_exists() {
    let (rig, mut session) = rig(
        vec![("text/plain".to_string(), id("org.example.Editor.desktop"))],
        CollectionMode::Service,
    );
    settle(&mut session);
    // Give the entry a type, which the fixture reader does not detect.
    let index = session
        .pane()
        .model()
        .iter_visible()
        .position(|entry| entry.name == "notes.txt")
        .expect("notes.txt");
    let entry_id = session.pane().model().visible(index).unwrap().id();
    session
        .pane_mut()
        .model_mut()
        .selection_mut()
        .select_only(entry_id.clone());
    let entry = session.pane().model().get(&entry_id).unwrap().clone();
    let path = entry.as_local_path().unwrap().clone();

    session.open_with_selected();
    // No MIME type was detected by the fixture reader, so the honest answer is
    // that there is nothing to choose from.
    assert_eq!(session.notice, Some(Notice::NoMimeType));

    // With a type, the same action opens the chooser rather than launching.
    session.chooser = ChooserRequest::new(&path, mime("text/plain"));
    assert!(session.chooser.is_some());
    assert!(rig.spawner.calls().is_empty());
}

// =========================================================================
// Devices
// =========================================================================

#[test]
fn every_one_of_the_five_states_reads_in_the_issues_own_words_in_both_languages() {
    let cases = [
        (DeviceStateKind::ReadyToUnplug, Vec::new()),
        (DeviceStateKind::Writing, Vec::new()),
        (DeviceStateKind::Busy, vec!["gedit".to_string()]),
        (DeviceStateKind::PerformanceMode, Vec::new()),
        (DeviceStateKind::Unknown, Vec::new()),
    ];
    let english: Vec<String> = cases
        .iter()
        .map(|(state, blockers)| state_label(*state, blockers, &EN_US))
        .collect();
    assert_eq!(
        english,
        [
            "Ready to unplug",
            "Writing… Do not unplug",
            "In use by gedit",
            "Performance mode: eject before unplugging",
            "Removal status cannot be verified",
        ]
    );

    let chinese: Vec<String> = cases
        .iter()
        .map(|(state, blockers)| state_label(*state, blockers, &ZH_TW))
        .collect();
    assert_eq!(
        chinese,
        [
            "可以安全拔除",
            "寫入中… 請勿拔除",
            "gedit 正在使用",
            "效能模式：拔除前請先退出",
            "無法確認移除狀態",
        ]
    );
    // Every one of the ten is a different sentence.
    let mut all: Vec<&String> = english.iter().chain(chinese.iter()).collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 10);
}

#[test]
fn a_busy_device_whose_blocker_cannot_be_named_does_not_say_in_use_by_nothing() {
    assert_eq!(
        state_label(DeviceStateKind::Busy, &[], &EN_US),
        "In use by another application"
    );
    assert_eq!(
        state_label(DeviceStateKind::Busy, &[], &ZH_TW),
        "有其他應用程式正在使用"
    );
}

#[test]
fn only_writing_and_performance_mode_are_drawn_as_warnings() {
    let quiet = [
        DeviceStateKind::ReadyToUnplug,
        DeviceStateKind::Busy,
        DeviceStateKind::Unknown,
    ];
    for state in quiet {
        let row = row_from(report("/o", Some("/media/x"), state_report(state)));
        assert!(
            !row.is_warning(),
            "{state:?} must not turn the sidebar into a warning console"
        );
    }
    for state in [DeviceStateKind::Writing, DeviceStateKind::PerformanceMode] {
        let row = row_from(report("/o", Some("/media/x"), state_report(state)));
        assert!(row.is_warning());
    }
}

fn state_report(kind: DeviceStateKind) -> StateReport {
    match kind {
        DeviceStateKind::ReadyToUnplug => ready(),
        DeviceStateKind::Writing => StateReport::Writing {
            reason: "storage.writing.tracked_operation".to_string(),
            detail: "job-1".to_string(),
        },
        DeviceStateKind::Busy => StateReport::Busy {
            blockers: vec![BlockerReport::Process {
                pid: 42,
                name: Some("gedit".to_string()),
            }],
        },
        DeviceStateKind::PerformanceMode => StateReport::PerformanceMode {
            eject_required: true,
            active_write: false,
        },
        DeviceStateKind::Unknown => StateReport::Unknown {
            reason: "storage.unknown.not_yet_observed".to_string(),
            detail: String::new(),
        },
        DeviceStateKind::Disconnected => StateReport::Disconnected {
            unsafe_removal: None,
        },
    }
}

#[test]
fn only_ready_to_unplug_permits_direct_removal() {
    for state in [
        DeviceStateKind::Writing,
        DeviceStateKind::Busy,
        DeviceStateKind::PerformanceMode,
        DeviceStateKind::Unknown,
    ] {
        let row = row_from(report("/o", Some("/media/x"), state_report(state)));
        assert!(
            !row.permits_direct_removal(),
            "{state:?} is not a readiness claim"
        );
    }
    assert!(row_from(report("/o", Some("/media/x"), ready())).permits_direct_removal());
}

#[test]
fn a_busy_state_names_the_application_holding_the_device() {
    let row = row_from(report(
        "/o",
        Some("/media/x"),
        state_report(DeviceStateKind::Busy),
    ));
    assert_eq!(row.blockers, ["gedit"]);
    assert_eq!(row.state_label(&EN_US), "In use by gedit");
}

#[test]
fn with_no_link_no_device_claims_a_state() {
    let link = crate::devices::NoDeviceLink;
    assert!(matches!(link.mode(), CollectionMode::Unavailable { .. }));
    assert!(!link.mode().has_states());
    assert!(link.poll().is_empty());
}

#[test]
fn an_in_process_link_says_so_and_a_service_link_does_not() {
    assert_eq!(CollectionMode::Service.note(&EN_US), None);
    let (note, warn) = CollectionMode::InProcess {
        detail: "not on the bus".to_string(),
    }
    .note(&EN_US)
    .expect("a note");
    assert_eq!(note, EN_US.devices_in_process);
    assert!(warn, "collecting in this window is a caveat, not a status");
    assert_eq!(
        CollectionMode::InProcess {
            detail: String::new()
        }
        .note(&ZH_TW)
        .map(|(note, _)| note),
        Some(ZH_TW.devices_in_process)
    );
}

#[test]
fn clicking_an_unmounted_device_mounts_it_and_then_opens_it() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let mount_point = rig.home.join("media/PHOTOS");
    fs::create_dir_all(&mount_point).unwrap();

    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        None,
        ready(),
    )]));
    session.pump();
    assert_eq!(session.device_rows().len(), 1);
    assert!(!session.device_rows()[0].is_mounted());

    session.open_device("/dev/obj");
    assert_eq!(
        rig.link.calls(),
        ["mount /dev/obj"],
        "an unmounted device is mounted rather than refused"
    );
    assert_eq!(
        session.location(),
        &Location::local(rig.home.join("Documents")).unwrap(),
        "nothing has moved yet: the mount has not answered"
    );

    rig.link.push(DeviceNotice::Mounted {
        object_path: "/dev/obj".to_string(),
        mount_point: mount_point.clone(),
    });
    session.pump();
    settle(&mut session);
    assert_eq!(
        session.location(),
        &Location::local(&mount_point).unwrap(),
        "the mount's answer is what navigates"
    );
    assert!(session.device_rows()[0].is_mounted());
}

#[test]
fn clicking_a_mounted_device_opens_it_without_mounting_again() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let mount_point = rig.home.join("media/PHOTOS");
    fs::create_dir_all(&mount_point).unwrap();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some(mount_point.to_str().unwrap()),
        ready(),
    )]));
    session.pump();

    session.open_device("/dev/obj");
    settle(&mut session);
    assert!(rig.link.calls().is_empty(), "no second mount");
    assert_eq!(session.location(), &Location::local(&mount_point).unwrap());
}

#[test]
fn leaving_a_device_location_does_not_unmount_it() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let mount_point = rig.home.join("media/PHOTOS");
    fs::create_dir_all(&mount_point).unwrap();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some(mount_point.to_str().unwrap()),
        ready(),
    )]));
    session.pump();
    session.open_device("/dev/obj");
    settle(&mut session);

    session.navigate_to(Location::local(rig.home.join("Documents")).unwrap());
    settle(&mut session);
    assert!(
        rig.link.calls().is_empty(),
        "leaving asks the link for nothing at all"
    );
    assert!(session.device_rows()[0].is_mounted());
}

/// Ticket 171: a request for the running system's drive, or one that cannot
/// be told apart from it, never reaches the storage layer, whatever asked
/// for it (a menu line, the row's button, a dialog left open).
#[test]
fn the_drive_the_system_runs_from_is_never_ejected_or_formatted_from_the_session() {
    let (rig, mut session) = plain();
    let mut system = report("/dev/obj", Some("/"), ready());
    system.whole_disk = true;
    system.drive = Some("/drives/usb".into());
    // A device with no drive object cannot be told apart from one.
    let mut doubtful = report("/dev/other", Some("/media/X"), ready());
    doubtful.drive = None;
    rig.link
        .push(DeviceNotice::Inventory(vec![system, doubtful]));
    session.pump();
    session.devices.set_system(system_drives(&["/drives/usb"]));

    session.eject_device("/dev/obj");
    assert_eq!(
        session.notice,
        Some(Notice::Key("storage.system.running_system".into()))
    );
    session.request_format("/dev/obj");
    assert_eq!(session.dialog, None, "no Format dialog opens");
    session.eject_device("/dev/other");
    assert_eq!(
        session.notice,
        Some(Notice::Key("storage.system.unknown".into()))
    );
    assert!(
        session.image_targets().is_empty(),
        "Write to Drive does not list it"
    );
    assert!(rig.link.calls().is_empty(), "{:?}", rig.link.calls());
    // In both languages, the refusal is the menu's own line.
    assert_eq!(
        crate::errors::explain("storage.system.running_system", &crate::i18n::EN_US),
        crate::i18n::EN_US.errors.system_running
    );
    assert_eq!(
        crate::errors::explain("storage.system.folder:/home", &crate::i18n::ZH_TW),
        crate::i18n::ZH_TW.errors.system_folder
    );
}

/// Ticket 171: the Format dialog is open for stick A; A is pulled and stick
/// C arrives at the same object path. The dialog closes and says why, and a
/// confirmation that still reaches the session erases nothing.
#[test]
fn a_format_dialog_closes_when_its_stick_is_replaced_at_the_same_path() {
    let (rig, mut session) = plain();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some("/media/A"),
        ready(),
    )]));
    session.pump();
    session.request_format("/dev/obj");
    assert!(matches!(session.dialog, Some(PendingDialog::Format { .. })));
    let held = session.dialog.clone();

    let mut other = report("/dev/obj", Some("/media/C"), ready());
    other.identity = "uuid:C0C0-0001".into();
    rig.link.push(DeviceNotice::Inventory(vec![other]));
    session.pump();
    assert_eq!(session.dialog, None, "the dialog closed");
    assert_eq!(
        session.notice,
        Some(Notice::Key(crate::session::DEVICE_CHANGED.into()))
    );

    // A confirmation already on its way names A, and C is not erased.
    session.dialog = held;
    session.confirm_erase("PHOTOS");
    assert!(rig.link.calls().is_empty(), "{:?}", rig.link.calls());
    assert_eq!(
        crate::errors::explain(crate::session::DEVICE_CHANGED, &crate::i18n::ZH_TW),
        crate::i18n::ZH_TW.errors.erase_device_changed
    );
}

/// Ticket 171, second review: a device whose identity is only descriptive or
/// this connection's is named in the confirmation by what the person can
/// check, with the sentence that it cannot be told from another like it; a
/// stable one gets no such sentence.
#[test]
fn an_erase_of_a_device_with_a_weak_identity_says_what_to_check() {
    let (rig, mut session) = plain();
    let mut weak = report("/dev/obj", Some("/media/A"), ready());
    weak.identity_confidence = "weak".into();
    weak.display_name = "PHOTOS".into();
    weak.size = 32_000_000_000;
    weak.drive_name = Some("Generic Flash Disk".into());
    rig.link.push(DeviceNotice::Inventory(vec![weak]));
    session.pump();
    session.request_format("/dev/obj");
    let caution = session
        .erase_caution()
        .expect("a caution for a weak identity");
    // The row's own name (here its mount point's), size and model.
    assert_eq!(
        caution,
        crate::i18n::copy(session.locale)
            .errors
            .erase_identity_caution
            .replace("{device}", "A · 29.8 GB · Generic Flash Disk")
    );

    session.dialog = None;
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some("/media/A"),
        ready(),
    )]));
    session.pump();
    session.request_format("/dev/obj");
    assert_eq!(
        session.erase_caution(),
        None,
        "a stable identity says nothing"
    );
    assert_eq!(
        crate::errors::explain("storage.erase.ambiguous", &crate::i18n::ZH_TW),
        crate::i18n::ZH_TW.errors.erase_ambiguous
    );
}

#[test]
fn eject_is_available_and_reports_what_actually_happened() {
    let (rig, mut session) = plain();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some("/media/PHOTOS"),
        ready(),
    )]));
    session.pump();

    session.eject_device("/dev/obj");
    assert_eq!(rig.link.calls(), ["eject /dev/obj"]);

    rig.link.push(DeviceNotice::Ejected {
        object_path: "/dev/obj".to_string(),
        unmounted: true,
        powered_off: false,
    });
    session.pump();
    assert_eq!(
        session.notice,
        Some(Notice::Device(Box::new(
            DeviceEvent::EjectedNotPoweredOff {
                label: "PHOTOS".to_string()
            }
        ))),
        "an unmount that worked with a power-off that did not is not a clean eject"
    );
    assert!(!session.device_rows()[0].is_mounted());
}

/// The running system on an external SSD: the storage service reports its
/// USB drive (UDisks2 does not mark a removable USB drive as a system device,
/// `storage_platform::model::PlatformDevice::classify`), and the drive
/// listing has the same block as the system drive. The sidebar draws the
/// pair as one row named after the system; every toast and confirmation
/// says the same name (ticket 138 review).
#[test]
fn a_device_the_drive_listing_has_is_named_as_its_sidebar_row_names_it() {
    use crate::drives::{Drive, DriveKind, DriveSources, DriveText as _};
    let (rig, mut session) = plain();
    rig.link.push(DeviceNotice::Inventory(vec![
        report("/dev/system", Some("/"), ready()),
        report("/dev/stick", Some("/media/PHOTOS"), ready()),
    ]));
    session.pump();

    let mut sources = DriveSources::with_udisks(None);
    sources.changes = None;
    sources.system_files = Arc::new(|| {
        drive_mounts::choice::SystemFiles::read(
            std::path::Path::new("/nonexistent/fstab"),
            std::path::Path::new("/nonexistent/rules"),
        )
    });
    sources.fixture = Some(Arc::new(|| {
        vec![Drive {
            key: "/dev/system".to_string(),
            label: Some("rootfs".to_string()),
            kind: DriveKind::System,
            mount_point: Some(PathBuf::from("/")),
            object_path: Some("/dev/system".to_string()),
            device_path: Some("/dev/sdb2".to_string()),
            drive_object: None,
            backing: None,
            locked: false,
            uuid: None,
            size: 1,
            ejectable: false,
            system_use: crate::drives::SystemUse::RunningSystem,
            volume_use: crate::drives::SystemUse::RunningSystem,
            capacity: None,
            auto_mount: None,
            form: None,
        }]
    }));
    session.set_drive_sources(sources);
    assert!(
        pump_until(&mut session, |session| !session.drives().is_empty()),
        "the fixture drive never arrived"
    );
    let system = session.drives()[0].name(&EN_US);
    assert_ne!(
        system, "rootfs",
        "the system drive is not named by its label"
    );

    rig.link.push(DeviceNotice::PolicyRefused {
        object_path: "/dev/system".to_string(),
        detail: "refused".to_string(),
    });
    session.pump();
    assert_eq!(
        session.notice,
        Some(Notice::Device(Box::new(DeviceEvent::PolicyRefused {
            label: system.clone(),
            detail: "refused".to_string(),
        })))
    );
    assert_eq!(session.device_label("/dev/system"), system);
    // A device the listing does not have keeps the service's own name.
    assert_eq!(session.device_label("/dev/stick"), "PHOTOS");
}

/// Pumps until `done` holds or five seconds pass.
fn pump_until(session: &mut FilesSession, done: impl Fn(&FilesSession) -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        session.pump();
        if done(session) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[test]
fn eject_lets_go_of_the_device_s_watch_first_and_a_failed_eject_takes_it_back() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let mount_point = rig.home.join("media/PHOTOS");
    fs::create_dir_all(&mount_point).unwrap();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some(mount_point.to_str().unwrap()),
        ready(),
    )]));
    session.pump();
    session.open_device("/dev/obj");
    settle(&mut session);
    let hub = files_platform::WatchHub::current();
    assert!(pump_until(&mut session, |_| hub.is_watching(&mount_point)));

    session.eject_device("/dev/obj");
    assert_eq!(rig.link.calls(), ["eject /dev/obj"]);
    assert!(
        !hub.is_watching(&mount_point),
        "let go of before the eject runs"
    );

    rig.link.push(DeviceNotice::EjectFailed {
        object_path: "/dev/obj".to_string(),
        detail: "busy".to_string(),
    });
    session.pump();
    assert!(
        pump_until(&mut session, |_| hub.is_watching(&mount_point)),
        "a failed eject leaves the folder followed again"
    );
}

#[test]
fn disconnecting_the_device_being_viewed_returns_to_a_safe_location_with_an_explanation() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let mount_point = rig.home.join("media/PHOTOS");
    fs::create_dir_all(mount_point.join("holiday")).unwrap();
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some(mount_point.to_str().unwrap()),
        ready(),
    )]));
    session.pump();
    session.open_device("/dev/obj");
    settle(&mut session);
    session.navigate_to(Location::local(mount_point.join("holiday")).unwrap());
    settle(&mut session);
    assert!(session.pane().history().can_go_back());

    rig.link.push(DeviceNotice::Disconnected {
        object_path: "/dev/obj".to_string(),
        unsafe_removal: None,
    });
    session.pump();
    settle(&mut session);

    assert_eq!(
        session.location(),
        &session.home_location(),
        "the tab went somewhere safe on its own"
    );
    assert_eq!(
        session.notice,
        Some(Notice::Device(Box::new(
            DeviceEvent::DisconnectedWhileViewing {
                label: "PHOTOS".to_string()
            }
        ))),
        "and said why"
    );
    assert!(session.device_rows().is_empty(), "the row is gone");
    assert!(
        !session
            .pane()
            .history()
            .back_entries()
            .any(|location| is_under(location, &mount_point)),
        "no stale navigation state points at the device"
    );
    assert!(
        !session
            .pane()
            .history()
            .forward_entries()
            .any(|location| is_under(location, &mount_point))
    );
}

#[test]
fn disconnecting_a_device_nobody_is_looking_at_cleans_up_silently() {
    let (rig, mut session) = plain();
    settle(&mut session);
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some("/media/PHOTOS"),
        ready(),
    )]));
    session.pump();
    assert_eq!(session.device_rows().len(), 1);

    rig.link.push(DeviceNotice::Disconnected {
        object_path: "/dev/obj".to_string(),
        unsafe_removal: None,
    });
    session.pump();

    assert!(session.device_rows().is_empty());
    assert_eq!(
        session.notice, None,
        "an idle device unplugged is not an event worth interrupting anyone about"
    );
}

#[test]
fn an_unsafe_removal_produces_a_warning_rather_than_a_clean_completion_message() {
    let (rig, mut session) = plain();
    settle(&mut session);
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        Some("/media/PHOTOS"),
        state_report(DeviceStateKind::Writing),
    )]));
    session.pump();

    rig.link.push(DeviceNotice::Disconnected {
        object_path: "/dev/obj".to_string(),
        unsafe_removal: Some(UnsafeRemoval {
            previous_state: "writing".to_string(),
            unfinished_operations: vec!["job-1".to_string()],
            recommend_filesystem_check: true,
        }),
    });
    session.pump();

    assert_eq!(
        session.notice,
        Some(Notice::Device(Box::new(DeviceEvent::UnsafeRemoval {
            label: "PHOTOS".to_string(),
            recommend_filesystem_check: true
        })))
    );
    let message = session.notice.as_ref().unwrap().message(&EN_US);
    assert!(message.contains(EN_US.device_unsafe_removal));
    assert!(message.contains(EN_US.device_check_filesystem));
    assert!(
        !message.contains(EN_US.device_ejected),
        "an unsafe removal never reads as a clean completion"
    );
}

#[test]
fn the_unsafe_removal_warning_outlives_the_row_that_caused_it() {
    let mut inventory = DeviceInventory::default();
    inventory.apply_inventory(vec![report("/dev/obj", Some("/media/X"), ready())]);
    inventory.remove(
        "/dev/obj",
        Some(UnsafeRemoval {
            previous_state: "writing".to_string(),
            unfinished_operations: Vec::new(),
            recommend_filesystem_check: true,
        }),
    );
    assert!(inventory.is_empty());
    assert_eq!(inventory.warnings().len(), 1, "the warning is still there");
    inventory.dismiss_warning("/dev/obj");
    assert!(inventory.warnings().is_empty());
}

#[test]
fn a_failed_mount_clears_the_pending_open_rather_than_leaving_the_window_waiting() {
    let (rig, mut session) = plain();
    settle(&mut session);
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        None,
        ready(),
    )]));
    session.pump();
    session.open_device("/dev/obj");

    rig.link.push(DeviceNotice::MountFailed {
        object_path: "/dev/obj".to_string(),
        detail: "refused".to_string(),
    });
    session.pump();
    assert!(matches!(
        session.notice,
        Some(Notice::Device(ref event)) if matches!(**event, DeviceEvent::MountFailed { .. })
    ));

    // A later mount of a different device must not navigate to the one that
    // failed.
    rig.link.push(DeviceNotice::Mounted {
        object_path: "/dev/obj".to_string(),
        mount_point: PathBuf::from("/media/PHOTOS"),
    });
    session.pump();
    assert_eq!(
        session.location(),
        &Location::local(rig.home.join("Documents")).unwrap()
    );
}

#[test]
fn a_volatile_identity_is_flagged_and_a_weak_one_is_not() {
    let mut volatile = report("/o", None, ready());
    volatile.identity_confidence = "volatile".to_string();
    assert!(row_from(volatile).identity_volatile);

    let mut weak = report("/o", None, ready());
    weak.identity_confidence = "weak".to_string();
    assert!(
        !row_from(weak).identity_volatile,
        "a weak identity is still persistable"
    );
}

#[test]
fn a_device_row_is_named_after_its_mount_point_not_its_object_path() {
    let row = row_from(report(
        "/org/freedesktop/UDisks2/x",
        Some("/media/tim/PHOTOS"),
        ready(),
    ));
    assert_eq!(row.label, "PHOTOS");
    let unmounted = row_from(report("/org/freedesktop/UDisks2/x", None, ready()));
    assert_eq!(unmounted.label, "USB Drive");
}

#[test]
fn a_disconnect_report_carries_its_unsafe_removal_record() {
    let row = row_from(report(
        "/o",
        None,
        StateReport::Disconnected {
            unsafe_removal: Some(UnsafeRemovalReport {
                at_millis: 5,
                previous_state: "writing".to_string(),
                unfinished_operations: vec!["job-1".to_string()],
                detail: "removed mid-write".to_string(),
                recommend_filesystem_check: true,
            }),
        },
    ));
    let record = row.unsafe_removal.expect("the record survived the wire");
    assert_eq!(record.unfinished_operations, ["job-1"]);
    assert!(record.recommend_filesystem_check);
}

// =========================================================================
// Preview
// =========================================================================

#[test]
fn space_opens_the_preview_pane_and_space_again_closes_it() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    assert!(!session.preview.open);
    session.dispatch(crate::keys::Command::TogglePreview, 1, 10);
    assert!(session.preview.open);
    assert!(session.preferences.preview_open);
    session.dispatch(crate::keys::Command::TogglePreview, 1, 10);
    assert!(!session.preview.open);
    assert!(matches!(session.preview.slot(), PreviewSlot::Nothing));
}

#[test]
fn the_preview_pane_produces_a_text_preview_for_a_selected_file() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    let index = session
        .pane()
        .model()
        .iter_visible()
        .position(|entry| entry.name == "notes.txt")
        .expect("notes.txt");
    session.apply_selection(crate::content::SelectionInput::Click(index), 1);
    session.dispatch(crate::keys::Command::TogglePreview, 1, 10);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline
        && !matches!(session.preview.slot(), PreviewSlot::Ready(_))
    {
        session.pump();
        std::thread::yield_now();
    }
    let PreviewSlot::Ready(preview) = session.preview.slot() else {
        panic!("no preview arrived: {:?}", session.preview.slot())
    };
    let files_preview::Preview::Text(text) = preview.as_ref() else {
        panic!("expected text, got {preview:?}")
    };
    assert_eq!(text.text, "hello world");
}

#[test]
fn an_application_row_has_no_file_to_preview_and_says_so() {
    let (_rig, mut session) = plain();
    session.navigate_to(Location::Applications);
    settle(&mut session);
    session.apply_selection(crate::content::SelectionInput::Click(0), 1);
    session.dispatch(crate::keys::Command::TogglePreview, 1, 10);
    assert!(matches!(
        session.preview.slot(),
        PreviewSlot::NotPreviewable
    ));
    assert_eq!(
        session.preview.placeholder(&EN_US),
        Some(EN_US.preview_not_previewable)
    );
}

// =========================================================================
// Search
// =========================================================================

/// A model that has finished listing, which is what makes a search over it
/// able to reach the "nothing matched" state rather than staying "searching".
fn model_with(names: &[&str]) -> DirectoryModel {
    let mut model = DirectoryModel::new(
        Location::local("/home/tim").unwrap(),
        SortOrder::default(),
        HiddenPreference::default(),
    );
    let listing = files_core::ListingId::next();
    model.restart(listing);
    model.insert_batch(
        names
            .iter()
            .map(|name| {
                Entry::file(
                    *name,
                    files_core::LocalPath::new(format!("/home/tim/{name}")).unwrap(),
                    EntryKind::File,
                )
            })
            .collect(),
    );
    model.apply(files_core::ListingEvent::Complete(
        files_core::ListingSummary {
            listing,
            total: names.len(),
            skipped: Vec::new(),
        },
    ));
    model
}

#[test]
fn typing_narrows_the_content_area_to_the_matches() {
    let (rig, mut session) = plain();
    settle(&mut session);
    assert_eq!(session.row_count(), 2);

    session.set_search_text("notes");
    session.pump();
    assert!(session.search.is_active());
    assert_eq!(session.row_count(), 1);
    assert_eq!(
        session.entry_at(0).map(|e| e.name.as_str()),
        Some("notes.txt")
    );
    // Navigation is untouched by any of it.
    assert_eq!(
        session.location(),
        &Location::local(rig.home.join("Documents")).unwrap()
    );
}

#[test]
fn clearing_the_field_puts_the_directory_back() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    session.set_search_text("notes");
    session.pump();
    assert_eq!(session.row_count(), 1);
    session.set_search_text("");
    assert!(!session.search.is_active());
    assert_eq!(session.row_count(), 2);
}

#[test]
fn results_stream_in_slices_rather_than_arriving_all_at_once() {
    let names: Vec<String> = (0..crate::search::SLICE * 2 + 100)
        .map(|index| format!("report-{index:06}.txt"))
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let model = model_with(&refs);

    let mut state = crate::search::SearchState::default();
    state.set_text("report", &Location::local("/home/tim").unwrap());
    assert!(state.is_active());

    assert!(state.pump(&model));
    let after_first = state.hits().len();
    assert_eq!(after_first, crate::search::SLICE);
    assert!(!state.is_complete(), "one slice is not the whole directory");

    assert!(state.pump(&model));
    assert_eq!(state.hits().len(), crate::search::SLICE * 2);
    assert!(state.pump(&model));
    assert_eq!(state.hits().len(), names.len());
}

#[test]
fn navigating_away_ends_the_search_rather_than_carrying_it_into_the_next_folder() {
    let (rig, mut session) = plain();
    settle(&mut session);
    session.set_search_text("notes");
    session.pump();
    assert!(session.search.is_active());

    session.navigate_to(Location::local(&rig.home).unwrap());
    settle(&mut session);
    assert!(
        !session.search.is_active(),
        "results from a folder the user has left are not results"
    );
}

#[test]
fn the_search_scope_is_named_in_the_ui() {
    let (rig, mut session) = plain();
    settle(&mut session);
    session.set_search_text("notes");
    let label = session.search.scope_label(session.location(), &EN_US);
    assert!(label.starts_with("in "), "the scope is stated: {label}");
    assert!(label.contains("Documents"));
    let _ = rig;
}

#[test]
fn a_search_at_the_root_names_the_systems_drive_as_the_path_bar_does() {
    let mut state = crate::search::SearchState::default();
    let root = Location::local("/").unwrap();
    state.set_text("notes", &root);
    assert_eq!(
        state.scope_label_on(&root, &EN_US, Some("Zorin OS")),
        "in Zorin OS"
    );
    assert_eq!(
        state.scope_label_on(&root, &crate::i18n::ZH_TW, None),
        format!("{} 系統磁碟", crate::i18n::ZH_TW.search_in)
    );
    let crumb = crate::pathbar::crumbs_named(
        &root,
        None,
        &EN_US,
        &files_platform::UserDirectories::default(),
        Some("Zorin OS"),
    );
    assert!(
        state
            .scope_label_on(&root, &EN_US, Some("Zorin OS"))
            .ends_with(&crumb[0].label)
    );
    // Anywhere else, the folder's own name.
    let usr = Location::local("/usr").unwrap();
    assert_eq!(
        state.scope_label_on(&usr, &EN_US, Some("Zorin OS")),
        "in usr"
    );
}

#[test]
fn a_search_that_matches_nothing_says_so_only_once_it_has_finished_looking() {
    let model = model_with(&["alpha.txt", "beta.txt"]);
    let mut state = crate::search::SearchState::default();
    state.set_text("zzz", &Location::local("/home/tim").unwrap());
    assert_eq!(state.empty_state(&EN_US), Some(EN_US.search_running));
    state.pump(&model);
    assert_eq!(state.empty_state(&EN_US), Some(EN_US.search_no_matches));
}

#[test]
fn hidden_files_follow_the_search_setting_rather_than_the_view() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    // The view hides `.secret`; the search's own setting is off too.
    session.set_search_text("secret");
    session.pump();
    assert_eq!(session.search.hits().len(), 0);

    session.toggle_search_hidden();
    session.pump();
    assert_eq!(
        session.search.hits().len(),
        1,
        "the search setting reveals it without the view changing"
    );
    assert!(
        !session.preferences.show_hidden,
        "and the view is still hiding it"
    );
}

#[test]
fn a_row_clicked_during_a_search_selects_the_entry_it_shows() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    session.set_search_text("photo");
    session.pump();
    assert_eq!(session.row_count(), 1);

    // Row 0 of the results is `photo.png`, which is index 1 of the directory.
    let model_row = session.model_row(0).expect("a visible entry");
    assert_eq!(model_row, 1);
    session.apply_selection(crate::content::SelectionInput::Click(model_row), 1);
    assert_eq!(
        session.focused_entry().map(|entry| entry.name.as_str()),
        Some("photo.png")
    );
}

// =========================================================================
// Starting at a given location (ticket 50)
// =========================================================================

#[test]
fn a_file_given_at_start_is_selected_once_its_folder_is_listed() {
    let (_rig, mut session) = plain();
    // Selected before a single entry has arrived, the way the window does it
    // straight after opening.
    session.select_by_name("notes.txt");
    settle(&mut session);
    let selected: Vec<&str> = session
        .selected_entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(selected, vec!["notes.txt"]);
    assert_eq!(
        session.focused_entry().map(|entry| entry.name.as_str()),
        Some("notes.txt")
    );
}

#[test]
fn the_start_notice_says_why_and_counts_what_was_ignored_in_both_languages() {
    use crate::launch::StartProblem;
    let problems = [
        StartProblem::NotLocal,
        StartProblem::Malformed,
        StartProblem::NotFound,
        StartProblem::Unreadable,
    ];
    for c in [&EN_US, &ZH_TW] {
        let mut seen = std::collections::HashSet::new();
        for problem in problems {
            let message = Notice::Start {
                problem: Some(problem),
                ignored: 0,
            }
            .message(c);
            assert!(!message.is_empty());
            assert!(seen.insert(message), "each reason reads differently");
        }
        let both = Notice::Start {
            problem: Some(StartProblem::NotFound),
            ignored: 2,
        }
        .message(c);
        assert!(both.contains('2'), "{both}");
        let only_ignored = Notice::Start {
            problem: None,
            ignored: 1,
        }
        .message(c);
        assert!(only_ignored.contains('1'), "{only_ignored}");
    }
    assert_ne!(
        Notice::Start {
            problem: Some(StartProblem::NotFound),
            ignored: 0
        }
        .message(&EN_US),
        Notice::Start {
            problem: Some(StartProblem::NotFound),
            ignored: 0
        }
        .message(&ZH_TW)
    );
}

// =========================================================================
// Better Files' own writes hold readiness (ticket 51)
// =========================================================================

const USB: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";
const OTHER_USB: &str = "/org/freedesktop/UDisks2/block_devices/sdc1";

/// An engine whose jobs are tracked through a fake link, with a home folder
/// and a "USB stick" that is just another temporary directory the link says is
/// mounted.
struct Tracked {
    root: tempfile::TempDir,
    link: Arc<FakeLink>,
    tracker: Arc<StorageTracker>,
    engine: JobEngine,
}

impl Tracked {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("home")).unwrap();
        fs::create_dir_all(root.path().join("usb")).unwrap();
        fs::create_dir_all(root.path().join("other-usb")).unwrap();
        let link = FakeLink::new(CollectionMode::Service);
        link.mount(USB, &root.path().join("usb").canonicalize().unwrap());
        link.mount(
            OTHER_USB,
            &root.path().join("other-usb").canonicalize().unwrap(),
        );
        let tracker = Arc::new(StorageTracker::new(None));
        tracker.attach(Arc::new(link.clone()));
        let engine = JobEngine::with_observer(
            EngineConfig {
                store: None,
                displaced_trash: Some(root.path().join("Trash")),
                ..EngineConfig::default()
            },
            tracker.clone(),
        );
        Self {
            root,
            link,
            tracker,
            engine,
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.path().join(relative)
    }

    fn run(&self, operation: files_operations::Operation) -> (files_operations::JobId, JobState) {
        let handle = self
            .engine
            .submit(files_operations::JobSpec::new(operation))
            .unwrap();
        let state = self
            .engine
            .wait(handle.id(), std::time::Duration::from_secs(20))
            .expect("the job finished")
            .state;
        (handle.id(), state)
    }
}

fn operation(id: files_operations::JobId) -> String {
    crate::tracking::operation_id(std::process::id(), id)
}

fn local(path: PathBuf) -> files_core::LocalPath {
    files_core::LocalPath::new(path).unwrap()
}

use crate::tracking::StorageTracker;
use files_operations::JobState;

#[test]
fn a_copy_to_a_device_is_registered_before_its_first_write_and_released_after() {
    let rig = Tracked::new();
    fs::write(rig.path("home/report.pdf"), b"quarterly").unwrap();
    rig.link.watch(rig.path("usb/report.pdf"));

    let (id, state) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/report.pdf"))],
        destination: local(rig.path("usb")),
    });
    assert_eq!(state, JobState::Completed);
    let op = operation(id);
    assert_eq!(
        rig.link.calls(),
        vec![
            format!("started {USB} {op} written=false"),
            format!("completed {USB} {op}"),
        ]
    );
}

#[test]
fn a_destination_reached_through_a_link_or_dotdot_still_finds_the_device() {
    let rig = Tracked::new();
    fs::write(rig.path("home/a.txt"), b"a").unwrap();
    std::os::unix::fs::symlink(rig.path("usb"), rig.path("home/stick")).unwrap();

    let (id, _) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/a.txt"))],
        destination: local(rig.path("home/stick")),
    });
    let (second, _) = rig.run(files_operations::Operation::CreateFolder {
        parent: local(rig.path("home/../usb")),
        name: "new".into(),
    });
    let calls = rig.link.calls();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert!(calls[0].starts_with(&format!("started {USB} {}", operation(id))));
    assert!(calls[2].starts_with(&format!("started {USB} {}", operation(second))));
}

#[test]
fn a_job_on_no_tracked_device_sends_nothing() {
    let rig = Tracked::new();
    fs::write(rig.path("home/a.txt"), b"a").unwrap();
    fs::create_dir(rig.path("home/backup")).unwrap();
    let (_, state) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/a.txt"))],
        destination: local(rig.path("home/backup")),
    });
    assert_eq!(state, JobState::Completed);
    assert!(rig.link.calls().is_empty());
}

#[test]
fn a_move_from_one_device_to_another_holds_both() {
    let rig = Tracked::new();
    fs::write(rig.path("usb/photo.jpg"), b"jpeg").unwrap();
    let (id, state) = rig.run(files_operations::Operation::Move {
        sources: vec![local(rig.path("usb/photo.jpg"))],
        destination: local(rig.path("other-usb")),
    });
    assert_eq!(state, JobState::Completed);
    let op = operation(id);
    assert_eq!(
        rig.link.calls(),
        vec![
            format!("started {OTHER_USB} {op} written=false"),
            format!("started {USB} {op} written=false"),
            format!("completed {OTHER_USB} {op}"),
            format!("completed {USB} {op}"),
        ]
    );
}

#[test]
fn a_failed_or_cancelled_job_still_releases_the_device() {
    let rig = Tracked::new();
    // Failed: the source is not there.
    let (failed, state) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/missing.txt"))],
        destination: local(rig.path("usb")),
    });
    assert_eq!(state, JobState::Failed);

    // Cancelled: parked on a conflict, then cancelled.
    fs::write(rig.path("home/clash.txt"), b"new").unwrap();
    fs::write(rig.path("usb/clash.txt"), b"old").unwrap();
    let handle = rig
        .engine
        .submit(files_operations::JobSpec::new(
            files_operations::Operation::Copy {
                sources: vec![local(rig.path("home/clash.txt"))],
                destination: local(rig.path("usb")),
            },
        ))
        .unwrap();
    rig.engine
        .wait_for(
            handle.id(),
            std::time::Duration::from_secs(20),
            |snapshot| snapshot.state == JobState::WaitingOnConflict,
        )
        .expect("the job parked");
    rig.engine.cancel(handle.id());
    let cancelled = rig
        .engine
        .wait(handle.id(), std::time::Duration::from_secs(20))
        .unwrap();
    assert_eq!(cancelled.state, JobState::Cancelled);

    let calls = rig.link.calls();
    assert!(calls.contains(&format!("completed {USB} {}", operation(failed))));
    assert!(calls.contains(&format!("completed {USB} {}", operation(handle.id()))));
}

#[test]
fn a_notice_that_fails_is_logged_and_never_fails_the_job() {
    let rig = Tracked::new();
    rig.link
        .refuse_started
        .store(true, std::sync::atomic::Ordering::SeqCst);
    fs::write(rig.path("home/a.txt"), b"a").unwrap();
    let (id, state) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/a.txt"))],
        destination: local(rig.path("usb")),
    });
    assert_eq!(state, JobState::Completed);
    assert!(rig.path("usb/a.txt").exists());
    // The completion is still sent: the service may have recorded the start
    // even though the answer never came back.
    assert!(
        rig.link
            .calls()
            .contains(&format!("completed {USB} {}", operation(id)))
    );
}

/// Polls the fake link until `wanted` is among its calls.
fn wait_for_call(link: &FakeLink, wanted: &str) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if link.calls().iter().any(|call| call == wanted) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[test]
fn a_job_started_before_the_first_device_list_is_registered_when_it_arrives() {
    let rig = Tracked::new();
    let inventory = rig.link.take_inventory();

    // Parked on a conflict, so it is still running when the list arrives.
    fs::write(rig.path("home/clash.txt"), b"new").unwrap();
    fs::write(rig.path("usb/clash.txt"), b"old").unwrap();
    let handle = rig
        .engine
        .submit(files_operations::JobSpec::new(
            files_operations::Operation::Copy {
                sources: vec![local(rig.path("home/clash.txt"))],
                destination: local(rig.path("usb")),
            },
        ))
        .unwrap();
    rig.engine
        .wait_for(
            handle.id(),
            std::time::Duration::from_secs(20),
            |snapshot| snapshot.state == JobState::WaitingOnConflict,
        )
        .expect("the job parked");
    assert!(
        rig.link.calls().is_empty(),
        "nothing is known about devices yet"
    );

    rig.link.set_inventory(inventory);
    let op = operation(handle.id());
    let started = format!("started {USB} {op} written=false");
    assert!(
        wait_for_call(&rig.link, &started),
        "the job was registered once the list arrived: {:?}",
        rig.link.calls()
    );

    rig.engine.cancel(handle.id());
    let cancelled = rig
        .engine
        .wait(handle.id(), std::time::Duration::from_secs(20))
        .unwrap();
    assert_eq!(cancelled.state, JobState::Cancelled);
    assert_eq!(
        rig.link.calls(),
        vec![started, format!("completed {USB} {op}")]
    );
}

#[test]
fn a_job_is_released_through_the_link_that_announced_it() {
    // A second window attaches its own link while a job the first window's
    // link announced is still running. The completion goes where the start
    // went: the service ties an operation to the connection that started it.
    let rig = Tracked::new();
    fs::write(rig.path("home/clash.txt"), b"new").unwrap();
    fs::write(rig.path("usb/clash.txt"), b"old").unwrap();
    let handle = rig
        .engine
        .submit(files_operations::JobSpec::new(
            files_operations::Operation::Copy {
                sources: vec![local(rig.path("home/clash.txt"))],
                destination: local(rig.path("usb")),
            },
        ))
        .unwrap();
    rig.engine
        .wait_for(
            handle.id(),
            std::time::Duration::from_secs(20),
            |snapshot| snapshot.state == JobState::WaitingOnConflict,
        )
        .expect("the job parked");

    let second = FakeLink::new(CollectionMode::Service);
    second.set_inventory(rig.link.mounted_devices());
    rig.tracker.attach(Arc::new(second.clone()));

    rig.engine.cancel(handle.id());
    rig.engine
        .wait(handle.id(), std::time::Duration::from_secs(20))
        .unwrap();
    let op = operation(handle.id());
    assert_eq!(
        rig.link.calls(),
        vec![
            format!("started {USB} {op} written=false"),
            format!("completed {USB} {op}"),
        ]
    );
    assert!(second.calls().is_empty(), "{:?}", second.calls());
}

#[test]
fn a_job_that_ends_before_the_first_device_list_is_never_registered() {
    let rig = Tracked::new();
    let inventory = rig.link.take_inventory();
    fs::write(rig.path("home/a.txt"), b"a").unwrap();
    let (_, state) = rig.run(files_operations::Operation::Copy {
        sources: vec![local(rig.path("home/a.txt"))],
        destination: local(rig.path("usb")),
    });
    assert_eq!(state, JobState::Completed);

    // The list arrives after the job is over: there is nothing to hold.
    rig.link.set_inventory(inventory);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(rig.link.calls().is_empty(), "{:?}", rig.link.calls());
}

// =========================================================================
// Choosing Performance mode after reading its risks (ticket 52)
// =========================================================================

fn with_stick(policy: RemovalPolicy) -> (Rig, FilesSession) {
    let (rig, mut session) = plain();
    let mut stick = report(USB, Some("/media/tim/PHOTOS"), ready());
    stick.policy = policy;
    if policy == RemovalPolicy::Performance {
        stick.state = StateReport::PerformanceMode {
            active_write: false,
            eject_required: true,
        };
    }
    rig.link.push(DeviceNotice::Inventory(vec![stick]));
    session.pump();
    (rig, session)
}

fn policy_calls(link: &FakeLink) -> Vec<String> {
    link.calls()
        .into_iter()
        .filter(|call| call.starts_with("policy "))
        .collect()
}

#[test]
fn choosing_performance_mode_asks_first_and_cancelling_sends_nothing() {
    let (rig, mut session) = with_stick(RemovalPolicy::DirectRemoval);
    session.choose_policy(USB, RemovalPolicy::Performance);
    let confirmation = session
        .policy_confirmation
        .as_ref()
        .expect("the risks are shown before anything is sent");
    assert_eq!(confirmation.label, "PHOTOS");
    assert!(!confirmation.can_confirm());

    // Confirming before every risk is ticked does nothing at all.
    session.toggle_policy_risk(storage_core::PERFORMANCE_RISK_KEYS[0]);
    session.confirm_policy();
    assert!(session.policy_confirmation.is_some());
    assert!(policy_calls(&rig.link).is_empty());

    session.cancel_policy();
    assert!(session.policy_confirmation.is_none());
    assert!(
        policy_calls(&rig.link).is_empty(),
        "cancelling sends nothing"
    );
}

#[test]
fn the_request_carries_the_confirmed_risks_and_the_row_waits_for_the_service() {
    let (rig, mut session) = with_stick(RemovalPolicy::DirectRemoval);
    session.choose_policy(USB, RemovalPolicy::Performance);
    for key in storage_core::PERFORMANCE_RISK_KEYS {
        session.toggle_policy_risk(key);
    }
    session.confirm_policy();
    assert!(session.policy_confirmation.is_none());
    let mut keys: Vec<&str> = storage_core::PERFORMANCE_RISK_KEYS.to_vec();
    keys.sort();
    assert_eq!(
        policy_calls(&rig.link),
        vec![format!("policy {USB} performance [{}]", keys.join(","))]
    );

    // Asked for is not the same as granted: the row still shows what the
    // service last reported.
    rig.link.push(DeviceNotice::PolicyApplied {
        object_path: USB.to_string(),
    });
    session.pump();
    assert_eq!(
        session.device_rows()[0].policy,
        RemovalPolicy::DirectRemoval
    );

    let mut now = report(
        USB,
        Some("/media/tim/PHOTOS"),
        StateReport::PerformanceMode {
            active_write: false,
            eject_required: true,
        },
    );
    now.policy = RemovalPolicy::Performance;
    rig.link.push(DeviceNotice::Inventory(vec![now]));
    session.pump();
    assert_eq!(session.device_rows()[0].policy, RemovalPolicy::Performance);
}

#[test]
fn a_refusal_is_shown_with_its_reason_and_the_reported_policy_stays() {
    let (rig, mut session) = with_stick(RemovalPolicy::DirectRemoval);
    session.choose_policy(USB, RemovalPolicy::Performance);
    for key in storage_core::PERFORMANCE_RISK_KEYS {
        session.toggle_policy_risk(key);
    }
    session.confirm_policy();
    rig.link.push(DeviceNotice::PolicyRefused {
        object_path: USB.to_string(),
        detail: "two connected devices report the same identity".to_string(),
    });
    session.pump();

    assert_eq!(
        session.notice,
        Some(Notice::Device(Box::new(DeviceEvent::PolicyRefused {
            label: "PHOTOS".to_string(),
            detail: "two connected devices report the same identity".to_string(),
        })))
    );
    for c in [&EN_US, &ZH_TW] {
        let message = session.notice.as_ref().unwrap().message(c);
        assert!(message.contains("PHOTOS"), "{message}");
        assert!(message.contains("same identity"), "{message}");
    }
    assert_eq!(
        session.device_rows()[0].policy,
        RemovalPolicy::DirectRemoval
    );
}

#[test]
fn switching_back_to_direct_removal_needs_no_confirmation() {
    let (rig, mut session) = with_stick(RemovalPolicy::Performance);
    session.choose_policy(USB, RemovalPolicy::Performance);
    assert!(
        session.policy_confirmation.is_none(),
        "choosing the policy a device already has asks nothing"
    );
    // What the row offers a Performance mode device, chosen the way the row
    // chooses it.
    let offered = crate::policy::offered_switch(session.device_rows()[0].policy)
        .expect("a Performance mode device is always offered a way back");
    assert_eq!(offered, RemovalPolicy::DirectRemoval);
    session.choose_policy(USB, offered);
    assert!(session.policy_confirmation.is_none());
    assert_eq!(
        policy_calls(&rig.link),
        vec![format!("policy {USB} direct_removal []")]
    );
}

#[test]
fn the_policy_switch_is_worded_with_the_existing_policy_names() {
    for c in [&EN_US, &ZH_TW] {
        assert!(c.device_policy_switch.contains("{policy}"));
        for name in [c.device_policy_performance, c.device_policy_direct_removal] {
            let offered = c.device_policy_switch.replace("{policy}", name);
            assert!(offered.contains(name), "{offered}");
        }
    }
}

// =========================================================================
// Archives (ticket 56)
// =========================================================================

fn select_named(session: &mut FilesSession, name: &str) {
    let index = session
        .pane()
        .model()
        .iter_visible()
        .position(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} is listed"));
    session.apply_selection(crate::content::SelectionInput::Click(index), 1);
}

fn finish_last_job(session: &mut FilesSession) -> files_operations::JobSnapshot {
    let id = session
        .engine()
        .jobs()
        .last()
        .expect("a job was submitted")
        .id;
    let finished = session
        .engine()
        .wait(id, std::time::Duration::from_secs(20))
        .expect("the job finished");
    session.reload();
    settle(session);
    finished
}

#[test]
fn a_selection_is_compressed_in_the_chosen_format_and_extracted_back_beside_it() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let documents = rig.home.join("Documents");

    select_named(&mut session, "notes.txt");
    let actions = session.archive_actions();
    assert!(actions.compress);
    assert!(!actions.extract, "a text file is not an archive");

    session.request_compress();
    let Some(PendingDialog::Compress(chooser)) = session.dialog.clone() else {
        panic!("the format chooser opened: {:?}", session.dialog);
    };
    assert_eq!(
        chooser.request.file_name(ArchiveFormat::TarZst),
        std::ffi::OsString::from("notes.tar.zst")
    );
    session.compress(ArchiveFormat::TarZst);
    assert_eq!(session.dialog, None);
    let made = finish_last_job(&mut session);
    assert_eq!(made.state, files_operations::JobState::Completed);
    assert!(documents.join("notes.tar.zst").is_file());

    select_named(&mut session, "notes.tar.zst");
    assert!(session.archive_actions().extract);
    session.extract_selection();
    let unpacked = finish_last_job(&mut session);
    assert_eq!(unpacked.state, files_operations::JobState::Completed);
    assert_eq!(
        fs::read(documents.join("notes/notes.txt")).unwrap(),
        b"hello world"
    );
}

#[test]
fn compress_and_extract_can_be_done_without_a_pointer() {
    use crate::keys::{ChooserKey, Command};
    let (rig, mut session) = plain();
    settle(&mut session);
    let documents = rig.home.join("Documents");
    select_named(&mut session, "notes.txt");

    // The shortcut opens the chooser on its first format.
    session.dispatch(Command::Compress, 1, 10);
    let Some(PendingDialog::Compress(chooser)) = session.dialog.clone() else {
        panic!("the chooser opened: {:?}", session.dialog);
    };
    assert_eq!(chooser.focused(), ArchiveFormat::Zip);

    // Escape closes it and nothing is made.
    session.chooser_key(ChooserKey::Cancel);
    assert_eq!(session.dialog, None);
    assert!(session.engine().jobs().is_empty());

    // Down once is .tar.gz, and Enter makes it.
    session.dispatch(Command::Compress, 1, 10);
    session.chooser_key(ChooserKey::Next);
    session.chooser_key(ChooserKey::Confirm);
    assert_eq!(session.dialog, None);
    let made = finish_last_job(&mut session);
    assert_eq!(made.state, files_operations::JobState::Completed);
    assert!(documents.join("notes.tar.gz").is_file());

    select_named(&mut session, "notes.tar.gz");
    session.dispatch(Command::Extract, 1, 10);
    let unpacked = finish_last_job(&mut session);
    assert_eq!(unpacked.state, files_operations::JobState::Completed);
    assert_eq!(
        fs::read(documents.join("notes/notes.txt")).unwrap(),
        b"hello world"
    );
}

#[test]
fn extract_on_a_file_that_is_not_an_archive_says_so_and_submits_nothing() {
    let (_rig, mut session) = plain();
    settle(&mut session);
    select_named(&mut session, "photo.png");
    session.extract_selection();
    assert_eq!(
        session.notice,
        Some(Notice::Command(
            crate::commands::CommandRefusal::NotAnArchive
        ))
    );
    assert!(session.engine().jobs().is_empty());
    for c in [&EN_US, &ZH_TW] {
        assert!(
            Notice::Command(crate::commands::CommandRefusal::NotAnArchive)
                .message(c)
                .contains(".tar.zst")
        );
    }
}

#[test]
fn open_terminal_here_starts_the_terminal_in_this_folder_or_says_none_is_installed() {
    let (rig, mut session) = plain();
    settle(&mut session);
    session.open_terminal_here(&|program: &str| program == "kgx");
    let calls = rig.spawner.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, "kgx");
    assert_eq!(
        calls[0].arguments,
        [format!(
            "--working-directory={}",
            rig.home.join("Documents").display()
        )]
    );

    session.open_terminal_here(&|_: &str| false);
    assert_eq!(rig.spawner.calls().len(), 1);
    assert_eq!(
        session
            .notice
            .as_ref()
            .unwrap()
            .message(crate::i18n::copy(crate::i18n::Locale::EnUs)),
        crate::i18n::EN_US.no_terminal
    );
}

#[test]
fn empty_trash_with_nothing_in_it_asks_nothing() {
    let (_rig, mut session) = plain();
    session.navigate_to(Location::Trash(files_core::TrashLocation::Root));
    settle(&mut session);
    if session.row_count() > 0 {
        // The reader in this rig sees no trash, so this does not happen; if
        // it ever does, the confirmation is what must come next.
        session.empty_trash(1);
        assert!(matches!(
            session.dialog,
            Some(crate::session::PendingDialog::ConfirmDelete { .. })
        ));
        return;
    }
    session.empty_trash(1);
    assert!(
        session.dialog.is_none(),
        "nothing to delete, nothing to confirm"
    );
}

#[test]
fn mount_from_the_drive_menu_asks_the_storage_layer_and_stays_put() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let before = session.location().clone();
    session.mount_device("/org/freedesktop/UDisks2/block_devices/sdb1");
    assert!(
        rig.link
            .calls()
            .contains(&"mount /org/freedesktop/UDisks2/block_devices/sdb1".to_string())
    );
    assert_eq!(session.location(), &before);
}

#[test]
fn the_details_pane_says_what_a_file_opens_with() {
    let (rig, session) = rig(
        vec![("text/plain".to_string(), id("org.example.Editor.desktop"))],
        CollectionMode::Service,
    );
    let mut entry = files_core::Entry::file(
        "notes.txt",
        files_core::LocalPath::new(rig.home.join("Documents/notes.txt")).unwrap(),
        EntryKind::File,
    );
    entry.mime = Some(mime("text/plain"));
    let name = session.opens_with(&entry).expect("an application");
    assert!(!name.is_empty());
    entry.mime = Some(mime("application/x-nothing-handles-this"));
    assert_eq!(session.opens_with(&entry), None);
    let folder = files_core::Entry::file(
        "Documents",
        files_core::LocalPath::new(rig.home.join("Documents")).unwrap(),
        EntryKind::Directory,
    );
    assert_eq!(session.opens_with(&folder), None);
}

#[test]
fn space_opens_the_selected_file_in_the_preview_program() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let notes = session
        .pane()
        .model()
        .iter_visible()
        .position(|entry| entry.name == "notes.txt")
        .expect("notes.txt is listed");
    session.set_preview_program("/build/target/debug/better-files-preview");
    session.apply_selection(crate::content::SelectionInput::Click(notes), 1);
    session.dispatch(crate::keys::Command::PreviewWindow, 1, 10);
    let calls = rig.spawner.calls();
    let last = calls.last().expect("the preview was started");
    assert_eq!(last.program, "/build/target/debug/better-files-preview");
    assert_eq!(
        last.arguments,
        [rig.home.join("Documents/notes.txt").display().to_string()]
    );
}

/// Ticket 179: a test executable (a build, in `target/…/deps`) has no
/// preview program beside it, so the rule finds none and nothing is started
/// through `PATH`; the side pane shows the file instead.
#[test]
fn with_no_preview_program_beside_a_build_nothing_is_started_and_the_pane_opens() {
    let (rig, mut session) = plain();
    settle(&mut session);
    assert!(crate::session::preview_program().is_err());
    let notes = session
        .pane()
        .model()
        .iter_visible()
        .position(|entry| entry.name == "notes.txt")
        .expect("notes.txt is listed");
    session.apply_selection(crate::content::SelectionInput::Click(notes), 1);
    let before = rig.spawner.calls().len();
    session.dispatch(crate::keys::Command::PreviewWindow, 1, 10);
    assert_eq!(rig.spawner.calls().len(), before, "nothing was started");
    assert!(session.preview.open, "the side pane shows the file");
}

#[test]
fn format_asks_first_validates_the_name_and_only_then_reaches_the_storage_layer() {
    let (rig, mut session) = plain();
    settle(&mut session);
    rig.link.push(DeviceNotice::Inventory(vec![report(
        "/dev/obj",
        None,
        ready(),
    )]));
    session.pump();
    session.request_format("/dev/obj");
    assert!(matches!(
        session.dialog,
        Some(crate::session::PendingDialog::Format { .. })
    ));
    assert!(
        rig.link.calls().is_empty(),
        "nothing is erased by opening the dialog"
    );

    session.choose_filesystem(storage_platform::FilesystemKind::Fat32);
    // FAT32 takes eleven characters at most: refused, nothing sent.
    session.confirm_erase("A NAME FAR TOO LONG");
    assert!(rig.link.calls().is_empty());

    session.request_format("/dev/obj");
    session.choose_filesystem(storage_platform::FilesystemKind::Fat32);
    session.confirm_erase("PHOTOS");
    assert_eq!(rig.link.calls(), ["format /dev/obj vfat PHOTOS"]);
    assert!(session.dialog.is_none());

    rig.link.push(DeviceNotice::Erased {
        object_path: "/dev/obj".into(),
        format: true,
        outcome: Ok(()),
    });
    session.pump();
    assert_eq!(
        session.notice.as_ref().unwrap().message(&EN_US),
        "USB Drive was formatted."
    );
}

#[test]
fn an_image_goes_to_a_whole_drive_named_with_every_volume_it_erases() {
    let (rig, mut session) = plain();
    settle(&mut session);
    let on_drive = |object_path: &str, label: &str, whole_disk: bool| {
        let mut row = report(object_path, None, ready());
        row.display_name = label.to_string();
        row.drive = Some("/drives/stick".to_string());
        row.drive_name = Some("Generic Flash Disk".to_string());
        row.size = 32 * 1024 * 1024 * 1024;
        row.whole_disk = whole_disk;
        if whole_disk {
            row.filesystem = None;
        }
        row
    };
    rig.link.push(DeviceNotice::Inventory(vec![
        on_drive("/dev/sdc", "32 GB Drive", true),
        on_drive("/dev/sdc1", "PHOTOS", false),
        on_drive("/dev/sdc2", "BACKUP", false),
        // A stick on another drive is neither a target nor erased.
        report("/dev/other", None, ready()),
    ]));
    session.pump();
    let image = rig.home.join("Documents/installer.iso");
    fs::write(&image, b"iso").unwrap();
    assert!(crate::context_menu::is_disk_image(&image));
    let targets = session.image_targets();
    assert_eq!(targets.len(), 1, "the drive, not each volume: {targets:?}");
    assert_eq!(targets[0].object_path, "/dev/sdc");
    assert_eq!(targets[0].name, "Generic Flash Disk · 32.0 GB");
    assert_eq!(targets[0].volumes, ["PHOTOS", "BACKUP"]);

    // A partition is not offered and cannot be asked for.
    session.request_write_image(files_core::LocalPath::new(&image).unwrap(), "/dev/sdc1");
    assert!(session.dialog.is_none());

    session.request_write_image(files_core::LocalPath::new(&image).unwrap(), "/dev/sdc");
    match &session.dialog {
        Some(crate::session::PendingDialog::WriteImage {
            device_label,
            volumes,
            ..
        }) => {
            assert_eq!(device_label, "Generic Flash Disk · 32.0 GB");
            assert_eq!(volumes, &["PHOTOS", "BACKUP"]);
        }
        other => panic!("expected the write-image dialog, got {other:?}"),
    }
    assert!(rig.link.calls().is_empty());
    session.confirm_erase("");
    assert_eq!(
        rig.link.calls(),
        [format!("write image /dev/sdc {}", image.display())]
    );

    rig.link.push(DeviceNotice::ImageProgress {
        object_path: "/dev/sdc".into(),
        written: 512,
        total: 2048,
    });
    session.pump();
    assert_eq!(
        session.notice.as_ref().unwrap().message(&EN_US),
        "Writing the image to Generic Flash Disk… 25%"
    );
}
