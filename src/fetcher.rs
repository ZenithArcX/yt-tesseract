//! Transcript retrieval: InnerTube first, watch-page fallback, timedtext parsing.
//!
//! All network I/O goes through [`HttpTransport`]; everything else is pure and
//! unit-tested against fixtures.

use crate::error::{Result, TranscriptError};
use crate::model::{Segment, Transcript, VideoMeta};
use crate::parser::VideoId;
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};
use url::Url;

const INNERTUBE_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const ANDROID_VERSION: &str = "20.10.38";
const ANDROID_UA: &str = "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip";
const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
Chrome/124.0.0.0 Safari/537.36";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

// ---------------------------------------------------------------------------
// Transport abstraction
// ---------------------------------------------------------------------------

/// Minimal HTTP surface the fetcher needs. Mocked in tests.
pub trait HttpTransport: Send + Sync {
    fn get(&self, url: &str) -> impl Future<Output = Result<String>> + Send;
    fn post_json(
        &self,
        url: &str,
        body: String,
        user_agent: Option<&str>,
    ) -> impl Future<Output = Result<String>> + Send;
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_retries: 4, base_ms: 500 }
    }
}

/// `base * 2^attempt + jitter` (saturating; attempt is 0-based).
pub fn backoff_delay_ms(base_ms: u64, attempt: u32, jitter_ms: u64) -> u64 {
    base_ms
        .saturating_mul(1u64 << attempt.min(20))
        .saturating_add(jitter_ms)
}

fn jitter_ms(base_ms: u64) -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    nanos % base_ms.max(1)
}

/// Production transport backed by a pooled `reqwest::Client`.
pub struct ReqwestTransport {
    client: reqwest::Client,
    retry: RetryPolicy,
}

impl ReqwestTransport {
    pub fn new(retry: RetryPolicy) -> Result<Self> {
        use reqwest::header::{HeaderMap, HeaderValue, ACCEPT_LANGUAGE};
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));

        let jar = Arc::new(reqwest::cookie::Jar::default());
        if let Ok(u) = Url::parse("https://www.youtube.com/") {
            // Pre-accept the EU consent interstitial.
            jar.add_cookie_str("SOCS=CAI; Domain=.youtube.com; Path=/", &u);
        }
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(BROWSER_UA)
            .default_headers(headers)
            .cookie_provider(jar)
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| http_err("client", None, e.to_string()))?;
        Ok(Self { client, retry })
    }

    async fn send(
        &self,
        url: &str,
        make: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<String> {
        let mut attempt = 0u32;
        loop {
            let resp = make()
                .send()
                .await
                .map_err(|e| http_err(url, None, e.to_string()))?;
            let status = resp.status();
            if status.is_success() {
                return resp
                    .text()
                    .await
                    .map_err(|e| http_err(url, Some(status.as_u16()), e.to_string()));
            }
            let code = status.as_u16();
            if matches!(code, 429 | 503) {
                if attempt >= self.retry.max_retries {
                    return Err(if code == 429 {
                        TranscriptError::RateLimited { url: url.into(), attempts: attempt + 1 }
                    } else {
                        http_err(url, Some(code), format!("retries exhausted after {} attempts", attempt + 1))
                    });
                }
                let wait = backoff_delay_ms(self.retry.base_ms, attempt, jitter_ms(self.retry.base_ms));
                warn!(url, code, attempt, wait_ms = wait, "retrying after backoff");
                tokio::time::sleep(Duration::from_millis(wait)).await;
                attempt += 1;
                continue;
            }
            return Err(http_err(url, Some(code), status.to_string()));
        }
    }
}

fn http_err(url: &str, status: Option<u16>, detail: String) -> TranscriptError {
    TranscriptError::HttpFailure { url: url.into(), status, detail }
}

impl HttpTransport for ReqwestTransport {
    fn get(&self, url: &str) -> impl Future<Output = Result<String>> + Send {
        let url = url.to_owned();
        async move { self.send(&url, || self.client.get(&url)).await }
    }

    fn post_json(
        &self,
        url: &str,
        body: String,
        user_agent: Option<&str>,
    ) -> impl Future<Output = Result<String>> + Send {
        let url = url.to_owned();
        let ua = user_agent.map(str::to_owned);
        async move {
            self.send(&url, || {
                let mut rb = self
                    .client
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .body(body.clone());
                if let Some(ua) = &ua {
                    rb = rb.header("User-Agent", ua.as_str());
                }
                rb
            })
            .await
        }
    }
}

// ---------------------------------------------------------------------------
// Player-response model & parsing (pure)
// ---------------------------------------------------------------------------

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
    pub length_seconds: Option<u64>,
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
    renderer: Option<TracklistRenderer>,
}
#[derive(Deserialize)]
struct TracklistRenderer {
    #[serde(rename = "captionTracks", default)]
    caption_tracks: Vec<CaptionTrack>,
}
#[derive(Deserialize)]
struct VideoDetails {
    title: Option<String>,
    author: Option<String>,
    #[serde(rename = "lengthSeconds")]
    length_seconds: Option<String>,
}

pub fn parse_player_response(json: &str) -> Result<PlayerInfo> {
    let pr: PlayerResponse = serde_json::from_str(json)
        .map_err(|e| TranscriptError::PayloadParseError(format!("player response JSON: {e}")))?;
    let tracks = pr
        .captions
        .and_then(|c| c.renderer)
        .map(|r| r.caption_tracks)
        .unwrap_or_default();
    let (title, author, length_seconds) = match pr.video_details {
        Some(v) => (v.title, v.author, v.length_seconds.and_then(|s| s.parse().ok())),
        None => (None, None, None),
    };
    Ok(PlayerInfo { title, author, length_seconds, tracks })
}

/// Locate `ytInitialPlayerResponse` in watch-page HTML and return the balanced
/// `{...}` slice (zero-copy). String literals and escapes are respected.
pub fn extract_initial_player_response(html: &str) -> Option<&str> {
    let marker = html.find("ytInitialPlayerResponse")?;
    let rest = &html[marker..];
    let start = marker + rest.find('{')?;
    let bytes = html.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, &b) in bytes[start..].iter().enumerate() {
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

/// Choose a track: exact language match, then `lang-*` prefix; manual before
/// ASR unless `prefer_asr`.
pub fn select_track<'a>(
    tracks: &'a [CaptionTrack],
    lang: &str,
    prefer_asr: bool,
    video_id: &str,
) -> Result<&'a CaptionTrack> {
    if tracks.is_empty() {
        return Err(TranscriptError::CaptionsDisabled(video_id.into()));
    }
    let want = lang.trim().to_ascii_lowercase();
    let prefix = format!("{want}-");
    let pick = |pred: &dyn Fn(&CaptionTrack) -> bool| {
        let mut m = tracks.iter().filter(|t| pred(t));
        let first = m.next()?;
        // Prefer the requested kind among the matches.
        let all = std::iter::once(first).chain(m);
        all.min_by_key(|t| t.is_asr() != prefer_asr)
    };
    let exact = pick(&|t| t.language_code.eq_ignore_ascii_case(&want));
    let found = exact.or_else(|| pick(&|t| t.language_code.to_ascii_lowercase().starts_with(&prefix)));
    found.ok_or_else(|| {
        let mut available: Vec<String> = Vec::new();
        for t in tracks {
            if !available.contains(&t.language_code) {
                available.push(t.language_code.clone());
            }
        }
        TranscriptError::NoMatchingLanguage { requested: lang.into(), available }
    })
}

/// "12.345" -> 12345 without floating point.
fn seconds_to_ms(s: &str) -> Option<u64> {
    let s = s.trim();
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let secs: u64 = int.parse().ok()?;
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut f = frac.chars().take(3).collect::<String>();
    while f.len() < 3 {
        f.push('0');
    }
    secs.checked_mul(1000)?.checked_add(f.parse::<u64>().ok()?)
}

fn clean_text(raw: &str) -> String {
    let decoded = html_escape::decode_html_entities(raw);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse timedtext XML. Supports classic `<text start dur>` (seconds) and
/// srv3 `<p t d>` (milliseconds, with optional `<s>` children).
pub fn parse_timedtext(xml: &str) -> Result<Vec<Segment>> {
    let perr = |m: String| TranscriptError::PayloadParseError(format!("timedtext XML: {m}"));
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    // (start_ms, dur_ms, accumulated text, is_srv3)
    let mut cur: Option<(u64, u64, String)> = None;
    let mut saw_root = false;

    loop {
        match reader.read_event().map_err(|e| perr(e.to_string()))? {
            Event::Start(e) | Event::Empty(e) => {
                saw_root = true;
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
                    let start = start.ok_or_else(|| perr("cue without valid start time".into()))?;
                    cur = Some((start, dur, String::new()));
                }
            }
            Event::Text(t) => {
                if let Some((_, _, buf)) = cur.as_mut() {
                    match t.unescape() {
                        Ok(s) => buf.push_str(&s),
                        // Unknown XML entity (e.g. &nbsp;): fall back to raw, decoded later.
                        Err(_) => buf.push_str(&String::from_utf8_lossy(t.as_ref())),
                    }
                }
            }
            Event::CData(c) => {
                if let Some((_, _, buf)) = cur.as_mut() {
                    buf.push_str(&c.decode().map_err(|e| perr(e.to_string()))?);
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
    if !saw_root {
        return Err(perr("no XML elements found".into()));
    }
    Ok(out)
}

fn validate_track_url(raw: &str) -> Result<Url> {
    let u = Url::parse(raw)
        .map_err(|e| TranscriptError::PayloadParseError(format!("bad caption baseUrl: {e}")))?;
    let host_ok = u
        .host_str()
        .is_some_and(|h| h == "youtube.com" || h.ends_with(".youtube.com"));
    if u.scheme() != "https" || !host_ok {
        return Err(TranscriptError::PayloadParseError(format!(
            "refusing caption URL outside youtube.com: {raw}"
        )));
    }
    Ok(u)
}

// ---------------------------------------------------------------------------
// Orchestration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub lang: String,
    pub prefer_asr: bool,
}

pub struct Fetcher<T: HttpTransport> {
    transport: T,
}

impl<T: HttpTransport> Fetcher<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    async fn via_innertube(&self, id: &VideoId) -> Result<PlayerInfo> {
        let body = serde_json::json!({
            "context": { "client": {
                "clientName": "ANDROID",
                "clientVersion": ANDROID_VERSION,
                "androidSdkVersion": 34,
                "hl": "en",
                "gl": "US"
            }},
            "videoId": id.as_str(),
            "contentCheckOk": true,
            "racyCheckOk": true
        });
        let text = self
            .transport
            .post_json(INNERTUBE_URL, body.to_string(), Some(ANDROID_UA))
            .await?;
        parse_player_response(&text)
    }

    async fn via_watch_page(&self, id: &VideoId) -> Result<PlayerInfo> {
        let url = format!("{}&hl=en", id.watch_url());
        let html = self.transport.get(&url).await?;
        let json = extract_initial_player_response(&html).ok_or_else(|| {
            TranscriptError::PayloadParseError("ytInitialPlayerResponse not found in watch page".into())
        })?;
        parse_player_response(json)
    }

    pub async fn fetch(&self, id: &VideoId, opts: &FetchOptions) -> Result<Transcript> {
        let mut info = match self.via_innertube(id).await {
            Ok(i) if !i.tracks.is_empty() => i,
            Ok(i) => {
                debug!(%id, "InnerTube returned no caption tracks; trying watch page");
                self.fallback(id, Some(i)).await?
            }
            Err(e) => {
                warn!(%id, error = %e, "InnerTube failed; trying watch page");
                self.fallback(id, None).await?
            }
        };
        let track = select_track(&info.tracks, &opts.lang, opts.prefer_asr, id.as_str())?.clone();
        let url = validate_track_url(&track.base_url)?;
        let xml = self.transport.get(url.as_str()).await?;
        let segments = parse_timedtext(&xml)?;
        Ok(Transcript {
            meta: VideoMeta {
                video_id: id.clone(),
                title: info.title.take().unwrap_or_else(|| id.to_string()),
                author: info.author.take().unwrap_or_default(),
                length_seconds: info.length_seconds,
                language: track.language_code,
                url: id.watch_url(),
            },
            segments,
        })
    }

    async fn fallback(&self, id: &VideoId, prior: Option<PlayerInfo>) -> Result<PlayerInfo> {
        match self.via_watch_page(id).await {
            Ok(mut page) => {
                // Prefer InnerTube metadata if the page lacked it.
                if let Some(p) = prior {
                    page.title = page.title.or(p.title);
                    page.author = page.author.or(p.author);
                    page.length_seconds = page.length_seconds.or(p.length_seconds);
                }
                Ok(page)
            }
            // InnerTube answered fine but had no captions, and the page failed: report disabled.
            Err(_) if prior.is_some() => Err(TranscriptError::CaptionsDisabled(id.to_string())),
            Err(e) => Err(e),
        }
    }
}

pub fn default_fetcher(retry: RetryPolicy) -> Result<Fetcher<ReqwestTransport>> {
    Ok(Fetcher::new(ReqwestTransport::new(retry)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    const PLAYER_JSON: &str = r#"{
      "videoDetails": {"title": "Test {Video}", "author": "Chan", "lengthSeconds": "212"},
      "captions": {"playerCaptionsTracklistRenderer": {"captionTracks": [
        {"baseUrl": "https://www.youtube.com/api/timedtext?v=x&lang=en-US&kind=asr", "languageCode": "en-US", "kind": "asr"},
        {"baseUrl": "https://www.youtube.com/api/timedtext?v=x&lang=en-GB", "languageCode": "en-GB"},
        {"baseUrl": "https://www.youtube.com/api/timedtext?v=x&lang=de", "languageCode": "de"}
      ]}}
    }"#;

    const XML: &str = r#"<?xml version="1.0" encoding="utf-8" ?><transcript>
<text start="0.5" dur="2.25">It&amp;#39;s a &amp;quot;test&amp;quot; &amp;amp; more</text>
<text start="3" dur="1.5">line one
   line   two &lt;b&gt;</text>
<text start="5.123" dur="1">&#8364;5 &amp;#x41;&amp;nbsp;B</text>
<text start="9" dur="1">   </text>
</transcript>"#;

    fn tr(code: &str, kind: Option<&str>) -> CaptionTrack {
        CaptionTrack { base_url: String::new(), language_code: code.into(), kind: kind.map(Into::into) }
    }

    #[test]
    fn parses_player_response() {
        let p = parse_player_response(PLAYER_JSON).unwrap();
        assert_eq!(p.title.as_deref(), Some("Test {Video}"));
        assert_eq!(p.length_seconds, Some(212));
        assert_eq!(p.tracks.len(), 3);
        assert!(p.tracks[0].is_asr());
        assert!(parse_player_response("not json").is_err());
        assert!(parse_player_response("{}").unwrap().tracks.is_empty());
    }

    #[test]
    fn brace_scanner_handles_strings() {
        let html = format!(
            "<script>var ytInitialPlayerResponse = {PLAYER_JSON};var meta = {{}};</script>"
        );
        let got = extract_initial_player_response(&html).unwrap();
        assert!(got.starts_with('{') && got.ends_with('}'));
        assert!(parse_player_response(got).is_ok());
        assert!(extract_initial_player_response("<html></html>").is_none());
        assert!(extract_initial_player_response("ytInitialPlayerResponse = {\"a\": ").is_none());
        let esc = r#"ytInitialPlayerResponse = {"a":"x\"}y","b":{}};"#;
        assert_eq!(extract_initial_player_response(esc).unwrap(), r#"{"a":"x\"}y","b":{}}"#);
    }

    #[test]
    fn track_selection() {
        let tracks = vec![tr("en-US", Some("asr")), tr("en-GB", None), tr("de", None)];
        // prefix fallback, manual preferred
        assert_eq!(select_track(&tracks, "en", false, "v").unwrap().language_code, "en-GB");
        assert_eq!(select_track(&tracks, "en", true, "v").unwrap().language_code, "en-US");
        assert_eq!(select_track(&tracks, "de", false, "v").unwrap().language_code, "de");
        // exact beats prefix
        let t2 = vec![tr("en-US", None), tr("en", Some("asr"))];
        assert_eq!(select_track(&t2, "en", false, "v").unwrap().language_code, "en");
        match select_track(&tracks, "fr", false, "v") {
            Err(TranscriptError::NoMatchingLanguage { available, .. }) => {
                assert_eq!(available, ["en-US", "en-GB", "de"]);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            select_track(&[], "en", false, "v"),
            Err(TranscriptError::CaptionsDisabled(_))
        ));
        let msg = select_track(&tracks, "fr", false, "v").unwrap_err().to_string();
        assert!(msg.contains("en-US, en-GB, de"));
    }

    #[test]
    fn timedtext_decoding() {
        let segs = parse_timedtext(XML).unwrap();
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0], Segment { start_ms: 500, duration_ms: 2250, text: "It's a \"test\" & more".into() });
        assert_eq!(segs[1].text, "line one line two <b>");
        assert_eq!(segs[2].start_ms, 5123);
        assert_eq!(segs[2].text, "€5 A B");
    }

    #[test]
    fn timedtext_srv3() {
        let xml = r#"<timedtext format="3"><body><p t="1000" d="2000"><s>Hello</s><s> world</s></p></body></timedtext>"#;
        let segs = parse_timedtext(xml).unwrap();
        assert_eq!(segs, vec![Segment { start_ms: 1000, duration_ms: 2000, text: "Hello world".into() }]);
    }

    #[test]
    fn timedtext_errors() {
        assert!(parse_timedtext("").is_err());
        assert!(parse_timedtext("<transcript><text start=\"1\">oops</transcript>").is_err());
        assert!(parse_timedtext("<transcript><text dur=\"1\">x</text></transcript>").is_err());
    }

    #[test]
    fn seconds_conversion() {
        assert_eq!(seconds_to_ms("0"), Some(0));
        assert_eq!(seconds_to_ms("1.5"), Some(1500));
        assert_eq!(seconds_to_ms("2.0049"), Some(2004));
        assert_eq!(seconds_to_ms("abc"), None);
        assert_eq!(seconds_to_ms("-1"), None);
    }

    #[test]
    fn backoff_math() {
        assert_eq!(backoff_delay_ms(500, 0, 0), 500);
        assert_eq!(backoff_delay_ms(500, 3, 7), 4007);
        assert_eq!(backoff_delay_ms(u64::MAX, 10, 5), u64::MAX);
    }

    #[test]
    fn rejects_foreign_caption_hosts() {
        assert!(validate_track_url("https://www.youtube.com/api/timedtext?x=1").is_ok());
        assert!(validate_track_url("http://www.youtube.com/api/timedtext").is_err());
        assert!(validate_track_url("https://evil.example/api/timedtext").is_err());
        assert!(validate_track_url("https://notyoutube.com/x").is_err());
    }

    /// Fixture transport: maps URL substring -> response (or error).
    struct Mock {
        routes: HashMap<&'static str, std::result::Result<String, u16>>,
        calls: Mutex<Vec<String>>,
    }
    impl Mock {
        fn respond(&self, url: &str) -> Result<String> {
            self.calls.lock().unwrap().push(url.to_owned());
            for (k, v) in &self.routes {
                if url.contains(k) {
                    return v.clone().map_err(|c| http_err(url, Some(c), "mock".into()));
                }
            }
            Err(http_err(url, Some(404), "no route".into()))
        }
    }
    impl HttpTransport for Mock {
        fn get(&self, url: &str) -> impl Future<Output = Result<String>> + Send {
            let r = self.respond(url);
            async move { r }
        }
        fn post_json(&self, url: &str, _b: String, _ua: Option<&str>) -> impl Future<Output = Result<String>> + Send {
            let r = self.respond(url);
            async move { r }
        }
    }

    fn opts() -> FetchOptions {
        FetchOptions { lang: "en".into(), prefer_asr: false }
    }
    fn vid() -> VideoId {
        VideoId::new("dQw4w9WgXcQ").unwrap()
    }

    #[tokio::test]
    async fn innertube_happy_path() {
        let mock = Mock {
            routes: HashMap::from([
                ("youtubei/v1/player", Ok(PLAYER_JSON.to_string())),
                ("lang=en-GB", Ok(XML.to_string())),
            ]),
            calls: Mutex::default(),
        };
        let t = Fetcher::new(mock).fetch(&vid(), &opts()).await.unwrap();
        assert_eq!(t.meta.title, "Test {Video}");
        assert_eq!(t.meta.language, "en-GB");
        assert_eq!(t.segments.len(), 3);
    }

    #[tokio::test]
    async fn falls_back_to_watch_page() {
        let html = format!("<script>var ytInitialPlayerResponse = {PLAYER_JSON};</script>");
        let mock = Mock {
            routes: HashMap::from([
                ("youtubei/v1/player", Err(500)),
                ("watch?v=", Ok(html)),
                ("lang=en-GB", Ok(XML.to_string())),
            ]),
            calls: Mutex::default(),
        };
        let f = Fetcher::new(mock);
        let t = f.fetch(&vid(), &opts()).await.unwrap();
        assert_eq!(t.meta.author, "Chan");
        let calls = f.transport.calls.lock().unwrap();
        assert!(calls[0].contains("youtubei") && calls[1].contains("watch?v="));
    }

    #[tokio::test]
    async fn innertube_without_tracks_and_no_page_means_disabled() {
        let mock = Mock {
            routes: HashMap::from([
                ("youtubei/v1/player", Ok(r#"{"videoDetails":{"title":"T"}}"#.to_string())),
                ("watch?v=", Err(500)),
            ]),
            calls: Mutex::default(),
        };
        let e = Fetcher::new(mock).fetch(&vid(), &opts()).await.unwrap_err();
        assert!(matches!(e, TranscriptError::CaptionsDisabled(_)), "{e}");
    }

    #[tokio::test]
    async fn language_mismatch_reports_available() {
        let mock = Mock {
            routes: HashMap::from([("youtubei/v1/player", Ok(PLAYER_JSON.to_string()))]),
            calls: Mutex::default(),
        };
        let o = FetchOptions { lang: "ja".into(), prefer_asr: false };
        let e = Fetcher::new(mock).fetch(&vid(), &o).await.unwrap_err();
        assert!(e.to_string().contains("en-US, en-GB, de"), "{e}");
    }
}
