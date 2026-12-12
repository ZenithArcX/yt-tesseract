//! Optional local HTTP server (`--features server`).

use crate::error::TranscriptError;
use crate::fetcher::{FetchOptions, Fetcher, ReqwestTransport};
use crate::formatter::{render, safe_filename, Format, FormatOptions};
use crate::parser::parse_video_input;
use axum::{
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

const INDEX_HTML: &str = include_str!("ui.html");

type Shared = Arc<Fetcher<ReqwestTransport>>;

#[derive(Deserialize)]
struct TranscriptRequest {
    url: String,
    #[serde(default = "default_lang")]
    lang: String,
    #[serde(default)]
    prefer_asr: bool,
    #[serde(default = "default_format")]
    format: Format,
    #[serde(default)]
    merge_paragraphs: bool,
}

fn default_lang() -> String {
    "en".into()
}
fn default_format() -> Format {
    Format::Txt
}

fn status_for(e: &TranscriptError) -> StatusCode {
    match e {
        TranscriptError::InvalidUrl(_) | TranscriptError::InvalidVideoId(_) => StatusCode::BAD_REQUEST,
        TranscriptError::CaptionsDisabled(_) | TranscriptError::NoMatchingLanguage { .. } => {
            StatusCode::NOT_FOUND
        }
        TranscriptError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::BAD_GATEWAY,
    }
}

async fn transcript(State(f): State<Shared>, Json(req): Json<TranscriptRequest>) -> Response {
    let run = async {
        let id = parse_video_input(&req.url)?;
        let opts = FetchOptions { lang: req.lang, prefer_asr: req.prefer_asr };
        let t = f.fetch(&id, &opts).await?;
        let content = render(&t, req.format, FormatOptions { merge_paragraphs: req.merge_paragraphs });
        let filename = safe_filename(&t.meta.title, id.as_str(), req.format.extension());
        Ok::<_, TranscriptError>(json!({ "transcript": t, "format": req.format.extension(), "filename": filename, "content": content }))
    };
    match run.await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (status_for(&e), Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

pub fn router(fetcher: Fetcher<ReqwestTransport>) -> Router {
    Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .route("/health", get(|| async { "ok" }))
        .route("/api/transcript", post(transcript))
        .with_state(Arc::new(fetcher))
}

pub async fn run(host: IpAddr, port: u16, fetcher: Fetcher<ReqwestTransport>) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(host, port)).await?;
    axum::serve(listener, router(fetcher))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
