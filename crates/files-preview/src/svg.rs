//! Drawings (SVG, SVGZ), drawn in a child process (ticket 331, after its
//! second review; `engineering/specs/files-preview-policy.md`, "Preview:
//! pictures").
//!
//! usvg and resvg are a parser and a renderer for a language with
//! references, filters, masks and patterns: three reviews found three ways
//! to make them take the file manager down (unpacking without a limit,
//! recursion deep enough to overflow the stack, drawing work no estimate
//! caught). So they run in a child: Better Files' own program started in a
//! hidden mode ([`HELPER_FLAG`]), handed the drawing's text on its standard
//! input, answering with the pixels on its standard output in a fixed,
//! length-checked frame ([`encode_frame`], [`decode_frame`]). The child
//! runs in the bubblewrap sandbox with the seccomp filter when one can be
//! made, and with the same filter installed by itself when not, always
//! under [`HELPER_LIMITS`]: an address-space, CPU-time and file-size limit,
//! and a wall clock after which its process group is killed. A crash, a
//! limit or a time-out there costs this one preview, which says so and is
//! tried again next time.
//!
//! Before the child, two cheap gates in this process: the text is read no
//! further than the source limit and unpacked no further than
//! [`MAX_SVG_TEXT`], and its element nesting, counted from the raw text
//! without parsing, may be at most [`MAX_SVG_DEPTH`].

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use image::RgbaImage;

use crate::picture::{Decoded, PictureError};
use crate::sandbox::{self, Confinement, Limits, RunError};
use crate::{CancelToken, PreviewLimits};

/// The most text a drawing may be, unpacked from SVGZ or not.
pub const MAX_SVG_TEXT: u64 = 8 * 1024 * 1024;
/// The deepest element nesting a drawing may have. usvg 0.46 refuses about
/// 3,000 levels and its parser overflows a thread's stack well before
/// 10,000; real drawings stay under a hundred.
pub const MAX_SVG_DEPTH: usize = 256;
/// The most elements a drawing may stand for, every `<use>` expanded:
/// checked in the child, before usvg builds them.
pub const MAX_SVG_ELEMENTS: u64 = 100_000;

/// The hidden argument that makes Better Files' program draw one SVG and
/// exit. Never shown in `--help`.
pub const HELPER_FLAG: &str = "--better-files-draw-svg";

/// What the drawing helper may spend.
pub const HELPER_LIMITS: Limits = Limits {
    address_space: 1024 * 1024 * 1024,
    cpu_seconds: Some(5),
    // It writes no file at all; its answer goes through a pipe, which this
    // limit does not count.
    file_size: 0,
    wall: Duration::from_secs(8),
};

/// The helper's exit codes besides success.
const EXIT_TOO_COMPLEX: i32 = 10;
const EXIT_FAILED: i32 = 11;
const EXIT_USAGE: i32 = 12;
/// Its standard input or output failed: not the drawing's fault.
const EXIT_IO: i32 = 13;
/// It could not confine itself, so it drew nothing.
const EXIT_CONFINE: i32 = 14;

/// The program run in helper mode: set by a program that is not Better
/// Files' own (a test's stand-in), otherwise the running program.
static HELPER: OnceLock<PathBuf> = OnceLock::new();

/// Names the program that draws in helper mode, once per process. The two
/// Better Files programs need not call this: they are their own helper.
pub fn set_helper(program: PathBuf) {
    let _ = HELPER.set(program);
}

fn helper() -> Result<PathBuf, PictureError> {
    if let Some(program) = HELPER.get() {
        return Ok(program.clone());
    }
    std::env::current_exe().map_err(|error| PictureError::Stopped(error.to_string()))
}

// --- In this process: the gates and the parent's side ------------------------

/// The drawing's text: read no further than the source limit, unpacked
/// (SVGZ) no further than [`MAX_SVG_TEXT`].
pub fn svg_text(path: &Path, limits: &PreviewLimits) -> Result<String, PictureError> {
    let unreadable = |error: std::io::Error| PictureError::Unreadable(error.to_string());
    let file = File::open(path).map_err(unreadable)?;
    let mut raw = Vec::new();
    file.take(limits.max_source_bytes.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(unreadable)?;
    if raw.len() as u64 > limits.max_source_bytes {
        let actual = std::fs::metadata(path).map_or(raw.len() as u64, |meta| meta.len());
        return Err(PictureError::TooLarge {
            limit: limits.max_source_bytes,
            actual,
        });
    }
    let text = if raw.starts_with(&[0x1f, 0x8b]) {
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(raw.as_slice())
            .take(MAX_SVG_TEXT + 1)
            .read_to_end(&mut unpacked)
            .map_err(|_| PictureError::Failed("the compressed drawing is damaged".to_string()))?;
        if unpacked.len() as u64 > MAX_SVG_TEXT {
            return Err(PictureError::TooLargeUnpacked {
                limit: MAX_SVG_TEXT,
            });
        }
        unpacked
    } else {
        if raw.len() as u64 > MAX_SVG_TEXT {
            return Err(PictureError::TooLarge {
                limit: MAX_SVG_TEXT,
                actual: raw.len() as u64,
            });
        }
        raw
    };
    String::from_utf8(text)
        .map_err(|_| PictureError::Failed("the drawing is not UTF-8 text".to_string()))
}

/// The deepest element nesting in `text`, counted from the characters
/// without building anything (no recursion, no allocation per element):
/// start tags open a level, end tags and `/>` close one; comments, CDATA,
/// processing instructions and declarations are skipped, and `>` inside a
/// quoted attribute value is not the tag's end.
pub fn nesting_depth(text: &str) -> usize {
    let bytes = text.as_bytes();
    let find = |from: usize, needle: &[u8]| {
        bytes[from.min(bytes.len())..]
            .windows(needle.len())
            .position(|window| window == needle)
            .map_or(bytes.len(), |at| from + at + needle.len())
    };
    let mut depth: usize = 0;
    let mut deepest = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'<' {
            at += 1;
            continue;
        }
        let rest = &bytes[at..];
        if rest.starts_with(b"<!--") {
            at = find(at + 4, b"-->");
        } else if rest.starts_with(b"<![CDATA[") {
            at = find(at + 9, b"]]>");
        } else if rest.starts_with(b"<?") {
            at = find(at + 2, b"?>");
        } else if rest.starts_with(b"<!") {
            // A declaration; a DOCTYPE's internal subset ends at `]>`.
            let close = find(at + 2, b">");
            let bracket = bytes[at..close.min(bytes.len())].contains(&b'[');
            at = if bracket { find(at + 2, b"]>") } else { close };
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            at = find(at + 2, b">");
        } else {
            // A start tag: to its `>`, outside quotes.
            let mut quote = None;
            let mut end = at + 1;
            while end < bytes.len() {
                match (quote, bytes[end]) {
                    (None, b'"' | b'\'') => quote = Some(bytes[end]),
                    (Some(q), c) if c == q => quote = None,
                    (None, b'>') => break,
                    _ => {}
                }
                end += 1;
            }
            let self_closing = end > at + 1 && bytes[end - 1] == b'/';
            if !self_closing {
                depth += 1;
                deepest = deepest.max(depth);
            }
            at = end + 1;
        }
    }
    deepest
}

/// Draws the SVG at `path`, at most `edge` pixels on its longer side, in the
/// helper.
pub fn draw(
    path: &Path,
    edge: u32,
    limits: &PreviewLimits,
    cancel: &CancelToken,
) -> Result<Decoded, PictureError> {
    let text = svg_text(path, limits)?;
    if nesting_depth(&text) > MAX_SVG_DEPTH {
        return Err(PictureError::TooComplex);
    }
    if cancel.is_cancelled() {
        return Err(PictureError::Cancelled);
    }
    let helper = helper()?;
    draw_with(
        Path::new(sandbox::BWRAP),
        &helper,
        text.into_bytes(),
        edge,
        cancel,
        HELPER_LIMITS,
    )
}

/// [`draw`] after the gates, with bubblewrap at `bwrap`, `helper` as the
/// program, and `limits`: apart for tests.
pub fn draw_with(
    bwrap: &Path,
    helper: &Path,
    text: Vec<u8>,
    edge: u32,
    cancel: &CancelToken,
    limits: Limits,
) -> Result<Decoded, PictureError> {
    let edge = edge.clamp(1, 8192);
    let arguments = vec![HELPER_FLAG.to_string(), edge.to_string()];
    let answer = run_helper(
        bwrap,
        helper,
        &arguments,
        text,
        frame_capacity(edge),
        cancel,
        limits,
    )?;
    match answer.status.code() {
        // A frame that is not exactly one is the helper's failure, not the
        // drawing's: tried again next time.
        Some(0) => decode_frame(&answer.output, edge).ok_or_else(|| {
            PictureError::Stopped("the drawing helper's answer was malformed".into())
        }),
        Some(EXIT_TOO_COMPLEX) => Err(PictureError::TooComplex),
        // usvg's own refusal of the drawing: the file's fault.
        Some(EXIT_FAILED) => Err(PictureError::Failed(answer.said.trim().to_string())),
        Some(code) => Err(PictureError::Stopped(format!(
            "the drawing helper stopped with code {code}: {}",
            answer.said.trim()
        ))),
        None => {
            use std::os::unix::process::ExitStatusExt;
            Err(PictureError::Stopped(format!(
                "the drawing helper was ended by signal {} (a limit, or a fault)",
                answer.status.signal().unwrap_or(0)
            )))
        }
    }
}

/// What a helper run left.
#[derive(Debug)]
pub struct Answer {
    pub status: std::process::ExitStatus,
    /// Its standard output, at most the capacity asked for plus one byte.
    pub output: Vec<u8>,
    /// The start of its standard error.
    pub said: String,
    /// How it was confined.
    pub confinement: Confinement,
}

/// Runs `helper` with `arguments` under `limits`: in the sandbox where
/// bubblewrap at `bwrap` can make one (and, should bubblewrap itself fail to
/// set it up this time, again without it), and otherwise as a limited child
/// with the seccomp filter. `input` goes to its standard input; at most
/// `capacity` bytes of its output are kept.
pub fn run_helper(
    bwrap: &Path,
    helper: &Path,
    arguments: &[String],
    input: Vec<u8>,
    capacity: usize,
    cancel: &CancelToken,
    limits: Limits,
) -> Result<Answer, PictureError> {
    if let Ok(route) = sandbox::route(bwrap) {
        let answer = run_once(
            Some(&route),
            helper,
            arguments,
            input.clone(),
            capacity,
            cancel,
            limits,
        )?;
        // bubblewrap's own failure to set the sandbox up, or the launcher's
        // refusal, before the helper ran: their exit codes and their own
        // words.
        let setup_failed = (answer.status.code() == Some(1)
            && answer.said.trim_start().starts_with("bwrap:"))
            || (matches!(answer.status.code(), Some(64 | 65))
                && answer
                    .said
                    .trim_start()
                    .starts_with("better-files-sandbox:"));
        if !setup_failed {
            return Ok(answer);
        }
    }
    run_once(None, helper, arguments, input, capacity, cancel, limits)
}

#[allow(clippy::too_many_arguments)]
fn run_once(
    route: Option<&sandbox::Route>,
    helper: &Path,
    arguments: &[String],
    input: Vec<u8>,
    capacity: usize,
    cancel: &CancelToken,
    limits: Limits,
) -> Result<Answer, PictureError> {
    let confinement = match route {
        Some(route) => route.confinement(),
        None => Confinement::LimitsOnly,
    };
    let mut started = sandbox::start(confinement, limits, |_folder, fd| {
        let mut command = match route {
            Some(route) => route.command(
                &sandbox::Request::Helper {
                    program: helper.to_path_buf(),
                    arguments: arguments.to_vec(),
                },
                fd,
            ),
            None => {
                let mut command = Command::new(helper);
                command.args(arguments).env_clear().current_dir("/");
                command
            }
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    })
    .map_err(|_| PictureError::Stopped("the drawing helper could not be started".into()))?;
    let stopped = |why: &str| PictureError::Stopped(why.to_string());
    // The input goes in, the answer and at most a few lines of words come
    // out, each on a thread of its own so a full pipe never holds another.
    let mut stdin = started
        .child
        .stdin
        .take()
        .ok_or_else(|| stopped("no input"))?;
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let stdout = started
        .child
        .stdout
        .take()
        .ok_or_else(|| stopped("no output"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(capacity as u64 + 1).read_to_end(&mut bytes);
        bytes
    });
    let stderr = started
        .child
        .stderr
        .take()
        .ok_or_else(|| stopped("no output"))?;
    let complaint = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = stderr.take(2048).read_to_string(&mut said);
        said
    });
    let status = sandbox::wait(&mut started.child, limits.wall, Some(cancel));
    let _ = writer.join();
    let output = reader.join().unwrap_or_default();
    let said = complaint.join().unwrap_or_default();
    match status {
        Ok(status) => Ok(Answer {
            status,
            output,
            said,
            confinement,
        }),
        Err(RunError::Cancelled) => Err(PictureError::Cancelled),
        Err(RunError::TimedOut) => Err(stopped(&format!(
            "drawing took longer than {} seconds",
            limits.wall.as_secs()
        ))),
        Err(_) => Err(stopped("the drawing helper failed")),
    }
}

// --- The frame ---------------------------------------------------------------

const MAGIC: &[u8; 4] = b"BFSV";
const VERSION: u32 = 1;
const HEADER: usize = 24;

/// The most bytes a frame at `edge` may be.
pub fn frame_capacity(edge: u32) -> usize {
    HEADER + edge as usize * edge as usize * 4
}

/// A drawn picture as the helper writes it: `BFSV`, version 1, width,
/// height, the drawing's own width and height (all little-endian `u32`),
/// then `width × height × 4` bytes of RGBA.
pub fn encode_frame(image: &RgbaImage, source: (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + image.as_raw().len());
    out.extend_from_slice(MAGIC);
    for value in [VERSION, image.width(), image.height(), source.0, source.1] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(image.as_raw());
    out
}

/// The frame back, or `None` for anything that is not exactly one: the
/// wrong mark or version, a size of zero or over `edge`, or a length that is
/// not the header and `width × height × 4`.
pub fn decode_frame(bytes: &[u8], edge: u32) -> Option<Decoded> {
    if bytes.len() < HEADER || &bytes[..4] != MAGIC {
        return None;
    }
    let field = |index: usize| {
        let at = 4 + index * 4;
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
    };
    let (version, width, height, source_width, source_height) =
        (field(0), field(1), field(2), field(3), field(4));
    if version != VERSION
        || width == 0
        || height == 0
        || width > edge
        || height > edge
        || source_width == 0
        || source_height == 0
    {
        return None;
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if bytes.len() != HEADER.checked_add(pixels)? {
        return None;
    }
    let image = RgbaImage::from_raw(width, height, bytes[HEADER..].to_vec())?;
    Some(Decoded {
        image,
        source_size: Some((source_width, source_height)),
        format: "SVG",
        scalable: true,
    })
}

// --- In the helper -------------------------------------------------------------

/// Better Files' programs call this first thing in `main`: with
/// [`HELPER_FLAG`] it draws the SVG on standard input and returns the exit
/// code to leave with; otherwise `None`, and the program goes on.
pub fn helper_main(arguments: &[OsString]) -> Option<i32> {
    if arguments.get(1).is_none_or(|flag| flag != HELPER_FLAG) {
        return None;
    }
    let Some(edge) = arguments
        .get(2)
        .and_then(|edge| edge.to_str())
        .and_then(|edge| edge.parse::<u32>().ok())
        .filter(|edge| (1..=8192).contains(edge))
    else {
        return Some(EXIT_USAGE);
    };
    // Before a byte of the drawing is read: no file, no network, no new
    // program, no process (`crate::confine`). Without the allow-list it does
    // not draw at all.
    if let Err(why) = crate::confine::drawing_process() {
        eprintln!("{why}");
        return Some(EXIT_CONFINE);
    }
    let mut text = Vec::new();
    if std::io::stdin()
        .take(MAX_SVG_TEXT + 1)
        .read_to_end(&mut text)
        .is_err()
        || text.len() as u64 > MAX_SVG_TEXT
    {
        return Some(EXIT_IO);
    }
    let Ok(text) = String::from_utf8(text) else {
        eprintln!("the drawing is not UTF-8 text");
        return Some(EXIT_FAILED);
    };
    match render(&text, edge) {
        Ok(frame) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(&frame).and_then(|()| out.flush()).is_err() {
                return Some(EXIT_IO);
            }
            Some(0)
        }
        Err(PictureError::TooComplex) => Some(EXIT_TOO_COMPLEX),
        Err(error) => {
            eprintln!("{}", describe(&error));
            Some(EXIT_FAILED)
        }
    }
}

fn describe(error: &PictureError) -> String {
    match error {
        PictureError::Failed(message) => message.clone(),
        other => format!("{other:?}"),
    }
}

/// Draws `text` at most `edge` pixels on its longer side, as a frame. Runs
/// in the helper, and in tests.
pub fn render(text: &str, edge: u32) -> Result<Vec<u8>, PictureError> {
    use resvg::{tiny_skia, usvg};
    if nesting_depth(text) > MAX_SVG_DEPTH || expanded_elements(text)? > MAX_SVG_ELEMENTS {
        return Err(PictureError::TooComplex);
    }
    // Nothing an SVG names outside itself is fetched: no file beside it, no
    // embedded raster it would hand to another decoder.
    let options = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(text, &options)
        .map_err(|error| PictureError::Failed(error.to_string()))?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    if !longest.is_finite() || longest <= 0.0 {
        return Err(PictureError::Failed("the drawing has no size".to_string()));
    }
    let scale = edge as f32 / longest;
    let width = ((size.width() * scale).round() as u32).clamp(1, edge);
    let height = ((size.height() * scale).round() as u32).clamp(1, edge);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| PictureError::Failed("the drawing has no size".to_string()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let image = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| PictureError::Failed("the drawing has no size".to_string()))?;
    let source = (
        size.width().round().clamp(1.0, u32::MAX as f32) as u32,
        size.height().round().clamp(1.0, u32::MAX as f32) as u32,
    );
    Ok(encode_frame(&image, source))
}

/// How many elements the drawing stands for once each `<use>` is replaced
/// by what it names, counted without expanding anything: a depth-first walk
/// with each element's count remembered, in either order of definition and
/// use, without recursion. A `<use>` that leads back to itself is a loop,
/// which is refused; counting stops once past the limit.
pub fn expanded_elements(text: &str) -> Result<u64, PictureError> {
    use std::collections::HashMap;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: u32::try_from(MAX_SVG_ELEMENTS * 4).unwrap_or(u32::MAX),
        ..roxmltree::ParsingOptions::default()
    };
    let document =
        roxmltree::Document::parse_with_options(text, options).map_err(|error| match error {
            roxmltree::Error::NodesLimitReached => PictureError::TooComplex,
            other => PictureError::Failed(other.to_string()),
        })?;
    // The nesting the parser built, entities expanded: an internal entity
    // can hold nesting the raw text does not show.
    let mut depths: HashMap<roxmltree::NodeId, usize> = HashMap::new();
    for node in document.descendants().filter(roxmltree::Node::is_element) {
        let depth = node
            .parent()
            .and_then(|parent| depths.get(&parent.id()))
            .copied()
            .unwrap_or(0)
            + 1;
        if depth > MAX_SVG_DEPTH {
            return Err(PictureError::TooComplex);
        }
        depths.insert(node.id(), depth);
    }
    let by_id: HashMap<&str, roxmltree::NodeId> = document
        .descendants()
        .filter_map(|node| node.attribute("id").map(|id| (id, node.id())))
        .collect();
    let target = |node: roxmltree::Node| {
        (node.tag_name().name() == "use")
            .then(|| {
                node.attributes()
                    .find(|attribute| attribute.name() == "href")
                    .and_then(|attribute| by_id.get(attribute.value().trim_start_matches('#')))
                    .copied()
            })
            .flatten()
    };
    let depends = |id: roxmltree::NodeId| {
        let node = document.get_node(id).expect("a node of this document");
        node.children()
            .filter(roxmltree::Node::is_element)
            .map(|child| child.id())
            .chain(target(node))
            .collect::<Vec<_>>()
    };
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Open,
        Done(u64),
    }
    let mut states: HashMap<roxmltree::NodeId, State> = HashMap::new();
    let root = document.root_element().id();
    let mut stack = vec![(root, false)];
    while let Some((id, expanded)) = stack.pop() {
        if !expanded {
            match states.get(&id) {
                Some(State::Done(_)) => continue,
                // Reached again while its own count is still open: a loop.
                Some(State::Open) => return Err(PictureError::TooComplex),
                None => {}
            }
            states.insert(id, State::Open);
            stack.push((id, true));
            for dependency in depends(id) {
                match states.get(&dependency) {
                    Some(State::Done(_)) => {}
                    Some(State::Open) => return Err(PictureError::TooComplex),
                    None => stack.push((dependency, false)),
                }
            }
        } else {
            let mut count: u64 = 1;
            for dependency in depends(id) {
                if let Some(State::Done(size)) = states.get(&dependency) {
                    count = count.saturating_add(*size);
                }
            }
            if count > MAX_SVG_ELEMENTS {
                return Ok(count);
            }
            states.insert(id, State::Done(count));
        }
    }
    Ok(match states.get(&root) {
        Some(State::Done(count)) => *count,
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#
        )
    }

    #[test]
    fn uses_are_counted_in_either_order_and_a_loop_is_refused() {
        // Defined first, used after: the ordinary drawing.
        let defs_then_use =
            svg(r##"<defs><rect id="r" width="1" height="1"/></defs><use xlink:href="#r"/>"##);
        assert_eq!(expanded_elements(&defs_then_use), Ok(5));
        // Used before it is defined.
        let use_then_defs =
            svg(r##"<use href="#r"/><defs><rect id="r" width="1" height="1"/></defs>"##);
        assert_eq!(expanded_elements(&use_then_defs), Ok(5));
        // A group that uses itself, and two that use each other.
        let itself = svg(r##"<g id="a"><use href="#a"/></g>"##);
        assert_eq!(expanded_elements(&itself), Err(PictureError::TooComplex));
        let each_other = svg(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##);
        assert_eq!(
            expanded_elements(&each_other),
            Err(PictureError::TooComplex)
        );
        // One target used many times is counted every time.
        let many = svg(&format!(
            r#"<defs><rect id="r" width="1" height="1"/></defs>{}"#,
            r##"<use href="#r"/>"##.repeat(10)
        ));
        assert_eq!(expanded_elements(&many), Ok(1 + 2 + 20));
    }

    #[test]
    fn nesting_is_counted_from_the_text_without_parsing_it() {
        assert_eq!(nesting_depth(&svg("<g><g><rect/></g></g>")), 3);
        // A `>` inside a value, comments, CDATA and a doctype are not tags.
        assert_eq!(
            nesting_depth(&format!(
                "<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY a \"<g>\">]>{}",
                svg(r##"<!-- <g><g> --><g title="a>b"><![CDATA[<g>]]></g>"##)
            )),
            2
        );
        let deep = format!("{}{}", "<g>".repeat(10_000), "</g>".repeat(10_000));
        assert_eq!(nesting_depth(&deep), 10_000);
    }

    #[test]
    fn a_frame_is_accepted_only_whole_and_within_the_size_asked() {
        let image = RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 4]));
        let frame = encode_frame(&image, (30, 20));
        let back = decode_frame(&frame, 3).unwrap();
        assert_eq!(back.image, image);
        assert_eq!(back.source_size, Some((30, 20)));
        assert!(decode_frame(&frame, 2).is_none(), "wider than asked");
        assert!(
            decode_frame(&frame[..frame.len() - 1], 3).is_none(),
            "short"
        );
        let mut long = frame.clone();
        long.push(0);
        assert!(decode_frame(&long, 3).is_none(), "long");
        let mut wrong = frame.clone();
        wrong[0] = b'X';
        assert!(decode_frame(&wrong, 3).is_none(), "not a frame");
        let mut huge = frame;
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(
            decode_frame(&huge, u32::MAX).is_none(),
            "a size the length cannot hold"
        );
    }
}
