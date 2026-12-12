//! `md` / `txt` rendering (timestamps optional) and safe file naming.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub title: String,
    pub author: String,
    pub video_id: String,
    pub url: String,
    pub language: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    Md,
    Txt,
}

impl Format {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "md" | "" => Ok(Format::Md),
            "txt" => Ok(Format::Txt),
            other => Err(format!("unsupported format '{other}' (use md or txt)")),
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Format::Md => "md",
            Format::Txt => "txt",
        }
    }
}

/// `[MM:SS]` (or `[H:MM:SS]` past an hour).
pub fn timestamp(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, sec) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("[{h}:{m:02}:{sec:02}]")
    } else {
        format!("[{m:02}:{sec:02}]")
    }
}

const PARAGRAPH_MIN_CHARS: usize = 200;

fn ends_sentence(s: &str) -> bool {
    s.trim_end_matches(['"', '\'', ')', ']', '”', '’'])
        .ends_with(['.', '!', '?', '…', '。', '！', '？'])
}

/// Join segments into prose paragraphs, breaking at sentence boundaries.
pub fn paragraphs(segments: &[Segment]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for seg in segments {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&seg.text);
        if cur.chars().count() >= PARAGRAPH_MIN_CHARS && ends_sentence(&cur) {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn render(meta: &Meta, segments: &[Segment], format: Format, timestamps: bool) -> String {
    let mut out = String::new();
    match format {
        Format::Md => {
            let _ = writeln!(out, "# {}\n", meta.title);
            for (label, value) in [
                ("Channel", &meta.author),
                ("Video ID", &meta.video_id),
                ("URL", &meta.url),
                ("Language", &meta.language),
            ] {
                if !value.is_empty() {
                    let _ = writeln!(out, "- **{label}:** {value}");
                }
            }
            out.push('\n');
            if timestamps {
                for s in segments {
                    let _ = writeln!(out, "- {} {}", timestamp(s.start_ms), s.text);
                }
            } else {
                for p in paragraphs(segments) {
                    let _ = write!(out, "{p}\n\n");
                }
            }
        }
        Format::Txt => {
            if timestamps {
                for s in segments {
                    let _ = writeln!(out, "{} {}", timestamp(s.start_ms), s.text);
                }
            } else {
                out = paragraphs(segments).join("\n\n");
                out.push('\n');
            }
        }
    }
    out
}

pub fn sanitize_title(title: &str) -> String {
    const MAX_CHARS: usize = 80;
    let cleaned: String = title
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = match collapsed.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => &collapsed[..i],
        None => &collapsed[..],
    };
    let t = cut.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if t.is_empty() { "untitled".into() } else { t.to_owned() }
}

/// `<sanitized_title> [<video_id>].<ext>`
pub fn filename(title: &str, video_id: &str, format: Format) -> String {
    format!("{} [{}].{}", sanitize_title(title), video_id, format.extension())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: u64, text: &str) -> Segment {
        Segment { start_ms: start, duration_ms: 1000, text: text.into() }
    }
    fn meta() -> Meta {
        Meta {
            title: "My Talk".into(),
            author: "Chan".into(),
            video_id: "dQw4w9WgXcQ".into(),
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            language: "en".into(),
        }
    }
    fn segs() -> Vec<Segment> {
        vec![seg(0, "Hello there."), seg(65_000, "How are you?"), seg(3_725_000, "Bye.")]
    }

    #[test]
    fn default_format_is_md() {
        assert_eq!(Format::default(), Format::Md);
        assert_eq!(Format::parse("").unwrap(), Format::Md);
        assert!(Format::parse("srt").is_err());
    }

    #[test]
    fn md_without_timestamps_is_prose() {
        let out = render(&meta(), &segs(), Format::Md, false);
        assert!(out.starts_with("# My Talk\n\n- **Channel:** Chan\n"));
        assert!(out.contains("**Video ID:** dQw4w9WgXcQ"));
        assert!(out.contains("Hello there. How are you? Bye."));
        assert!(!out.contains('['), "no timestamp brackets: {out}");
        assert!(!out.contains("\n- [") );
    }

    #[test]
    fn md_with_timestamps_has_bullets() {
        let out = render(&meta(), &segs(), Format::Md, true);
        assert!(out.contains("- [00:00] Hello there.\n"));
        assert!(out.contains("- [01:05] How are you?\n"));
        assert!(out.contains("- [1:02:05] Bye.\n"));
    }

    #[test]
    fn txt_variants() {
        assert_eq!(render(&meta(), &segs(), Format::Txt, false), "Hello there. How are you? Bye.\n");
        assert_eq!(
            render(&meta(), &segs(), Format::Txt, true),
            "[00:00] Hello there.\n[01:05] How are you?\n[1:02:05] Bye.\n"
        );
    }

    #[test]
    fn paragraph_break_at_sentence_boundary() {
        let long = "word ".repeat(40);
        let s = vec![seg(0, &format!("{long}end.")), seg(1, "Next.")];
        let p = paragraphs(&s);
        assert_eq!(p.len(), 2);
        assert_eq!(p[1], "Next.");
    }

    #[test]
    fn filenames() {
        assert_eq!(filename("A/B: C*?", "dQw4w9WgXcQ", Format::Md), "A B C [dQw4w9WgXcQ].md");
        assert_eq!(filename("///", "dQw4w9WgXcQ", Format::Txt), "untitled [dQw4w9WgXcQ].txt");
        assert_eq!(sanitize_title(&"é".repeat(200)).chars().count(), 80);
        assert_eq!(sanitize_title("  tab\t\nx\u{7}y.. "), "tab x y");
    }
}
