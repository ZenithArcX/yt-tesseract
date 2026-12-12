//! On-device YouTube transcript formatter for the browser (Rust + WASM).
//!
//! Pure logic lives in `parser`, `timedtext`, `formatter` and is unit-tested on the
//! host; only the thin `wasm_bindgen` layer below touches the browser.

pub mod formatter;
pub mod parser;
pub mod timedtext;

use formatter::{Format, Meta, Segment};
use parser::VideoId;
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Output {
    pub filename: String,
    pub content: String,
}

/// Pure pipeline: captions + metadata -> formatted file.
pub fn build_output(meta: &Meta, segments: &[Segment], format: Format, timestamps: bool) -> Output {
    Output {
        filename: formatter::filename(&meta.title, &meta.video_id, format),
        content: formatter::render(meta, segments, format, timestamps),
    }
}

/// Offline path: raw pasted XML / JSON3. The URL box is optional here and only
/// supplies the video id for naming/metadata.
pub fn process_pasted_impl(pasted: &str, url_input: &str, format: &str, timestamps: bool) -> Result<Output, String> {
    let format = Format::parse(format)?;
    let id = if url_input.trim().is_empty() {
        None
    } else {
        Some(parser::normalize_to_video_id(url_input).map_err(|e| e.to_string())?)
    };
    let segments = timedtext::parse_captions(pasted)?;
    let meta = match &id {
        Some(id) => Meta {
            title: id.to_string(),
            author: String::new(),
            video_id: id.to_string(),
            url: id.watch_url(),
            language: String::new(),
        },
        None => Meta {
            title: "transcript".into(),
            author: String::new(),
            video_id: "unknown".into(),
            url: String::new(),
            language: String::new(),
        },
    };
    Ok(build_output(&meta, &segments, format, timestamps))
}

/// Turn a fetched watch page + caption payload into output (network-free, testable).
pub fn assemble_from_fetched(
    id: &VideoId,
    info: &timedtext::PlayerInfo,
    language: &str,
    caption_payload: &str,
    format: Format,
    timestamps: bool,
) -> Result<Output, String> {
    let segments = timedtext::parse_captions(caption_payload)?;
    let meta = Meta {
        title: info.title.clone().unwrap_or_else(|| id.to_string()),
        author: info.author.clone().unwrap_or_default(),
        video_id: id.to_string(),
        url: id.watch_url(),
        language: language.to_owned(),
    };
    Ok(build_output(&meta, &segments, format, timestamps))
}

/// Build the relay request URL. `{url}` placeholder is supported; otherwise
/// `?url=<encoded>` (or `&url=`) is appended.
pub fn relay_url(base: &str, target: &str) -> String {
    let enc = percent_encode(target);
    let base = base.trim();
    if base.contains("{url}") {
        base.replace("{url}", &enc)
    } else if base.contains('?') {
        format!("{base}&url={enc}")
    } else {
        format!("{base}?url={enc}")
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3 / 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn to_json(o: &Output) -> Result<String, JsValue> {
    serde_json::to_string(o).map_err(|e| JsValue::from_str(&e.to_string()))
}

// ---- wasm exports ----------------------------------------------------------

/// Validate/normalize any link to an 11-char id (throws a readable string on failure).
#[wasm_bindgen]
pub fn validate_video_id(raw: &str) -> Result<String, JsValue> {
    parser::normalize_to_video_id(raw)
        .map(|id| id.to_string())
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Fully offline: parse pasted caption XML/JSON3 and format. Returns JSON `{filename, content}`.
#[wasm_bindgen]
pub fn process_pasted(pasted: &str, url_input: &str, format: &str, timestamps: bool) -> Result<String, JsValue> {
    let out = process_pasted_impl(pasted, url_input, format, timestamps).map_err(|e| JsValue::from_str(&e))?;
    to_json(&out)
}

/// Fetch a video's captions (directly, or through the optional relay) and format.
#[wasm_bindgen]
pub async fn process_url(
    url_input: String,
    relay: String,
    lang: String,
    prefer_asr: bool,
    format: String,
    timestamps: bool,
) -> Result<String, JsValue> {
    let run = async {
        let format = Format::parse(&format)?;
        let id = parser::normalize_to_video_id(&url_input).map_err(|e| e.to_string())?;
        let relay = relay.trim();
        let get = |target: String| {
            let u = if relay.is_empty() { target } else { relay_url(relay, &target) };
            async move { net::fetch_text(&u).await }
        };
        let html = get(format!("{}&hl=en", id.watch_url())).await?;
        let json = timedtext::extract_initial_player_response(&html)
            .ok_or("could not find player data in the watch page (YouTube may have changed, or the relay returned an error page)")?;
        let info = timedtext::parse_player_response(json)?;
        let track = timedtext::select_track(&info.tracks, &lang, prefer_asr)?;
        let payload = get(track.base_url.clone()).await?;
        assemble_from_fetched(&id, &info, &track.language_code, &payload, format, timestamps)
    };
    let out: Output = run.await.map_err(|e: String| JsValue::from_str(&e))?;
    to_json(&out)
}

/// Client-side download: Blob + object URL + temporary anchor, URL revoked afterwards.
#[wasm_bindgen]
pub fn download_file(filename: &str, content: &str) -> Result<(), JsValue> {
    use wasm_bindgen::JsCast;
    let parts = js_sys::Array::of1(&JsValue::from_str(content));
    let props = web_sys::BlobPropertyBag::new();
    props.set_type("text/plain;charset=utf-8");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &props)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let doc = web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| JsValue::from_str("no document"))?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(filename);
    a.click();
    web_sys::Url::revoke_object_url(&url)
}

mod net {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Request, RequestInit, RequestMode, Response};

    pub async fn fetch_text(url: &str) -> Result<String, String> {
        let js = |e: wasm_bindgen::JsValue| format!("{e:?}");
        let init = RequestInit::new();
        init.set_method("GET");
        init.set_mode(RequestMode::Cors);
        let req = Request::new_with_str_and_init(url, &init).map_err(js)?;
        let win = web_sys::window().ok_or("no window")?;
        let resp: Response = JsFuture::from(win.fetch_with_request(&req))
            .await
            .map_err(|_| "network request blocked (likely CORS). Set a CORS Relay / Worker URL, or paste the caption XML/JSON3 instead.".to_string())?
            .dyn_into()
            .map_err(js)?;
        if !resp.ok() {
            return Err(format!("request failed: HTTP {}", resp.status()));
        }
        let text = JsFuture::from(resp.text().map_err(js)?).await.map_err(js)?;
        text.as_string().ok_or_else(|| "response was not text".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<transcript><text start="0" dur="1">Hello.</text><text start="65" dur="1">World.</text></transcript>"#;

    #[test]
    fn pasted_defaults_md_no_timestamps() {
        let o = process_pasted_impl(XML, "https://youtu.be/dQw4w9WgXcQ", "md", false).unwrap();
        assert_eq!(o.filename, "dQw4w9WgXcQ [dQw4w9WgXcQ].md");
        assert!(o.content.contains("Hello. World."));
        assert!(!o.content.contains("[00:00]"));
    }

    #[test]
    fn pasted_with_timestamps_and_txt() {
        let o = process_pasted_impl(XML, "dQw4w9WgXcQ", "txt", true).unwrap();
        assert_eq!(o.content, "[00:00] Hello.\n[01:05] World.\n");
        assert!(o.filename.ends_with("[dQw4w9WgXcQ].txt"));
    }

    #[test]
    fn pasted_without_url_and_errors() {
        let o = process_pasted_impl(XML, "", "md", false).unwrap();
        assert_eq!(o.filename, "transcript [unknown].md");
        assert!(process_pasted_impl(XML, "garbage", "md", false).is_err());
        assert!(process_pasted_impl("nope", "", "md", false).is_err());
        assert!(process_pasted_impl(XML, "", "srt", false).is_err());
    }

    #[test]
    fn fetched_assembly_uses_player_metadata() {
        let info = timedtext::PlayerInfo { title: Some("A/B".into()), author: Some("Chan".into()), tracks: vec![] };
        let id = VideoId::new("dQw4w9WgXcQ").unwrap();
        let o = assemble_from_fetched(&id, &info, "en", XML, Format::Md, true).unwrap();
        assert_eq!(o.filename, "A B [dQw4w9WgXcQ].md");
        assert!(o.content.contains("**Channel:** Chan"));
        assert!(o.content.contains("- [01:05] World."));
    }

    #[test]
    fn relay_url_forms() {
        let t = "https://www.youtube.com/watch?v=x&hl=en";
        assert_eq!(relay_url("https://w.example.dev", t), "https://w.example.dev?url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3Dx%26hl%3Den");
        assert!(relay_url("https://w.example.dev/?k=1", t).contains("?k=1&url=https%3A"));
        assert_eq!(relay_url("https://w.dev/p/{url}/x", "a b"), "https://w.dev/p/a%20b/x");
    }
}
