//! The preview pane: when it asks, what it shows, and when it stops.
//!
//! `files-preview` owns the generation, the limits, and the worker thread. This
//! is the part that belongs to a window: which entry is being previewed, which
//! answer is still wanted, what the pane draws while there is none, and where
//! and how large a picture is drawn ([`PreviewPanel::picture_view`], ticket
//! 331).
//!
//! **Nothing is generated on the render thread.** [`PreviewPanel::request_for`]
//! posts and returns; [`PreviewPanel::pump`] takes whatever finished. The
//! service cancels the previous request as part of accepting the new one, so
//! holding Down through a folder of photographs decodes the one the user stops
//! on rather than all of them.
//!
//! **A late answer is discarded, not drawn.** Every outcome carries the id it
//! was asked under, and anything that is not the current id is dropped. Without
//! that, a slow decode of the previous selection would replace the preview of
//! the current one.
//!
//! **Closing the pane cancels.** Space with the pane open cancels whatever is
//! in flight rather than leaving a decode running for a pane nobody is looking
//! at.
//!
//! **A file that does not answer is given up on.** After [`SLOW_AFTER`] the
//! pane says it is still reading; after [`GIVE_UP_AFTER`] it stops waiting and
//! says so, with the information.

use std::sync::Arc;
use std::time::{Duration, Instant};

use files_core::{Entry, EntryKind, Location};
use files_preview::{
    DegradeReason, ImagePreview, MetadataPreview, Preview, PreviewEngine, PreviewLimits,
    PreviewRequest, PreviewService, RequestId,
};

use crate::i18n::Copy;

/// After this long without an answer the pane says it is still reading.
pub const SLOW_AFTER: Duration = Duration::from_secs(5);
/// After this long the pane stops waiting and says the file did not answer.
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(20);

/// The smallest and largest edge a picture is decoded at, in device pixels.
pub const MIN_DECODE_EDGE: u32 = 256;
pub const MAX_DECODE_EDGE: u32 = 2048;
/// A picture is drawn no taller than this share of the pane's width.
pub const MAX_HEIGHT_PER_WIDTH: f32 = 4.0 / 3.0;
/// The box held for a picture whose shape is not known yet.
pub const WAITING_HEIGHT_PER_WIDTH: f32 = 3.0 / 4.0;

/// What the pane is showing right now.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum PreviewSlot {
    /// The pane is open and nothing is selected.
    #[default]
    Nothing,
    /// A request is out and no answer has come back.
    Waiting,
    Ready(Box<Preview>),
    /// The selected entry cannot be previewed at all — an application row,
    /// which has no file behind it by construction.
    NotPreviewable,
}

/// What stands in the picture's place at the top of the pane.
#[derive(Clone, Debug, PartialEq)]
pub enum PictureView<'a> {
    /// The selection is not a picture: nothing is drawn there.
    None,
    /// A box of the size the picture will take, with a line of text.
    Waiting {
        width: f32,
        height: f32,
        text: &'static str,
    },
    /// The picture, `width` × `height` logical pixels. `generation` changes
    /// whenever the picture does, so the window uploads it once.
    Picture {
        image: &'a ImagePreview,
        width: f32,
        height: f32,
        generation: u64,
    },
    /// A picture that cannot be shown, and why.
    Message(String),
}

/// The preview pane's state.
pub struct PreviewPanel {
    service: Arc<PreviewService>,
    /// Whether the pane is open. Space toggles it, and the preference is
    /// persisted with the other view settings.
    pub open: bool,
    pub limits: PreviewLimits,
    slot: PreviewSlot,
    /// The request whose answer is still wanted, and when it was asked.
    pending: Option<(RequestId, Instant)>,
    /// What the last request was for, so an unchanged selection does not
    /// restart a decode every frame.
    last_target: Option<String>,
    /// The last request itself, asked again when the pane's size calls for a
    /// sharper picture.
    last_request: Option<PreviewRequest>,
    /// Whether the selection is a picture, known from its name and type
    /// before anything is read.
    picture_expected: bool,
    /// Bumped every time an answer is taken.
    generation: u64,
    /// Whether the pending request has been out longer than [`SLOW_AFTER`],
    /// as of the last pump.
    slow: bool,
}

impl Default for PreviewPanel {
    /// A pane with no installed thumbnailers: what tests use.
    fn default() -> Self {
        Self::new(Arc::new(PreviewService::default()))
    }
}

impl PreviewPanel {
    pub fn new(service: Arc<PreviewService>) -> Self {
        Self {
            service,
            open: false,
            limits: PreviewLimits::default(),
            slot: PreviewSlot::Nothing,
            pending: None,
            last_target: None,
            last_request: None,
            picture_expected: false,
            generation: 0,
            slow: false,
        }
    }

    /// The window's pane: the installed thumbnailers decode HEIF, AVIF and
    /// camera RAW, read once from the data directories.
    pub fn from_env() -> Self {
        let programs = files_preview::thumbnails::load_thumbnailers(
            &files_platform::xdg::data_dirs_from_env(),
        );
        Self::new(Arc::new(PreviewService::new(Arc::new(
            PreviewEngine::with_programs(programs),
        ))))
    }

    pub fn slot(&self) -> &PreviewSlot {
        &self.slot
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self.slot, PreviewSlot::Waiting) || self.pending.is_some()
    }

    /// Space. Opening asks for the current selection; closing cancels.
    pub fn toggle(&mut self) -> bool {
        self.open = !self.open;
        if !self.open {
            self.stop();
        }
        self.open
    }

    /// Cancels whatever is in flight and forgets what was showing.
    pub fn stop(&mut self) {
        self.service.cancel_in_flight();
        self.pending = None;
        self.last_target = None;
        self.last_request = None;
        self.picture_expected = false;
        self.slot = PreviewSlot::Nothing;
    }

    /// Asks for a preview of whatever is focused.
    ///
    /// `None` clears the pane. An unchanged target is a no-op, which is what
    /// makes calling this every frame free.
    pub fn request_for(&mut self, entry: Option<&Entry>, location: &Location) {
        if !self.open {
            return;
        }
        let Some(entry) = entry else {
            if self.last_target.is_some() {
                self.stop();
            }
            return;
        };
        // The entry and the folder it is in: two folders each holding a
        // `notes.txt` are two different previews.
        let key = format!("{:?} in {:?}", entry.id(), location);
        if self.last_target.as_deref() == Some(key.as_str()) {
            return;
        }
        self.last_target = Some(key);

        let Some(request) = request_for(entry, location, self.limits) else {
            // An application row has no file. Saying so beats an empty pane
            // and beats a metadata card about a path that does not exist.
            self.pending = None;
            self.last_request = None;
            self.picture_expected = false;
            self.slot = PreviewSlot::NotPreviewable;
            return;
        };
        self.picture_expected = is_picture(&request);
        self.ask(request);
        self.slot = PreviewSlot::Waiting;
    }

    fn ask(&mut self, request: PreviewRequest) {
        self.last_request = Some(request.clone());
        self.slow = false;
        self.pending = Some((self.service.request(request), Instant::now()));
    }

    /// The pane's width in device pixels (its inner width times the display's
    /// scale). Sets the size pictures are decoded at, in steps of
    /// [`MIN_DECODE_EDGE`], and asks again for a picture already shown when
    /// the step went up, keeping the old one on screen until the sharper one
    /// arrives.
    pub fn set_device_width(&mut self, device_width: f32) {
        let edge = decode_edge(device_width);
        if edge == self.limits.thumbnail_edge {
            return;
        }
        let sharper = edge > self.limits.thumbnail_edge;
        self.limits.thumbnail_edge = edge;
        if let Some(request) = self.last_request.clone() {
            let request = request.with_limits(self.limits);
            let showing_picture = matches!(
                &self.slot,
                PreviewSlot::Ready(preview) if matches!(preview.as_ref(), Preview::Image(_))
            );
            if self.pending.is_some() || (showing_picture && sharper) {
                self.ask(request);
            } else {
                self.last_request = Some(request);
            }
        }
    }

    /// Takes whatever finished, and gives up on a file that has not answered
    /// within [`GIVE_UP_AFTER`]. Returns whether the pane changed.
    pub fn pump(&mut self) -> bool {
        self.pump_at(Instant::now())
    }

    pub fn pump_at(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for outcome in self.service.poll() {
            if self.pending.map(|(id, _)| id) != Some(outcome.id) {
                // An answer to a question that was withdrawn.
                continue;
            }
            self.pending = None;
            match outcome.preview {
                Some(preview) => {
                    self.slot = PreviewSlot::Ready(Box::new(preview));
                    self.generation += 1;
                }
                // Cancelled between the poll and the worker noticing. Leave the
                // pane waiting; the request that superseded it will answer.
                None => self.slot = PreviewSlot::Waiting,
            }
            changed = true;
        }
        if let Some((_, asked)) = self.pending {
            let waited = now.saturating_duration_since(asked);
            if waited >= GIVE_UP_AFTER {
                self.service.cancel_in_flight();
                self.pending = None;
                let mime = self
                    .last_request
                    .as_ref()
                    .and_then(|request| request.mime.clone());
                self.slot = PreviewSlot::Ready(Box::new(Preview::Metadata(MetadataPreview {
                    size_bytes: None,
                    mime: mime.map(|mime| mime.as_str().to_string()),
                    reason: DegradeReason::TimedOut {
                        seconds: GIVE_UP_AFTER.as_secs(),
                    },
                })));
                self.generation += 1;
                changed = true;
            } else if waited >= SLOW_AFTER && !self.slow {
                // The words change once; a redraw shows them.
                self.slow = true;
                changed = true;
            }
        }
        changed
    }

    fn is_slow(&self) -> bool {
        self.slow && self.pending.is_some()
    }

    /// The message the pane draws when it has no content, below the
    /// information. A picture's own waiting box is [`Self::picture_view`]'s.
    pub fn placeholder(&self, c: &'static Copy) -> Option<&'static str> {
        match &self.slot {
            PreviewSlot::Nothing => Some(c.preview_nothing_selected),
            PreviewSlot::Waiting if self.picture_expected => None,
            PreviewSlot::Waiting if self.is_slow() => Some(c.preview_slow),
            PreviewSlot::Waiting => Some(c.preview_loading),
            PreviewSlot::NotPreviewable => Some(c.preview_not_previewable),
            PreviewSlot::Ready(_) => None,
        }
    }

    /// What stands at the top of the pane for a picture, `inner_width`
    /// logical pixels wide.
    pub fn picture_view(&self, c: &'static Copy, inner_width: f32) -> PictureView<'_> {
        let inner_width = inner_width.max(1.0);
        let waiting = |text| PictureView::Waiting {
            width: inner_width,
            height: (inner_width * WAITING_HEIGHT_PER_WIDTH).round(),
            text,
        };
        match &self.slot {
            PreviewSlot::Waiting if self.picture_expected => waiting(if self.is_slow() {
                c.preview_slow
            } else {
                c.preview_loading
            }),
            PreviewSlot::Ready(preview) => match preview.as_ref() {
                Preview::Image(image) => {
                    let (width, height) =
                        picture_box(image, inner_width, inner_width * MAX_HEIGHT_PER_WIDTH);
                    PictureView::Picture {
                        image,
                        width,
                        height,
                        generation: self.generation,
                    }
                }
                Preview::Metadata(meta) if self.picture_expected => {
                    PictureView::Message(degrade_message(&meta.reason, c))
                }
                _ => PictureView::None,
            },
            _ => PictureView::None,
        }
    }
}

/// Whether a request is for a picture, by the one list (`files_preview::
/// picture`), before anything is read.
fn is_picture(request: &PreviewRequest) -> bool {
    if request.is_directory {
        return false;
    }
    let mime = request.mime.as_ref().map(|mime| mime.as_str());
    files_preview::picture::kind_of(&request.path, mime).is_some()
        || files_preview::picture::is_other_picture(&request.path, mime)
}

/// The edge a picture is decoded at for a pane `device_width` device pixels
/// wide: tall enough for the tallest box the pane draws, in steps of
/// [`MIN_DECODE_EDGE`], at most [`MAX_DECODE_EDGE`].
pub fn decode_edge(device_width: f32) -> u32 {
    let wanted = (device_width.max(0.0) * MAX_HEIGHT_PER_WIDTH).ceil() as u32;
    wanted
        .div_ceil(MIN_DECODE_EDGE)
        .saturating_mul(MIN_DECODE_EDGE)
        .clamp(MIN_DECODE_EDGE, MAX_DECODE_EDGE)
}

/// The size a picture is drawn at, in logical pixels: as wide as the pane,
/// no taller than `max_height`, its aspect kept, and never larger than its
/// own size (one of its pixels to one logical pixel) unless it is a drawing
/// with no size worth keeping.
pub fn picture_box(image: &ImagePreview, max_width: f32, max_height: f32) -> (f32, f32) {
    let pixels = (image.width.max(1) as f32, image.height.max(1) as f32);
    let natural = if image.scalable {
        (f32::INFINITY, f32::INFINITY)
    } else {
        image
            .source_size
            .map_or(pixels, |(w, h)| (w.max(1) as f32, h.max(1) as f32))
    };
    let aspect = pixels.0 / pixels.1;
    let mut width = max_width.min(natural.0);
    let mut height = width / aspect;
    if height > max_height.min(natural.1) {
        height = max_height.min(natural.1);
        width = height * aspect;
    }
    (width.round().max(1.0), height.round().max(1.0))
}

/// Builds the request for one entry, or `None` when there is no file to read.
///
/// `Entry::as_local_path` answers `None` for an application row and for a
/// trashed item, which is why both reach the pane as "nothing to preview"
/// rather than as a request for a path that is not the entry. Previewing a
/// trashed item needs its stored path, which `files-core` deliberately does not
/// expose as the entry's path; that is a follow-up, not an oversight here.
pub fn request_for(
    entry: &Entry,
    _location: &Location,
    limits: PreviewLimits,
) -> Option<PreviewRequest> {
    let path = entry.as_local_path()?;
    let request = if entry.kind == EntryKind::Directory {
        PreviewRequest::directory(path.as_path().to_path_buf())
    } else {
        PreviewRequest::file(path.as_path().to_path_buf())
    };
    Some(request.with_mime(entry.mime.clone()).with_limits(limits))
}

/// The reason line for a degraded preview, in the user's language.
pub fn degrade_message(reason: &files_preview::DegradeReason, c: &'static Copy) -> String {
    use files_preview::DegradeReason as R;
    match reason {
        R::NoProvider => c.preview_no_provider.to_string(),
        R::TooLarge { limit, .. } => c
            .preview_too_large
            .replace("{limit}", &crate::format::bytes(*limit)),
        R::TooManyPixels { limit, actual } => c
            .preview_too_many_pixels
            .replace("{actual}", &megapixels(*actual))
            .replace("{limit}", &megapixels(*limit)),
        R::Binary => c.preview_binary.to_string(),
        R::DecodeFailed(_) => c.preview_decode_failed.to_string(),
        R::ParserFaulted => c.preview_parser_faulted.to_string(),
        R::Unreadable(_) => c.preview_unreadable.to_string(),
        R::UnsupportedPicture => c.preview_unsupported_picture.to_string(),
        R::NeedsMoreMemory { limit } => c
            .preview_needs_more_memory
            .replace("{limit}", &crate::format::bytes(*limit)),
        R::TooLargeUnpacked { limit } => c
            .preview_too_large_unpacked
            .replace("{limit}", &crate::format::bytes(*limit)),
        R::TooComplex => c.preview_too_complex.to_string(),
        R::NoSandbox(_) => c.preview_no_sandbox.to_string(),
        R::Stopped(_) => c.preview_stopped.to_string(),
        R::TimedOut { seconds } => c
            .preview_timed_out
            .replace("{seconds}", &seconds.to_string()),
    }
}

/// RGBA pixels as the BGRA a GPUI `RenderImage` holds: the one swizzle
/// the pane and the large preview window share.
pub fn bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for pixel in out.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    out
}

/// A count of pixels in millions, to one decimal place where it matters.
fn megapixels(pixels: u64) -> String {
    let millions = pixels as f64 / 1_000_000.0;
    if millions >= 10.0 || millions.fract() < 0.05 {
        format!("{millions:.0}")
    } else {
        format!("{millions:.1}")
    }
}

/// The picture's dimensions line: its format and its own size when that is
/// known, its format alone when only a thumbnailer's copy was read.
pub fn dimensions_line(image: &ImagePreview, c: &'static Copy) -> String {
    match image.source_size {
        Some((width, height)) => format!(
            "{} · {} {} × {}",
            image.format, c.preview_dimensions, width, height
        ),
        None => image.format.to_string(),
    }
}
