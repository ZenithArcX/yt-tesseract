//! Output formatting (txt / srt / md / json) and safe file naming.

use crate::model::{Segment, Transcript};
use clap::ValueEnum;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Txt,
    Srt,
    Md,
    Json,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Txt => "txt",
            Format::Srt => "srt",
            Format::Md => "md",
            Format::Json => "json",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FormatOptions {
    pub merge_paragraphs: bool,
}

pub fn render(t: &Transcript, format: Format, opts: FormatOptions) -> String {
    match format {
        Format::Txt => to_txt(&t.segments, opts.merge_paragraphs),
        Format::Srt => to_srt(&t.segments),
        Format::Md => to_md(t),
        Format::Json => serde_json::to_string_pretty(t).unwrap_or_else(|_| "{}".into()),
    }
}

/// `HH:MM:SS,mmm`
pub fn srt_timestamp(ms: u64) -> String {
    let (h, m, s, milli) = split_ms(ms);
    format!("{h:02}:{m:02}:{s:02},{milli:03}")
}

fn split_ms(ms: u64) -> (u64, u64, u64, u64) {
    let total_s = ms / 1000;
    (total_s / 3600, (total_s / 60) % 60, total_s % 60, ms % 1000)
}

/// `MM:SS`, or `H:MM:SS` once past an hour.
pub fn short_timestamp(ms: u64) -> String {
    let (h, m, s, _) = split_ms(ms);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn to_srt(segments: &[Segment]) -> String {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        let _ = write!(
            out,
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            srt_timestamp(seg.start_ms),
            srt_timestamp(seg.end_ms()),
            seg.text
        );
    }
    out
}

const PARAGRAPH_MIN_CHARS: usize = 200;

fn ends_sentence(s: &str) -> bool {
    let s = s.trim_end_matches(['"', '\'', ')', ']', '”', '’']);
    s.ends_with(['.', '!', '?', '…', '。', '！', '？'])
}

pub fn to_txt(segments: &[Segment], merge: bool) -> String {
    let mut out = String::new();
    if !merge {
        for seg in segments {
            out.push_str(&seg.text);
            out.push('\n');
        }
        return out;
    }
    let mut cur = String::new();
    for seg in segments {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&seg.text);
        if cur.chars().count() >= PARAGRAPH_MIN_CHARS && ends_sentence(&cur) {
            out.push_str(&cur);
            out.push_str("\n\n");
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push_str(&cur);
        out.push('\n');
    }
    out
}

pub fn to_md(t: &Transcript) -> String {
    let m = &t.meta;
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", m.title);
    let _ = writeln!(out, "- **Title:** {}", m.title);
    let _ = writeln!(out, "- **Channel:** {}", m.author);
    let _ = writeln!(out, "- **Video ID:** {}", m.video_id);
    let _ = writeln!(out, "- **URL:** {}", m.url);
    let _ = writeln!(out, "- **Language:** {}\n", m.language);
    for seg in &t.segments {
        let _ = writeln!(out, "- [{}] {}", short_timestamp(seg.start_ms), seg.text);
    }
    out
}

/// Cross-platform safe file name: `<sanitized title> [<id>].<ext>`.
pub fn safe_filename(title: &str, video_id: &str, ext: &str) -> String {
    format!("{} [{}].{}", sanitize_title(title), video_id, ext)
}

pub fn sanitize_title(title: &str) -> String {
    const MAX_CHARS: usize = 80;
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated = match collapsed.char_indices().nth(MAX_CHARS) {
        Some((idx, _)) => &collapsed[..idx],
        None => &collapsed[..],
    };
    let trimmed = truncated.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        "untitled".into()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VideoMeta;
    use crate::parser::VideoId;

    fn seg(start: u64, dur: u64, text: &str) -> Segment {
        Segment { start_ms: start, duration_ms: dur, text: text.into() }
    }

    fn transcript(segments: Vec<Segment>) -> Transcript {
        Transcript {
            meta: VideoMeta {
                video_id: VideoId::new("dQw4w9WgXcQ").unwrap(),
                title: "My Title".into(),
                author: "Chan".into(),
                length_seconds: Some(60),
                language: "en".into(),
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            },
            segments,
        }
    }

    #[test]
    fn srt_timestamps() {
        assert_eq!(srt_timestamp(0), "00:00:00,000");
        assert_eq!(srt_timestamp(1_000), "00:00:01,000");
        assert_eq!(srt_timestamp(4_500), "00:00:04,500");
        assert_eq!(srt_timestamp(3_661_007), "01:01:01,007");
        assert_eq!(srt_timestamp(359_999_999), "99:59:59,999");
    }

    #[test]
    fn srt_output() {
        let out = to_srt(&[seg(1000, 3500, "Hello"), seg(5000, 1, "World")]);
        assert_eq!(
            out,
            "1\n00:00:01,000 --> 00:00:04,500\nHello\n\n2\n00:00:05,000 --> 00:00:05,001\nWorld\n\n"
        );
    }

    #[test]
    fn short_ts() {
        assert_eq!(short_timestamp(65_000), "01:05");
        assert_eq!(short_timestamp(3_725_000), "1:02:05");
    }

    #[test]
    fn txt_plain_and_merged() {
        let segs = [seg(0, 1, "Hello there."), seg(1, 1, "How are"), seg(2, 1, "you?")];
        assert_eq!(to_txt(&segs, false), "Hello there.\nHow are\nyou?\n");
        // Short text: merged into a single paragraph.
        assert_eq!(to_txt(&segs, true), "Hello there. How are you?\n");
    }

    #[test]
    fn paragraph_split_only_at_sentence_boundary() {
        let long = "word ".repeat(30); // 150 chars
        let segs = [
            seg(0, 1, &format!("{long}mid")),     // >=200? no (~153)
            seg(1, 1, &format!("{long}end.")),    // crosses 200, ends sentence
            seg(2, 1, "Next paragraph here."),
        ];
        let out = to_txt(&segs, true);
        let paras: Vec<&str> = out.trim_end().split("\n\n").collect();
        assert_eq!(paras.len(), 2);
        assert!(paras[0].ends_with("end."));
        assert_eq!(paras[1], "Next paragraph here.");
    }

    #[test]
    fn markdown_has_metadata_and_bullets() {
        let md = to_md(&transcript(vec![seg(65_000, 1000, "Hi")]));
        assert!(md.contains("**Channel:** Chan"));
        assert!(md.contains("**Video ID:** dQw4w9WgXcQ"));
        assert!(md.contains("**Language:** en"));
        assert!(md.contains("- [01:05] Hi"));
    }

    #[test]
    fn json_shape() {
        let s = render(&transcript(vec![seg(1, 2, "x")]), Format::Json, FormatOptions::default());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["video_id"], "dQw4w9WgXcQ");
        assert_eq!(v["segments"][0]["start_ms"], 1);
        assert_eq!(v["segments"][0]["text"], "x");
    }

    #[test]
    fn sanitize_unsafe_chars() {
        assert_eq!(sanitize_title("a/b\\c:d*e?f\"g<h>i|j"), "a b c d e f g h i j");
        assert_eq!(sanitize_title("  tab\t\nnew\u{0007}line  "), "tab new line");
        assert_eq!(sanitize_title("///"), "untitled");
        assert_eq!(sanitize_title("name..."), "name");
    }

    #[test]
    fn sanitize_truncates_on_char_boundary() {
        let t = "é".repeat(200);
        let s = sanitize_title(&t);
        assert_eq!(s.chars().count(), 80);
        let emoji = "😀".repeat(100);
        assert_eq!(sanitize_title(&emoji).chars().count(), 80);
    }

    #[test]
    fn filename_suffix() {
        assert_eq!(
            safe_filename("Hi: there", "dQw4w9WgXcQ", "srt"),
            "Hi there [dQw4w9WgXcQ].srt"
        );
    }
}
