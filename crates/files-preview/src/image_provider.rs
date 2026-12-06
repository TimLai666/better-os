//! Pictures, decoded inside a budget, at the size the pane draws them.
//!
//! An image decoder is the most exposed parser a file manager runs: it is fed
//! whatever was on the USB stick, and a malformed header is the classic way to
//! ask a program to allocate four gigabytes. The bounds are applied in order:
//!
//! 1. The engine has already refused anything over `max_source_bytes`, so the
//!    decoder never sees a file bigger than the policy allows.
//! 2. Dimensions are read from the header first, so an oversized image is
//!    refused without a single pixel being allocated.
//! 3. [`image::Limits`] is handed to the decoder before it decodes, so the
//!    allocation is checked against `max_decode_bytes` by the decoder itself.
//!    This is a refusal, not a crash.
//!
//! What is a picture, and how each kind is decoded, is
//! [`crate::picture`]'s: the pane, the large preview window and the
//! thumbnails share that one list (ticket 331).

use crate::picture::{self, PictureError};
use crate::thumbnails::Thumbnailer;
use crate::{
    CancelToken, DegradeReason, ImagePreview, Preview, PreviewError, PreviewProvider,
    PreviewRequest,
};

/// The picture provider. `programs` are the installed thumbnailers, which
/// decode the kinds this build does not link (HEIF, AVIF, camera RAW).
#[derive(Clone, Debug, Default)]
pub struct ImageProvider {
    programs: Vec<Thumbnailer>,
}

impl ImageProvider {
    pub fn new(programs: Vec<Thumbnailer>) -> Self {
        Self { programs }
    }
}

impl PreviewProvider for ImageProvider {
    fn id(&self) -> &'static str {
        "image"
    }

    fn handles(&self, request: &PreviewRequest) -> bool {
        if request.is_directory {
            return false;
        }
        let mime = request.mime.as_ref().map(|mime| mime.as_str());
        picture::kind_of(&request.path, mime).is_some()
            || picture::is_other_picture(&request.path, mime)
    }

    fn generate(
        &self,
        request: &PreviewRequest,
        cancel: &CancelToken,
    ) -> Result<Preview, PreviewError> {
        cancel.check()?;
        let mime = request.mime.as_ref().map(|mime| mime.as_str());
        let Some(kind) = picture::kind_of(&request.path, mime) else {
            return Err(PreviewError::Degraded(DegradeReason::UnsupportedPicture));
        };
        let decoded = picture::decode(
            &request.path,
            kind,
            request.limits.thumbnail_edge,
            &request.limits,
            &self.programs,
            cancel,
        )
        .map_err(|error| match error {
            PictureError::Cancelled => PreviewError::Cancelled,
            PictureError::TooLarge { limit, actual } => {
                PreviewError::Degraded(DegradeReason::TooLarge { limit, actual })
            }
            PictureError::TooManyPixels { limit, actual } => {
                PreviewError::Degraded(DegradeReason::TooManyPixels { limit, actual })
            }
            PictureError::Failed(message) => {
                PreviewError::Degraded(DegradeReason::DecodeFailed(message))
            }
            PictureError::Unreadable(message) => {
                PreviewError::Degraded(DegradeReason::Unreadable(message))
            }
            PictureError::Unavailable => PreviewError::Degraded(DegradeReason::UnsupportedPicture),
        })?;
        cancel.check()?;
        Ok(Preview::Image(ImagePreview {
            width: decoded.image.width(),
            height: decoded.image.height(),
            source_size: decoded.source_size,
            format: decoded.format,
            scalable: decoded.scalable,
            rgba: decoded.image.into_raw(),
        }))
    }
}
