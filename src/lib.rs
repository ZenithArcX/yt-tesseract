//! yt-transcript: lightweight YouTube transcript extraction.
pub mod error;
pub mod fetcher;
pub mod formatter;
pub mod model;
pub mod parser;
#[cfg(feature = "server")]
pub mod server;
