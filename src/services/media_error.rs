//! Why a picture or video wasn't added to Media.

use std::fmt;

/// Why a picture or video was refused. Details go to the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaError {
    NotAnImage,
    ImageTooLarge,
    TooManyPixels,
    AnimationTooLarge,
    UnreadableImage,
    Encode,
    Crashed,
    NotAVideo,
    VideoTooLarge,
    UnreadableVideo,
    Interrupted,
    CreateFolder,
    Save,
    Library,
}

impl MediaError {
    /// The sentence people see (English; translate it before showing it).
    pub fn message(self) -> &'static str {
        match self {
            Self::NotAnImage => "not a supported image (JPEG, PNG, GIF or WebP)",
            Self::ImageTooLarge => "larger than 20 MB: save it smaller and upload it again",
            Self::TooManyPixels => {
                "more than 12,000 pixels wide or tall: make it smaller and upload it again"
            }
            Self::AnimationTooLarge => {
                "an animation larger than 5 MB makes pages slow to load: make it shorter or smaller, or post it as a video on YouTube or Vimeo"
            }
            Self::UnreadableImage => "could not read image",
            Self::Encode => "could not encode image",
            Self::Crashed => "couldn't process this image",
            Self::NotAVideo => "not a supported video: save it as MP4 or WebM",
            Self::VideoTooLarge => {
                "a video larger than 100 MB: make it shorter, or post it on YouTube or Vimeo"
            }
            Self::UnreadableVideo => "could not read video",
            Self::Interrupted => "the upload didn't finish: please try again",
            Self::CreateFolder => "could not create upload folder",
            Self::Save => "could not save file",
            Self::Library => "could not save to the media library",
        }
    }
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for MediaError {}
