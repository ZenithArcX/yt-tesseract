//! Strict YouTube URL / video-id parsing.

use crate::error::{Result, TranscriptError};
use std::fmt;
use url::Url;

/// A validated 11-character YouTube video id (`[A-Za-z0-9_-]{11}`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(transparent)]
pub struct VideoId(String);

impl VideoId {
    pub fn new(s: &str) -> Result<Self> {
        if s.len() == 11
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            Ok(Self(s.to_owned()))
        } else {
            Err(TranscriptError::InvalidVideoId(format!(
                "'{}' (expected exactly 11 chars of [A-Za-z0-9_-])",
                s.chars().take(64).collect::<String>()
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.0)
    }
}

impl fmt::Display for VideoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

const YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtube-nocookie.com",
    "www.youtube-nocookie.com",
];

/// Parse a YouTube URL or a raw 11-character id into a [`VideoId`].
pub fn parse_video_input(input: &str) -> Result<VideoId> {
    let input = input.trim();
    if input.is_empty() {
        return Err(TranscriptError::InvalidUrl("empty input".into()));
    }
    if !input.contains('.') && !input.contains('/') && !input.contains(':') {
        return VideoId::new(input);
    }

    // Allow scheme-less input like "youtu.be/<id>".
    let url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    }
    .map_err(|e| TranscriptError::InvalidUrl(format!("{input}: {e}")))?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(TranscriptError::InvalidUrl(format!(
            "{input}: unsupported scheme '{}'",
            url.scheme()
        )));
    }
    let host = url
        .host_str()
        .ok_or_else(|| TranscriptError::InvalidUrl(format!("{input}: missing host")))?
        .to_ascii_lowercase();

    let mut segments = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()))
        .ok_or_else(|| TranscriptError::InvalidUrl(format!("{input}: no path")))?;

    if host == "youtu.be" || host == "www.youtu.be" {
        let id = segments
            .next()
            .ok_or_else(|| TranscriptError::InvalidUrl(format!("{input}: missing video id")))?;
        return VideoId::new(id);
    }

    if YOUTUBE_HOSTS.contains(&host.as_str()) {
        match segments.next() {
            Some("watch") => {
                let v = url
                    .query_pairs()
                    .find(|(k, _)| k == "v")
                    .map(|(_, v)| v.into_owned())
                    .ok_or_else(|| {
                        TranscriptError::InvalidUrl(format!("{input}: missing 'v' parameter"))
                    })?;
                return VideoId::new(&v);
            }
            Some("shorts") | Some("embed") | Some("live") | Some("v") => {
                let id = segments.next().ok_or_else(|| {
                    TranscriptError::InvalidUrl(format!("{input}: missing video id in path"))
                })?;
                return VideoId::new(id);
            }
            _ => {}
        }
    }

    Err(TranscriptError::InvalidUrl(format!(
        "{input}: not a recognised YouTube video URL"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dQw4w9WgXcQ";

    fn ok(s: &str) {
        assert_eq!(parse_video_input(s).unwrap().as_str(), ID, "input: {s}");
    }

    #[test]
    fn watch_variants() {
        ok("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        ok("https://youtube.com/watch?v=dQw4w9WgXcQ");
        ok("https://m.youtube.com/watch?v=dQw4w9WgXcQ");
        ok("https://music.youtube.com/watch?v=dQw4w9WgXcQ");
        ok("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s");
        ok("https://www.youtube.com/watch?list=PL1&v=dQw4w9WgXcQ&t=42s");
        ok("http://www.youtube.com/watch?v=dQw4w9WgXcQ");
    }

    #[test]
    fn short_forms() {
        ok("https://youtu.be/dQw4w9WgXcQ");
        ok("https://youtu.be/dQw4w9WgXcQ?t=10");
        ok("https://www.youtube.com/shorts/dQw4w9WgXcQ");
        ok("https://www.youtube.com/embed/dQw4w9WgXcQ");
        ok("https://www.youtube.com/live/dQw4w9WgXcQ?feature=share");
    }

    #[test]
    fn raw_and_schemeless() {
        ok("dQw4w9WgXcQ");
        ok("  dQw4w9WgXcQ \n");
        ok("youtu.be/dQw4w9WgXcQ");
        ok("www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(parse_video_input("-_-_-_-_-_-").unwrap().as_str(), "-_-_-_-_-_-");
    }

    #[test]
    fn malformed() {
        for bad in [
            "",
            "   ",
            "short",
            "dQw4w9WgXcQQ",
            "dQw4w9WgXc!",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=tooshort",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQextra",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/",
            "https://www.youtube.com/channel/UC1234567890",
            "ftp://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/",
        ] {
            assert!(parse_video_input(bad).is_err(), "should reject: {bad:?}");
        }
    }

    #[test]
    fn non_ascii_id_rejected() {
        // 11 chars but not ASCII (multi-byte): len() != 11 bytes or non-alnum.
        assert!(VideoId::new("dQw4w9WgXé").is_err());
        assert!(VideoId::new("ééééééééééé").is_err());
    }
}
