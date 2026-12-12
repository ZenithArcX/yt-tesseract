```markdown
# yt-transcript

**Extract clean, readable transcripts from YouTube videos without ads, bloat, or a 400 MB runtime.**

`yt-transcript` is a fast, zero-nonsense YouTube caption extractor written in Rust. Whether you want to pipe a single video into a terminal workflow, batch-download an entire study playlist into clean Markdown, run a local JSON API, or format captions straight inside your browser via WebAssembly, the same core Rust engine powers every mode.

---

## Why This Exists (The Short Story)

Most YouTube transcript tools fall into two camps:
1. Websites stuffed with pop-ups, rate limits, and mystery trackers.
2. Heavy scripts that pull in half of the internet just to parse a few kilobytes of XML.

`yt-transcript` compiles to a single native binary (with `rustls`—no OpenSSL headaches) for the command line, and compiles that exact same parsing and formatting core to WebAssembly (`wasm32`) for the browser. One parser, one formatter, zero duplicated logic.

---

## Architecture: How It Actually Works

If you are non-technical, think of `yt-transcript` as a **translator and cleaner**: you give it a YouTube link, it politely asks YouTube for the hidden subtitle file behind the scenes, strips out all the messy timing tags, and hands you clean paragraphs or subtitles.

If you are a systems engineer, here is what happens under the hood:

```text
                       ┌──────────────────────────────────────┐
                       │          Input Video URL / ID        │
                       └──────────────────┬───────────────────┘
                                          │
                    ┌─────────────────────┴─────────────────────┐
                    ▼                                           ▼
     ┌─────────────────────────────┐             ┌─────────────────────────────┐
     │     Native Rust CLI / API   │             │    Browser WebAssembly UI   │
     │   (reqwest + tokio + rustls)│             │  (wasm-bindgen, on-device)  │
     └──────────────┬──────────────┘             └──────────────┬──────────────┘
                    │                                           │
       1. InnerTube ANDROID player API             1. Optional CORS Relay fetch
       2. Watch-page HTML fallback                 2. 100% Offline XML/JSON3 paste
                    │                                           │
                    └─────────────────────┬─────────────────────┘
                                          ▼
                       ┌──────────────────────────────────────┐
                       │       Shared Core Rust Engine        │
                       │  • URL / 11-char ID normalization    │
                       │  • TimedText XML & JSON3 parser      │
                       │  • Entity decoder & text cleaner     │
                       │  • Formatters: txt | srt | md | json │
                       └──────────────────────────────────────┘

```

### The Fetching Strategy (CLI & Server)

1. **InnerTube First:** YouTube's web pages are noisy, so the CLI starts by speaking directly to YouTube's `ANDROID` InnerTube `player` endpoint to discover available caption tracks cleanly.
2. **Watch-Page Fallback:** If InnerTube doesn't return caption metadata for a particular video, it falls back to parsing `ytInitialPlayerResponse` from the watch page.
3. **Polite Resilience:** Transient `HTTP 429` (rate limit) and `HTTP 503` responses are retried up to 4 times with jittered exponential backoff. In batch mode, one unavailable or caption-disabled video never crashes the rest of your queue.

### Why Rust + WebAssembly?

* **Memory Safety & Predictable Speed:** Parsing nested XML/JSON3 caption tracks and decoding HTML entities happens in microseconds with zero garbage-collection pauses.
* **No OpenSSL Drama:** TLS is handled entirely by `rustls`, making cross-compilation and static builds painless across Linux, macOS, and Windows.
* **Write Once, Run Native & Browser:** The `web/` crate compiles the exact same caption parser and Markdown/text formatters into a tiny `.wasm` module (~220 KB) that runs locally inside your browser tab.

---

## Quick Start: Command Line (CLI)

### 1. Build from Source

Make sure you have the [Rust toolchain](https://rustup.rs/) installed (`cargo` and `rustc`):

```sh
# Build the lightweight CLI binary
cargo build --release

# Or build with the embedded local HTTP server included
cargo build --release --features server

```

Your compiled binary will be ready at `./target/release/yt-transcript`.

### 2. Everyday Examples

```sh
# Grab a transcript and print plain text straight to your terminal
./target/release/yt-transcript [https://youtu.be/dQw4w9WgXcQ](https://youtu.be/dQw4w9WgXcQ)

# Works with full URLs, Shorts, embeds, or just the 11-character video ID
./target/release/yt-transcript dQw4w9WgXcQ

# Save clean Markdown files into an ./out folder (named "<Title> [<ID>].md")
./target/release/yt-transcript -o out --format md [https://youtu.be/dQw4w9WgXcQ](https://youtu.be/dQw4w9WgXcQ)

# Download SubRip (.srt) subtitles for multiple videos at once
./target/release/yt-transcript -o out --format srt --lang en <url1> <url2>

# Batch process a list of links from a file (blank lines & # comments ignored)
./target/release/yt-transcript -f urls.txt -o out --format md --delay-ms 1000

# Merge fragmented caption lines into readable prose paragraphs
./target/release/yt-transcript --merge-paragraphs <url>

# Prefer auto-generated captions (ASR) in German
./target/release/yt-transcript --prefer-asr --lang de <url>

```

### CLI Flags Reference

| Flag | Description | Default |
| --- | --- | --- |
| `<URLS>...` | One or more YouTube URLs or 11-character video IDs | — |
| `-f, --file <PATH>` | Read URLs/IDs from a text file (one per line) | — |
| `-o, --output-dir <DIR>` | Write files (`<Title> [<ID>].<ext>`) instead of stdout | stdout |
| `--format <FMT>` | Output format: `txt`, `srt`, `md`, or `json` | `txt` |
| `--lang <CODE>` | Preferred language code (exact match, then `en` → `en-US`) | `en` |
| `--prefer-asr` | Prefer auto-generated speech recognition tracks over manual ones | `false` |
| `--merge-paragraphs` | Stitch short caption cues into smooth paragraphs | `false` |
| `--delay-ms <MS>` | Delay between requests in batch mode to avoid rate limits | `500` |
| `-v / -vv` | Increase logging verbosity (`info` / `debug`) | warnings |

---

## Optional: Shell Shortcuts (`zsh`)

If you download transcripts regularly, you can add helper functions to your `~/.zshrc` (see `scripts/yt-shortcuts.zsh`) so you don't have to type full paths or quote URLs containing `?` and `&`:

```sh
# Interactive mode: prompts "Enter YouTube URL:", you paste, it downloads
ytts

# Direct mode: downloads straight to your local transcripts folder
yt [https://www.youtube.com/watch?v=dQw4w9WgXcQ](https://www.youtube.com/watch?v=dQw4w9WgXcQ)

```

*(Pro tip: Aliasing with `noglob` in `zsh` stops the shell from panicking over the `?` character in YouTube links.)*

---

## Optional: Local HTTP Server (`--features server`)

Need transcripts inside a local automation workflow, script, or note-taking app? Build with `--features server` to unlock a lightweight HTTP API backed by `axum` and `tokio`:

```sh
# Start the local server (binds to 127.0.0.1:3000 by default)
./target/release/yt-transcript serve --port 3000

# Health check
curl [http://127.0.0.1:3000/health](http://127.0.0.1:3000/health)

# Fetch a transcript via JSON POST
curl -X POST [http://127.0.0.1:3000/api/transcript](http://127.0.0.1:3000/api/transcript) \
  -H 'content-type: application/json' \
  -d '{"url":"dQw4w9WgXcQ","lang":"en","format":"srt","merge_paragraphs":true}'

```

* Opening `http://127.0.0.1:3000/` in your browser serves an embedded local web interface.
* **Request fields:** `url` (required), `lang`, `prefer_asr`, `format`, `merge_paragraphs`.
* **Error responses:** Clean JSON `{"error": "..."}` with appropriate HTTP status codes (`400`, `404`, `429`, `502`).

---

## Browser Web App (`web/` — Rust + WebAssembly)

The `web/` directory packages the core parser and formatter into a static WebAssembly web application that can be hosted anywhere (GitHub Pages, Cloudflare Pages, Nginx, or a local static server).

### Two Ways It Works in the Browser

1. **100% Offline Paste Mode (Zero Network):** Paste raw YouTube caption XML (`<transcript>...</transcript>`) or `JSON3` payload directly into the browser. WebAssembly parses, formats (`md` or `txt`), previews, and triggers a local file download without a single byte leaving your machine.
2. **Optional CORS Relay Mode:** Because browsers enforce Cross-Origin Resource Sharing (CORS) and block direct JavaScript `fetch()` calls to `youtube.com`, you can optionally point the UI to your own lightweight CORS relay endpoint (`?url=<encoded-target>`). *(Note: YouTube frequently rate-limits shared cloud/datacenter IP ranges with `HTTP 429`; if a cloud relay gets throttled, use the native CLI from your local network or Offline Paste mode.)*

### Building the WASM Bundle

```sh
# Install wasm-pack if you haven't already
cargo install wasm-pack

# Compile the WebAssembly package into web/dist/pkg
cd web
wasm-pack build --target web --release --out-dir dist/pkg

# Preview locally
cd dist && python3 -m http.server 8080

```

---

## Project Layout

```text
├── src/
│   ├── main.rs          # CLI entrypoint (clap) & batch runner
│   ├── lib.rs           # Shared library exports
│   ├── client.rs        # InnerTube & watch-page HTTP client + backoff retries
│   ├── parser.rs        # URL/ID normalization & TimedText XML/JSON3 parser
│   ├── formatter.rs     # txt, srt, md, and json output formatters
│   └── server.rs        # Optional axum HTTP server (--features server)
├── web/
│   ├── src/lib.rs       # wasm-bindgen bridge for browser execution
│   └── dist/            # Static HTML/CSS/JS shell + compiled WASM bundle
├── scripts/             # Optional shell helper shortcuts (yt / ytts)
└── tests/               # Offline fixture tests & mock HTTP transport

```

---

## Development & Testing

Every parser edge case, entity decoder, and backoff path is tested offline using deterministic fixtures and a mock HTTP transport—running the test suite never touches YouTube's servers:

```sh
# Run the full test suite
cargo test -q

# Lint strictly with Clippy across all targets and features
cargo clippy --all-targets --features server -- -D warnings

```

---

## Disclaimer

This tool is intended for personal study, accessibility, note-taking, and indexing content you have permission to access. Please respect YouTube's Terms of Service and content creators' rights.

```

```
