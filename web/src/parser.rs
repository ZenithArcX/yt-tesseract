//! Universal link normalizer: any YouTube link (or raw id) -> validated [`VideoId`].
//! Hand-rolled (no `url` crate) to keep the WASM bundle small.

use std::fmt;

/// Exactly 11 chars of `[A-Za-z0-9_-]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoId(String);

impl VideoId {
    pub fn new(s: &str) -> Result<Self, ParseError> {
        if s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            Ok(Self(s.to_owned()))
        } else {
            Err(ParseError(format!(
                "'{}' is not a valid video id (need exactly 11 chars of A-Z a-z 0-9 _ -)",
                s.chars().take(40).collect::<String>()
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

const HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtube-nocookie.com",
    "www.youtube-nocookie.com",
];
const SHORT_HOSTS: &[&str] = &["youtu.be", "www.youtu.be"];
const ID_ROUTES: &[&str] = &["shorts", "live", "embed", "v", "e"];

fn err<T>(m: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(m.into()))
}

/// Single entry point for every input path (box, paste, batch list).
pub fn normalize_to_video_id(raw: &str) -> Result<VideoId, ParseError> {
    let cleaned = clean(raw);
    if cleaned.is_empty() {
        return err("empty input");
    }
    if !cleaned.contains(['.', '/', ':', '?']) {
        return VideoId::new(&cleaned);
    }

    // scheme (optional)
    let rest = if let Some((scheme, rest)) = cleaned.split_once("://") {
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return err(format!("unsupported scheme '{scheme}'"));
        }
        rest
    } else {
        cleaned.strip_prefix("//").unwrap_or(&cleaned)
    };

    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(auth_end);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or("").to_ascii_lowercase();

    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let mut segs = path.split('/').filter(|s| !s.is_empty());

    if SHORT_HOSTS.contains(&host.as_str()) {
        return match segs.next() {
            Some(id) => VideoId::new(id),
            None => err("missing video id after youtu.be/"),
        };
    }
    if HOSTS.contains(&host.as_str()) {
        match segs.next() {
            Some("watch") => {
                let v = query
                    .split('&')
                    .filter_map(|kv| kv.split_once('='))
                    .find(|(k, _)| *k == "v")
                    .map(|(_, v)| v);
                return match v {
                    Some(v) => VideoId::new(v),
                    None => err("watch link has no 'v' parameter"),
                };
            }
            Some(route) if ID_ROUTES.contains(&route) => {
                return match segs.next() {
                    Some(id) => VideoId::new(id),
                    None => err(format!("missing video id after /{route}/")),
                };
            }
            _ => {}
        }
    }
    err("not a recognised YouTube video link")
}

/// Undo shell escapes, trim whitespace / quotes / angle brackets.
fn clean(raw: &str) -> String {
    const WRAP: &[char] = &['"', '\'', '<', '>', '`', '“', '”', '‘', '’'];
    let mut s = raw.trim();
    loop {
        let t = s.trim_matches(|c: char| c.is_whitespace() || WRAP.contains(&c));
        if t.len() == s.len() {
            break;
        }
        s = t;
    }
    s.replace("\\?", "?")
        .replace("\\=", "=")
        .replace("\\&", "&")
        .replace("\\#", "#")
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "dQw4w9WgXcQ";

    fn ok(s: &str) {
        assert_eq!(normalize_to_video_id(s).unwrap().as_str(), ID, "input: {s}");
    }

    #[test]
    fn watch_variants() {
        for h in ["www.youtube.com", "youtube.com", "m.youtube.com", "music.youtube.com", "www.youtube-nocookie.com", "youtube-nocookie.com"] {
            ok(&format!("https://{h}/watch?v={ID}"));
        }
        ok(&format!("https://www.youtube.com/watch?v={ID}&t=42s&si=abc&pp=xyz&list=PL1"));
        ok(&format!("https://www.youtube.com/watch?list=PL1&feature=x&v={ID}"));
        ok(&format!("http://www.youtube.com/watch?v={ID}#t=10"));
        ok(&format!("https://WWW.YouTube.com:443/watch?v={ID}"));
    }

    #[test]
    fn id_routes() {
        for r in ["shorts", "live", "embed", "v", "e"] {
            ok(&format!("https://www.youtube.com/{r}/{ID}"));
            ok(&format!("https://youtube.com/{r}/{ID}?feature=share&si=1"));
        }
        ok(&format!("https://www.youtube.com/shorts/{ID}/"));
    }

    #[test]
    fn short_links() {
        ok(&format!("https://youtu.be/{ID}"));
        ok(&format!("https://www.youtu.be/{ID}?t=5&si=zzz"));
        ok(&format!("youtu.be/{ID}"));
    }

    #[test]
    fn schemeless_and_raw() {
        ok(&format!("www.youtube.com/watch?v={ID}"));
        ok(&format!("youtube.com/watch?v={ID}"));
        ok(&format!("//www.youtube.com/watch?v={ID}"));
        ok(ID);
        ok(&format!("  {ID}\n"));
        assert_eq!(normalize_to_video_id("-_-_-_-_-_-").unwrap().as_str(), "-_-_-_-_-_-");
    }

    #[test]
    fn shell_escapes_quotes_brackets() {
        ok(&format!("https://www.youtube.com/watch\\?v\\={ID}"));
        ok(&format!("https://www.youtube.com/watch\\?v\\={ID}\\&t\\=3"));
        ok(&format!("'https://youtu.be/{ID}'"));
        ok(&format!("\"https://youtu.be/{ID}\""));
        ok(&format!("<https://www.youtube.com/watch?v={ID}>"));
        ok(&format!("  <'{ID}'>  "));
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "", "   ", "short", "dQw4w9WgXcQQ", "dQw4w9WgXc!", "é1234567890",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=tooshort",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQextra",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com.evil.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/",
            "https://www.youtube.com/channel/UC1234567890",
            "https://youtu.be/",
            "ftp://youtu.be/dQw4w9WgXcQ",
        ] {
            assert!(normalize_to_video_id(bad).is_err(), "should reject {bad:?}");
        }
    }
}
