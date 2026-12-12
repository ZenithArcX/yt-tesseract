//! Caption payload parsing: timedtext XML, JSON3, and player-response JSON.

use crate::formatter::Segment;
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

fn clean_text(raw: &str) -> String {
    html_escape::decode_html_entities(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// "12.345" -> 12345 without floats.
fn seconds_to_ms(s: &str) -> Option<u64> {
    let (int, frac) = s.trim().split_once('.').unwrap_or((s.trim(), ""));
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut f: String = frac.chars().take(3).collect();
    while f.len() < 3 {
        f.push('0');
    }
    int.parse::<u64>().ok()?.checked_mul(1000)?.checked_add(f.parse().ok()?)
}

/// Classic `<text start dur>` (seconds) and srv3 `<p t d>` (ms).
pub fn parse_xml(xml: &str) -> Result<Vec<Segment>, String> {
    let perr = |m: String| format!("caption XML: {m}");
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut cur: Option<(u64, u64, String)> = None;
    let mut saw_element = false;
    loop {
        match reader.read_event().map_err(|e| perr(e.to_string()))? {
            Event::Start(e) | Event::Empty(e) => {
                saw_element = true;
                let is_text = e.name().as_ref() == b"text";
                let is_p = e.name().as_ref() == b"p";
                if is_text || is_p {
                    let (mut start, mut dur) = (None, 0);
                    for a in e.attributes().flatten() {
                        let v = a.unescape_value().map_err(|e| perr(e.to_string()))?;
                        match (a.key.as_ref(), is_text) {
                            (b"start", true) => start = seconds_to_ms(&v),
                            (b"dur", true) => dur = seconds_to_ms(&v).unwrap_or(0),
                            (b"t", false) => start = v.parse().ok(),
                            (b"d", false) => dur = v.parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    let start = start.ok_or_else(|| perr("cue without a valid start time".into()))?;
                    cur = Some((start, dur, String::new()));
                }
            }
            Event::Text(t) => {
                if let Some((_, _, buf)) = cur.as_mut() {
                    match t.unescape() {
                        Ok(s) => buf.push_str(&s),
                        Err(_) => buf.push_str(&String::from_utf8_lossy(t.as_ref())),
                    }
                }
            }
            Event::CData(c) => {
                if let Some((_, _, buf)) = cur.as_mut() {
                    buf.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Event::End(e) if matches!(e.name().as_ref(), b"text" | b"p") => {
                if let Some((start_ms, duration_ms, raw)) = cur.take() {
                    let text = clean_text(&raw);
                    if !text.is_empty() {
                        out.push(Segment { start_ms, duration_ms, text });
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_element {
        return Err(perr("no XML elements found".into()));
    }
    Ok(out)
}

#[derive(Deserialize)]
struct Json3 {
    #[serde(default)]
    events: Vec<Json3Event>,
}
#[derive(Deserialize)]
struct Json3Event {
    #[serde(rename = "tStartMs", default)]
    t_start_ms: u64,
    #[serde(rename = "dDurationMs", default)]
    d_duration_ms: u64,
    #[serde(default)]
    segs: Vec<Json3Seg>,
}
#[derive(Deserialize)]
struct Json3Seg {
    #[serde(default)]
    utf8: String,
}

pub fn parse_json3(json: &str) -> Result<Vec<Segment>, String> {
    let doc: Json3 = serde_json::from_str(json).map_err(|e| format!("caption JSON3: {e}"))?;
    Ok(doc
        .events
        .into_iter()
        .filter_map(|ev| {
            let raw: String = ev.segs.iter().map(|s| s.utf8.as_str()).collect();
            let text = clean_text(&raw);
            (!text.is_empty()).then_some(Segment {
                start_ms: ev.t_start_ms,
                duration_ms: ev.d_duration_ms,
                text,
            })
        })
        .collect())
}

/// Auto-detect XML vs JSON3 and parse; errors if nothing usable is found.
pub fn parse_captions(raw: &str) -> Result<Vec<Segment>, String> {
    let t = raw.trim_start_matches('\u{feff}').trim();
    let segs = match t.chars().next() {
        Some('<') => parse_xml(t)?,
        Some('{') => parse_json3(t)?,
        Some(_) => return Err("input is neither caption XML nor JSON3".into()),
        None => return Err("no caption data provided".into()),
    };
    if segs.is_empty() {
        return Err("no caption text found in the provided data".into());
    }
    Ok(segs)
}

// ---- player response (watch page) ----------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionTrack {
    pub base_url: String,
    pub language_code: String,
    #[serde(default)]
    pub kind: Option<String>,
}

impl CaptionTrack {
    pub fn is_asr(&self) -> bool {
        self.kind.as_deref() == Some("asr")
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub tracks: Vec<CaptionTrack>,
}

#[derive(Deserialize)]
struct PlayerResponse {
    captions: Option<Captions>,
    #[serde(rename = "videoDetails")]
    video_details: Option<VideoDetails>,
}
#[derive(Deserialize)]
struct Captions {
    #[serde(rename = "playerCaptionsTracklistRenderer")]
    renderer: Option<Renderer>,
}
#[derive(Deserialize)]
struct Renderer {
    #[serde(rename = "captionTracks", default)]
    caption_tracks: Vec<CaptionTrack>,
}
#[derive(Deserialize)]
struct VideoDetails {
    title: Option<String>,
    author: Option<String>,
}

pub fn parse_player_response(json: &str) -> Result<PlayerInfo, String> {
    let pr: PlayerResponse = serde_json::from_str(json).map_err(|e| format!("player response JSON: {e}"))?;
    let (title, author) = pr.video_details.map(|v| (v.title, v.author)).unwrap_or((None, None));
    Ok(PlayerInfo {
        title,
        author,
        tracks: pr.captions.and_then(|c| c.renderer).map(|r| r.caption_tracks).unwrap_or_default(),
    })
}

/// Balanced-brace scan for `ytInitialPlayerResponse = {...}` (zero-copy).
pub fn extract_initial_player_response(html: &str) -> Option<&str> {
    let marker = html.find("ytInitialPlayerResponse")?;
    let start = marker + html[marker..].find('{')?;
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, &b) in html.as_bytes()[start..].iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&html[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Exact language match, then `lang-*`; manual before ASR unless `prefer_asr`.
pub fn select_track<'a>(tracks: &'a [CaptionTrack], lang: &str, prefer_asr: bool) -> Result<&'a CaptionTrack, String> {
    if tracks.is_empty() {
        return Err("this video has no captions available".into());
    }
    let want = lang.trim().to_ascii_lowercase();
    let prefix = format!("{want}-");
    let pick = |pred: &dyn Fn(&str) -> bool| {
        tracks
            .iter()
            .filter(|t| pred(&t.language_code.to_ascii_lowercase()))
            .min_by_key(|t| t.is_asr() != prefer_asr)
    };
    pick(&|c| c == want)
        .or_else(|| pick(&|c| c.starts_with(&prefix)))
        .ok_or_else(|| {
            let mut codes: Vec<&str> = Vec::new();
            for t in tracks {
                if !codes.contains(&t.language_code.as_str()) {
                    codes.push(&t.language_code);
                }
            }
            format!("no caption track for language '{lang}'; available: [{}]", codes.join(", "))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?><transcript>
<text start="0.5" dur="2.25">It&amp;#39;s a &amp;quot;test&amp;quot; &amp;amp; more</text>
<text start="3" dur="1.5">line one
  line   two &lt;b&gt;</text>
<text start="5.123" dur="1">&#8364;5 &amp;#x41;&amp;nbsp;B</text>
<text start="9" dur="1">  </text></transcript>"#;

    #[test]
    fn xml_decoding() {
        let s = parse_xml(XML).unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].start_ms, s[0].duration_ms), (500, 2250));
        assert_eq!(s[0].text, "It's a \"test\" & more");
        assert_eq!(s[1].text, "line one line two <b>");
        assert_eq!(s[2].start_ms, 5123);
        assert_eq!(s[2].text, "€5 A B");
    }

    #[test]
    fn xml_srv3() {
        let x = r#"<timedtext format="3"><body><p t="1000" d="2000"><s>Hello</s><s> world</s></p></body></timedtext>"#;
        let s = parse_xml(x).unwrap();
        assert_eq!(s, vec![Segment { start_ms: 1000, duration_ms: 2000, text: "Hello world".into() }]);
    }

    #[test]
    fn json3() {
        let j = r#"{"events":[
          {"tStartMs":0,"dDurationMs":1500,"segs":[{"utf8":"Hello"},{"utf8":" it&#39;s\nme"}]},
          {"tStartMs":1500,"dDurationMs":10,"segs":[{"utf8":"\n"}]},
          {"tStartMs":2000,"dDurationMs":10}]}"#;
        let s = parse_json3(j).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].text, "Hello it's me");
        assert_eq!(s[0].duration_ms, 1500);
    }

    #[test]
    fn autodetect_and_errors() {
        assert_eq!(parse_captions(XML).unwrap().len(), 3);
        assert_eq!(parse_captions("\u{feff} {\"events\":[{\"tStartMs\":1,\"segs\":[{\"utf8\":\"a\"}]}]}").unwrap().len(), 1);
        assert!(parse_captions("").is_err());
        assert!(parse_captions("hello").is_err());
        assert!(parse_captions("{\"events\":[]}").is_err());
        assert!(parse_captions("<transcript><text start=\"1\">oops</transcript>").is_err());
        assert!(parse_captions("<transcript><text dur=\"1\">x</text></transcript>").is_err());
        assert!(parse_captions("{bad json").is_err());
    }

    const PLAYER: &str = r#"{"videoDetails":{"title":"T {x}","author":"Chan"},
      "captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[
        {"baseUrl":"https://www.youtube.com/api/timedtext?a=1","languageCode":"en-US","kind":"asr"},
        {"baseUrl":"https://www.youtube.com/api/timedtext?a=2","languageCode":"en-GB"},
        {"baseUrl":"https://www.youtube.com/api/timedtext?a=3","languageCode":"de"}]}}}"#;

    #[test]
    fn player_and_scanner() {
        let html = format!("<script>var ytInitialPlayerResponse = {PLAYER};var x={{}};</script>");
        let json = extract_initial_player_response(&html).unwrap();
        let info = parse_player_response(json).unwrap();
        assert_eq!(info.title.as_deref(), Some("T {x}"));
        assert_eq!(info.tracks.len(), 3);
        assert!(extract_initial_player_response("<html></html>").is_none());
        assert!(extract_initial_player_response("ytInitialPlayerResponse = {\"a\":").is_none());
        let esc = r#"ytInitialPlayerResponse = {"a":"x\"}y","b":{}};"#;
        assert_eq!(extract_initial_player_response(esc).unwrap(), r#"{"a":"x\"}y","b":{}}"#);
    }

    #[test]
    fn track_selection() {
        let info = parse_player_response(PLAYER).unwrap();
        assert_eq!(select_track(&info.tracks, "en", false).unwrap().language_code, "en-GB");
        assert_eq!(select_track(&info.tracks, "en", true).unwrap().language_code, "en-US");
        assert_eq!(select_track(&info.tracks, "DE", false).unwrap().language_code, "de");
        let e = select_track(&info.tracks, "fr", false).unwrap_err();
        assert!(e.contains("en-US, en-GB, de"), "{e}");
        assert!(select_track(&[], "en", false).is_err());
    }
}
