//! The shared thumbnail cache, as the freedesktop Thumbnail Managing
//! Standard defines it and as GNOME, KDE and folio use it
//! (folio: `src/thumbnails.cpp`).
//!
//! A thumbnail of `file:///a/b.png` is `~/.cache/thumbnails/<size>/<md5 of
//! the URI>.png`, and it is only good while its `Thumb::MTime` text chunk
//! equals the file's modification time. A file no thumbnailer could read gets
//! a fail marker, `fail/<program>/<md5>.png`, so nobody tries it again until
//! it changes. Better Files reads thumbnails any program made, and makes
//! them for the image types it can decode itself, writing them where every
//! other program will find them.
//!
//! Nothing is made for a file inside the cache itself, and a file larger
//! than [`MAX_SOURCE_BYTES`] is left to the type icon.

use std::fs;
use std::io::BufWriter;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};

/// The sizes the standard names, and the edge each is at most.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThumbSize {
    Normal,
    Large,
}

impl ThumbSize {
    pub fn folder(self) -> &'static str {
        match self {
            ThumbSize::Normal => "normal",
            ThumbSize::Large => "large",
        }
    }

    pub fn edge(self) -> u32 {
        match self {
            ThumbSize::Normal => 128,
            ThumbSize::Large => 256,
        }
    }
}

/// The program name fail markers are filed under.
pub const PROGRAM: &str = "better-files";

/// Larger images are not decoded for a thumbnail.
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// What the cache says about a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Lookup {
    /// A thumbnail that is current, at this path.
    Found(PathBuf),
    /// A fail marker that is current: do not try again.
    Failed,
    /// Nothing current.
    Missing,
}

/// One cache directory.
#[derive(Clone, Debug)]
pub struct ThumbnailCache {
    root: PathBuf,
}

impl ThumbnailCache {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `$XDG_CACHE_HOME/thumbnails`, or `~/.cache/thumbnails`.
    pub fn from_env() -> Option<Self> {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .map(|home| home.join(".cache"))
            })?;
        Some(Self::at(cache.join("thumbnails")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the thumbnail of `uri` at `size` is, made or not.
    pub fn path_for(&self, uri: &str, size: ThumbSize) -> PathBuf {
        self.root
            .join(size.folder())
            .join(format!("{}.png", hash(uri)))
    }

    /// What the cache holds for `file`: a current thumbnail at `size` (or the
    /// other size), a current fail marker from any program, or nothing.
    pub fn lookup(&self, file: &Path, size: ThumbSize) -> Lookup {
        let Ok(metadata) = fs::metadata(file) else {
            return Lookup::Missing;
        };
        let mtime = metadata.mtime();
        let uri = file_uri(file);
        let other = match size {
            ThumbSize::Normal => ThumbSize::Large,
            ThumbSize::Large => ThumbSize::Normal,
        };
        for size in [size, other] {
            let path = self.path_for(&uri, size);
            if is_current(&path, &uri, mtime) {
                return Lookup::Found(path);
            }
        }
        let name = format!("{}.png", hash(&uri));
        if let Ok(programs) = fs::read_dir(self.root.join("fail")) {
            for program in programs.flatten() {
                if is_current(&program.path().join(&name), &uri, mtime) {
                    return Lookup::Failed;
                }
            }
        }
        Lookup::Missing
    }

    /// Makes the thumbnail of a picture ([`crate::picture`]) at `size`,
    /// upright and within the preview's limits, writing it where the
    /// standard says. `thumbnailers` decode the kinds this build does not
    /// link (a `.jpg` that is really a HEIC included). A file that was tried
    /// and could not be decoded gets a fail marker; one nothing here can
    /// decode (no thumbnailer for it, no sandbox to run one in) gets none, so
    /// it is tried again once one is installed. Returns the thumbnail's
    /// path, or `None` when there is none.
    pub fn make(
        &self,
        file: &Path,
        size: ThumbSize,
        thumbnailers: &[Thumbnailer],
    ) -> Option<PathBuf> {
        if file.starts_with(&self.root) {
            return None;
        }
        let metadata = fs::metadata(file).ok()?;
        if !metadata.is_file() || metadata.len() > MAX_SOURCE_BYTES {
            return None;
        }
        let mtime = metadata.mtime();
        let uri = file_uri(file);
        let kind = crate::picture::kind_of(file, None).unwrap_or(crate::picture::PictureKind::Png);
        let decoded = match crate::picture::decode(
            file,
            kind,
            size.edge(),
            &crate::PreviewLimits::default(),
            thumbnailers,
            &crate::CancelToken::new(),
        ) {
            Ok(decoded) => Some(decoded),
            Err(
                crate::picture::PictureError::Unavailable
                | crate::picture::PictureError::NoSandbox(_)
                | crate::picture::PictureError::Stopped(_)
                | crate::picture::PictureError::Cancelled,
            ) => return None,
            Err(_) => None,
        };
        let Some(decoded) = decoded else {
            let marker = self
                .root
                .join("fail")
                .join(PROGRAM)
                .join(format!("{}.png", hash(&uri)));
            let pixel = image::RgbaImage::new(1, 1);
            let _ = write_png(&marker, &pixel, &uri, mtime);
            return None;
        };
        let path = self.path_for(&uri, size);
        write_png(&path, &decoded.image, &uri, mtime).ok()?;
        Some(path)
    }
}

/// `file://` and the path, with every byte outside the unreserved set and
/// `/` escaped, as the standard's examples are: `better_core::uri`'s
/// spelling, which the file manager calls share.
pub fn file_uri(path: &Path) -> String {
    better_core::uri::file_uri(path)
}

/// The MD5 of the URI, in lowercase hexadecimal.
pub fn hash(uri: &str) -> String {
    let digest = Md5::digest(uri.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether the PNG at `path` is a thumbnail of `uri` made at `mtime`.
fn is_current(path: &Path, uri: &str, mtime: i64) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let Ok(reader) = decoder.read_info() else {
        return false;
    };
    let info = reader.info();
    let mut stored_mtime = None;
    let mut stored_uri = None;
    for chunk in &info.uncompressed_latin1_text {
        match chunk.keyword.as_str() {
            "Thumb::MTime" => stored_mtime = chunk.text.trim().parse::<i64>().ok(),
            "Thumb::URI" => stored_uri = Some(chunk.text.clone()),
            _ => {}
        }
    }
    for chunk in &info.utf8_text {
        if let Ok(text) = chunk.get_text() {
            match chunk.keyword.as_str() {
                "Thumb::MTime" => stored_mtime = text.trim().parse::<i64>().ok(),
                "Thumb::URI" => stored_uri = Some(text),
                _ => {}
            }
        }
    }
    stored_mtime == Some(mtime) && stored_uri.is_none_or(|stored| stored == uri)
}

/// Writes a PNG with the standard's two required text chunks, through a
/// temporary file renamed into place so another program never reads half a
/// thumbnail. The folders are private to the person (0700), the file 0600.
fn write_png(path: &Path, pixels: &image::RgbaImage, uri: &str, mtime: i64) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(folder)?;
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    let temporary = folder.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    {
        let file = fs::File::create(&temporary)?;
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
        let mut encoder = png::Encoder::new(BufWriter::new(file), pixels.width(), pixels.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let io = |error: png::EncodingError| std::io::Error::other(error.to_string());
        encoder
            .add_text_chunk("Thumb::URI".to_string(), uri.to_string())
            .map_err(io)?;
        encoder
            .add_text_chunk("Thumb::MTime".to_string(), mtime.to_string())
            .map_err(io)?;
        encoder
            .add_text_chunk("Software".to_string(), PROGRAM.to_string())
            .map_err(io)?;
        let mut writer = encoder.write_header().map_err(io)?;
        writer.write_image_data(pixels.as_raw()).map_err(io)?;
        writer.finish().map_err(io)?;
    }
    fs::rename(&temporary, path)
}

/// One installed thumbnailer, as its `.thumbnailer` file describes it
/// (`/usr/share/thumbnailers/*.thumbnailer`, the format GNOME's and folio's
/// thumbnailing read).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thumbnailer {
    pub try_exec: Option<String>,
    /// The command, split into words; `%u`, `%i`, `%o`, `%s` are filled in.
    pub exec: Vec<String>,
    pub mime_types: Vec<String>,
}

/// How long one thumbnailer may run.
pub const THUMBNAILER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Reads a `.thumbnailer` file. `None` for one without `Exec` or types.
pub fn parse_thumbnailer(text: &str) -> Option<Thumbnailer> {
    let mut in_entry = false;
    let mut exec = None;
    let mut try_exec = None;
    let mut mime_types = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Thumbnailer Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        match line.split_once('=') {
            Some(("Exec", value)) => exec = Some(split_words(value)),
            Some(("TryExec", value)) => try_exec = Some(value.trim().to_string()),
            Some(("MimeType", value)) => {
                mime_types = value
                    .split(';')
                    .map(str::trim)
                    .filter(|mime| !mime.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            _ => {}
        }
    }
    let exec = exec.filter(|words| !words.is_empty())?;
    (!mime_types.is_empty()).then_some(Thumbnailer {
        try_exec,
        exec,
        mime_types,
    })
}

/// Desktop-entry style words: spaces separate, double quotes group.
fn split_words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut any = false;
    for character in value.trim().chars() {
        match character {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' | '\t' if !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            other => {
                word.push(other);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

/// Every thumbnailer in `<data dir>/thumbnailers` of each data directory,
/// the first directory winning for a type, that may be run: its file is
/// trusted ([`trusted`], owned by root) and the programs its `TryExec` and
/// `Exec` name are found where the sandbox will look for them
/// ([`SANDBOX_PATH`]).
pub fn load_thumbnailers(data_dirs: &[PathBuf]) -> Vec<Thumbnailer> {
    load_thumbnailers_owned_by(data_dirs, 0)
}

/// [`load_thumbnailers`] trusting files owned by `owner` instead of root:
/// tests, whose fixtures are their own.
pub fn load_thumbnailers_owned_by(data_dirs: &[PathBuf], owner: u32) -> Vec<Thumbnailer> {
    let probe = InsideSandbox(app_catalog_platform::HostProbe::with_path(Some(
        SANDBOX_PATH,
    )));
    let mut found = Vec::new();
    for dir in data_dirs {
        let folder = dir.join("thumbnailers");
        if !trusted(&folder, owner) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "thumbnailer"))
            .filter(|path| trusted(path, owner))
            .collect();
        files.sort();
        for file in files {
            if let Some(thumbnailer) = fs::read_to_string(&file)
                .ok()
                .and_then(|text| parse_thumbnailer(&text))
                .filter(|thumbnailer| thumbnailer.runs_with(&probe))
            {
                found.push(thumbnailer);
            }
        }
    }
    found
}

/// Programs found where the sandbox can run them: on [`SANDBOX_PATH`] by
/// name, or named by an absolute path under `/usr` or `/bin`. An absolute
/// `Exec` or `TryExec` elsewhere (`/opt/...`, a home folder) resolves on the
/// host and is not there inside the sandbox, so it is refused before it is
/// ever run.
struct InsideSandbox(app_catalog_platform::HostProbe);

impl app_catalog_core::record::ExecutableProbe for InsideSandbox {
    fn resolve(&self, program: &str) -> Option<PathBuf> {
        self.0
            .resolve(program)
            .filter(|path| path.starts_with("/usr/") || path.starts_with("/bin/"))
    }
}

/// Where a sandboxed thumbnailer's programs are looked for: the sandbox
/// sees `/usr` and nothing else of the host's programs.
pub const SANDBOX_PATH: &str = "/usr/bin:/bin";

/// Whether a thumbnailer file, or its folder, may be trusted: a regular file
/// or folder (not a link) owned by `owner` (root outside tests) that nobody
/// else can write. A `.thumbnailer` file names a program to run on every
/// file of its types, so one the person, another user, or a program running
/// as the person could have written is not read: that excludes
/// `~/.local/share/thumbnailers` and a user's Flatpak exports, which GNOME
/// reads.
pub fn trusted(path: &Path, owner: u32) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        (meta.is_file() || meta.is_dir()) && meta.uid() == owner && meta.mode() & 0o022 == 0
    })
}

impl Thumbnailer {
    /// Whether the programs it names are there to run: its `TryExec`, by the
    /// rule every desktop entry follows (`app_catalog_core::try_exec_found`),
    /// and its `Exec`'s program, both found on `probe`'s path.
    pub fn runs_with(&self, probe: &dyn app_catalog_core::record::ExecutableProbe) -> bool {
        let try_exec_ok = app_catalog_core::record::try_exec_found(
            |key| {
                (key == "TryExec")
                    .then_some(self.try_exec.as_deref())
                    .flatten()
            },
            probe,
        )
        .unwrap_or(true);
        try_exec_ok
            && self
                .exec
                .first()
                .is_some_and(|program| probe.resolve(program).is_some())
    }

    /// The words to run for `file`, writing `output` at `size` pixels: each
    /// field code replaced in one pass from the left, so a `%s` inside the
    /// file's own name stays as it is.
    pub fn command(&self, file: &Path, output: &Path, size: u32) -> Vec<String> {
        let uri = file_uri(file);
        let input = file.to_string_lossy();
        let output = output.to_string_lossy();
        let size = size.to_string();
        self.exec
            .iter()
            .map(|word| {
                let mut filled = String::with_capacity(word.len());
                let mut characters = word.chars();
                while let Some(character) = characters.next() {
                    if character != '%' {
                        filled.push(character);
                        continue;
                    }
                    match characters.next() {
                        Some('u') => filled.push_str(&uri),
                        Some('i') => filled.push_str(&input),
                        Some('o') => filled.push_str(&output),
                        Some('s') => filled.push_str(&size),
                        Some('%') => filled.push('%'),
                        Some(other) => {
                            filled.push('%');
                            filled.push(other);
                        }
                        None => filled.push('%'),
                    }
                }
                filled
            })
            .collect()
    }
}

impl ThumbnailCache {
    /// Makes a thumbnail with an installed thumbnailer for `mime`: runs it
    /// (its words as a list, never a shell) into a private temporary file,
    /// stops it after [`THUMBNAILER_TIMEOUT`], then stores the picture with
    /// the standard's text chunks. A thumbnailer that fails or times out
    /// leaves a fail marker. `None` when no thumbnailer takes the type.
    pub fn make_with(
        &self,
        file: &Path,
        mime: &str,
        size: ThumbSize,
        thumbnailers: &[Thumbnailer],
    ) -> Option<PathBuf> {
        if file.starts_with(&self.root) {
            return None;
        }
        let thumbnailer = thumbnailers
            .iter()
            .find(|candidate| candidate.mime_types.iter().any(|known| known == mime))?;
        let metadata = fs::metadata(file).ok()?;
        let mtime = metadata.mtime();
        let uri = file_uri(file);
        let picture =
            match run_thumbnailer(thumbnailer, file, size.edge(), THUMBNAILER_TIMEOUT, None) {
                Ok((_folder, png)) => crate::picture::decode(
                    &png,
                    crate::picture::PictureKind::Png,
                    size.edge(),
                    &crate::PreviewLimits::default(),
                    &[],
                    &crate::CancelToken::new(),
                )
                .ok(),
                // Never run: nothing to remember about the file.
                Err(
                    crate::sandbox::RunError::NoSandbox(_)
                    | crate::sandbox::RunError::TimedOut
                    | crate::sandbox::RunError::Cancelled,
                ) => {
                    return None;
                }
                Err(crate::sandbox::RunError::Failed) => None,
            };
        let Some(picture) = picture else {
            let marker = self
                .root
                .join("fail")
                .join(PROGRAM)
                .join(format!("{}.png", hash(&uri)));
            let _ = write_png(&marker, &image::RgbaImage::new(1, 1), &uri, mtime);
            return None;
        };
        let path = self.path_for(&uri, size);
        write_png(&path, &picture.image, &uri, mtime).ok()?;
        Some(path)
    }
}

/// Runs an installed thumbnailer for `file` in the sandbox
/// ([`crate::sandbox`]): its words as a list, never a shell, filled in with
/// the paths it sees there, and stopped with everything it started after
/// `limit` or when `cancel` is set. Returns the private folder, which removes
/// itself when dropped, and the PNG it wrote.
pub fn run_thumbnailer(
    thumbnailer: &Thumbnailer,
    file: &Path,
    size: u32,
    limit: std::time::Duration,
    cancel: Option<&crate::CancelToken>,
) -> Result<(tempfile::TempDir, PathBuf), crate::sandbox::RunError> {
    run_thumbnailer_with(
        Path::new(crate::sandbox::BWRAP),
        thumbnailer,
        file,
        size,
        limit,
        cancel,
    )
}

/// [`run_thumbnailer`] with bubblewrap at `bwrap`.
pub fn run_thumbnailer_with(
    bwrap: &Path,
    thumbnailer: &Thumbnailer,
    file: &Path,
    size: u32,
    limit: std::time::Duration,
    cancel: Option<&crate::CancelToken>,
) -> Result<(tempfile::TempDir, PathBuf), crate::sandbox::RunError> {
    let inside = PathBuf::from(crate::sandbox::input_inside(file));
    let words = thumbnailer.command(&inside, Path::new(crate::sandbox::OUTPUT_INSIDE), size);
    crate::sandbox::run(bwrap, &words, file, limit, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_md5_of_the_escaped_uri() {
        // MD5 test vectors from RFC 1321.
        assert_eq!(hash(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hash("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            file_uri(Path::new("/home/a/My Photo#1.png")),
            "file:///home/a/My%20Photo%231.png"
        );
        assert_eq!(
            file_uri(Path::new("/a/相片.jpg")),
            "file:///a/%E7%9B%B8%E7%89%87.jpg"
        );
    }

    fn picture(path: &Path, width: u32, height: u32) {
        image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn a_made_thumbnail_is_found_where_every_program_looks_and_fits_its_size() {
        let root = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::at(root.path().join("cache/thumbnails"));
        let photo = root.path().join("photo.png");
        picture(&photo, 600, 300);
        assert_eq!(cache.lookup(&photo, ThumbSize::Large), Lookup::Missing);

        let made = cache
            .make(&photo, ThumbSize::Large, &[])
            .expect("a thumbnail");
        assert_eq!(made, cache.path_for(&file_uri(&photo), ThumbSize::Large));
        assert_eq!(
            cache.lookup(&photo, ThumbSize::Large),
            Lookup::Found(made.clone())
        );
        // The smaller size falls back to the larger one already made.
        assert_eq!(
            cache.lookup(&photo, ThumbSize::Normal),
            Lookup::Found(made.clone())
        );
        let (width, height) = image::image_dimensions(&made).unwrap();
        assert_eq!((width, height), (256, 128));
        let mode = fs::metadata(&made).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn a_thumbnail_older_than_its_file_is_not_used() {
        let root = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::at(root.path().join("thumbnails"));
        let photo = root.path().join("photo.png");
        picture(&photo, 64, 64);
        cache.make(&photo, ThumbSize::Normal, &[]).unwrap();
        // The file changes: a different mtime.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
        fs::File::options()
            .write(true)
            .open(&photo)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(cache.lookup(&photo, ThumbSize::Normal), Lookup::Missing);
    }

    #[test]
    fn a_file_that_cannot_be_decoded_gets_a_fail_marker_that_any_program_left() {
        let root = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::at(root.path().join("thumbnails"));
        let broken = root.path().join("broken.png");
        fs::write(&broken, b"not a png").unwrap();
        assert_eq!(cache.make(&broken, ThumbSize::Normal, &[]), None);
        assert_eq!(cache.lookup(&broken, ThumbSize::Normal), Lookup::Failed);
        assert!(
            root.path()
                .join("thumbnails/fail/better-files")
                .join(format!("{}.png", hash(&file_uri(&broken))))
                .is_file()
        );
    }

    #[test]
    fn nothing_is_made_for_a_file_inside_the_cache() {
        let root = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::at(root.path().join("thumbnails"));
        let inside = root.path().join("thumbnails/normal/x.png");
        fs::create_dir_all(inside.parent().unwrap()).unwrap();
        picture(&inside, 10, 10);
        assert_eq!(cache.make(&inside, ThumbSize::Normal, &[]), None);
    }

    #[test]
    fn a_thumbnailer_file_reads_as_its_command_and_types() {
        let thumbnailer = parse_thumbnailer(
            "[Thumbnailer Entry]\nTryExec=evince-thumbnailer\nExec=evince-thumbnailer -s %s %u %o\nMimeType=application/pdf;image/tiff;\n",
        )
        .unwrap();
        assert_eq!(thumbnailer.mime_types, ["application/pdf", "image/tiff"]);
        let words = thumbnailer.command(Path::new("/a/b c.pdf"), Path::new("/t/o.png"), 256);
        assert_eq!(
            words,
            [
                "evince-thumbnailer",
                "-s",
                "256",
                "file:///a/b%20c.pdf",
                "/t/o.png"
            ]
        );
        assert!(parse_thumbnailer("[Other]\nExec=x\nMimeType=a/b;").is_none());
        assert!(parse_thumbnailer("[Thumbnailer Entry]\nExec=x\n").is_none());
    }

    /// Whether bubblewrap can make a sandbox here: a skip on a developer's
    /// machine without it, a failure under CI.
    macro_rules! require_sandbox {
        () => {
            test_prerequisites::require!(
                "bwrap (bubblewrap) able to make a sandbox",
                crate::sandbox::usable(Path::new(crate::sandbox::BWRAP))
            )
        };
    }

    /// A stand-in thumbnailer: `/bin/sh -c SCRIPT` (never a file the test
    /// wrote), with `$1` the input and `$2` the output as it sees them.
    fn shell(script: &str, mime: &str) -> Thumbnailer {
        Thumbnailer {
            try_exec: None,
            exec: vec![
                "/bin/sh".into(),
                "-c".into(),
                script.into(),
                "thumbnailer".into(),
                "%i".into(),
                "%o".into(),
            ],
            mime_types: vec![mime.into()],
        }
    }

    #[test]
    fn an_installed_thumbnailer_fills_the_cache_and_a_slow_one_is_stopped() {
        require_sandbox!();
        let root = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::at(root.path().join("thumbnails"));
        // The "document" is a picture, which the stand-in copies to %o.
        let document = root.path().join("doc.pdf");
        let drawn = root.path().join("drawn.png");
        picture(&drawn, 300, 400);
        fs::rename(&drawn, &document).unwrap();
        let thumbnailers = vec![shell("cp \"$1\" \"$2\"", "application/pdf")];
        let made = cache
            .make_with(
                &document,
                "application/pdf",
                ThumbSize::Large,
                &thumbnailers,
            )
            .expect("a thumbnail");
        assert_eq!(
            cache.lookup(&document, ThumbSize::Large),
            Lookup::Found(made.clone())
        );
        assert_eq!(image::image_dimensions(&made).unwrap(), (192, 256));
        assert_eq!(
            cache.make_with(&document, "text/plain", ThumbSize::Large, &thumbnailers),
            None
        );

        let slow_doc = root.path().join("slow.pdf");
        fs::write(&slow_doc, b"x").unwrap();
        let started = std::time::Instant::now();
        assert_eq!(
            run_thumbnailer(
                &shell("sleep 30", "application/pdf"),
                &slow_doc,
                128,
                std::time::Duration::from_millis(500),
                None
            )
            .map(|_| ()),
            Err(crate::sandbox::RunError::TimedOut)
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// The thumbnailer writes into a folder only this user can enter, under
    /// a name nobody can guess, and the folder is gone afterwards.
    #[test]
    fn a_thumbnailer_writes_into_a_private_folder_that_is_removed_afterwards() {
        require_sandbox!();
        let root = tempfile::tempdir().unwrap();
        let document = root.path().join("doc.pdf");
        let drawn = root.path().join("drawn.png");
        picture(&drawn, 64, 64);
        fs::rename(&drawn, &document).unwrap();
        let (folder, output) = run_thumbnailer(
            &shell("cp \"$1\" \"$2\"", "application/pdf"),
            &document,
            128,
            std::time::Duration::from_secs(20),
            None,
        )
        .expect("a picture");
        let kept = folder.path().to_path_buf();
        assert_eq!(
            fs::metadata(&kept).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(output.starts_with(&kept));
        drop(folder);
        assert!(!output.exists());
        assert!(!kept.exists(), "the folder went too");
    }

    /// Each field code is replaced once, left to right: a `%s` or `%o` in the
    /// file's own name is part of the name.
    #[test]
    fn field_codes_are_replaced_in_one_pass() {
        let thumbnailer = shell("x", "a/b");
        let thumbnailer = Thumbnailer {
            exec: vec![
                "t".into(),
                "-s".into(),
                "%s".into(),
                "%i".into(),
                "%o".into(),
                "100%%".into(),
                "%x".into(),
            ],
            ..thumbnailer
        };
        assert_eq!(
            thumbnailer.command(Path::new("/d/a%s%o.heic"), Path::new("/t/o.png"), 256),
            ["t", "-s", "256", "/d/a%s%o.heic", "/t/o.png", "100%", "%x"]
        );
    }

    /// Only a thumbnailer file root owns, that nobody else can write, and
    /// whose `TryExec` and `Exec` programs are found where the sandbox looks,
    /// is read; the tests trust their own user in root's place.
    #[test]
    fn only_trusted_thumbnailers_whose_programs_exist_are_read() {
        use std::os::unix::fs::MetadataExt;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("share");
        let folder = data.join("thumbnailers");
        fs::create_dir_all(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
        let write = |name: &str, text: &str, mode: u32| {
            let path = folder.join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        };
        write(
            "good.thumbnailer",
            "[Thumbnailer Entry]\nTryExec=sh\nExec=sh -c x %i %o\nMimeType=application/x-one;\n",
            0o644,
        );
        write(
            "missing.thumbnailer",
            "[Thumbnailer Entry]\nTryExec=no-such-program-better-os\nExec=sh %i\nMimeType=image/avif;\n",
            0o644,
        );
        write(
            "elsewhere.thumbnailer",
            "[Thumbnailer Entry]\nExec=/opt/x/thumb %i %o\nMimeType=image/x-nikon-nef;\n",
            0o644,
        );
        // A program that exists on the host, outside what the sandbox sees:
        // a link the test makes to `true`, named by its absolute path, in
        // `Exec` and in `TryExec`.
        let outside = root.path().join("thumb");
        std::os::unix::fs::symlink("/bin/true", &outside).unwrap();
        write(
            "outside-exec.thumbnailer",
            &format!(
                "[Thumbnailer Entry]\nExec={} %i %o\nMimeType=image/x-canon-cr2;\n",
                outside.display()
            ),
            0o644,
        );
        write(
            "outside-tryexec.thumbnailer",
            &format!(
                "[Thumbnailer Entry]\nTryExec={}\nExec=sh %i %o\nMimeType=image/x-sony-arw;\n",
                outside.display()
            ),
            0o644,
        );
        write(
            "writable.thumbnailer",
            "[Thumbnailer Entry]\nExec=sh %i %o\nMimeType=image/tiff;\n",
            0o664,
        );
        let me = fs::metadata(root.path()).unwrap().uid();
        let found = load_thumbnailers_owned_by(std::slice::from_ref(&data), me);
        let types: Vec<&str> = found
            .iter()
            .flat_map(|thumbnailer| thumbnailer.mime_types.iter().map(String::as_str))
            .collect();
        assert_eq!(types, ["application/x-one"]);
        // The same files are not root's, so the real loader reads none.
        if me != 0 {
            assert!(load_thumbnailers(&[data]).is_empty());
        }
    }
}
