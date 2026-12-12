//! Core domain types shared by the fetcher and formatter.

use crate::parser::VideoId;
use serde::Serialize;

/// One caption cue. Times are integer milliseconds to avoid float drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
}

impl Segment {
    pub fn end_ms(&self) -> u64 {
        self.start_ms.saturating_add(self.duration_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VideoMeta {
    pub video_id: VideoId,
    pub title: String,
    pub author: String,
    pub length_seconds: Option<u64>,
    pub language: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Transcript {
    #[serde(flatten)]
    pub meta: VideoMeta,
    pub segments: Vec<Segment>,
}
