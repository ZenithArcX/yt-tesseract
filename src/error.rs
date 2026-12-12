//! Unified error type for the crate.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TranscriptError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),

    #[error("invalid video id: {0}")]
    InvalidVideoId(String),

    #[error("HTTP failure for {url}: status {status:?} ({detail})")]
    HttpFailure {
        url: String,
        status: Option<u16>,
        detail: String,
    },

    #[error("rate limited (HTTP 429) after {attempts} attempts for {url}")]
    RateLimited { url: String, attempts: u32 },

    #[error("captions are disabled or unavailable for video {0}")]
    CaptionsDisabled(String),

    #[error("no caption track matches language '{requested}'; available: [{}]", available.join(", "))]
    NoMatchingLanguage {
        requested: String,
        available: Vec<String>,
    },

    #[error("failed to parse payload: {0}")]
    PayloadParseError(String),

    #[error("I/O error: {0}")]
    IoError(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, TranscriptError>;
