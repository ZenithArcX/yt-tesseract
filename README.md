# yt-transcript

Lightweight Rust CLI (plus optional local HTTP server) that extracts YouTube
transcripts and exports them as `txt`, `srt`, `md` or `json`. TLS is `rustls`
(no OpenSSL).

## Build

```sh
cargo build --release                    # CLI only
cargo build --release --features server  # CLI + `serve` subcommand
```

## CLI

```sh
# single video (URL or raw 11-char id), plain text to stdout
yt-transcript https://youtu.be/dQw4w9WgXcQ

# several videos, SRT files into ./out (named "<title> [<id>].srt")
yt-transcript -o out --format srt --lang en <url1> <url2>

# batch from file (blank lines and '#' comments ignored), 1s between videos
yt-transcript -f urls.txt -o out --format md --delay-ms 1000

# readable paragraphs / auto-generated captions
yt-transcript --merge-paragraphs <url>
yt-transcript --prefer-asr --lang de <url>
```

Options: `--lang` (exact match, then `en` → `en-US`), `--prefer-asr`,
`--format txt|srt|md|json`, `--merge-paragraphs`, `-o/--output-dir`,
`--delay-ms` (default 500), `-v/-vv` for logs. Requests that hit HTTP
429/503 are retried up to 4 times with jittered exponential backoff.
One failing video never aborts the batch; the exit code is `1` if any failed.

Strategy: InnerTube `player` endpoint first, watch-page
`ytInitialPlayerResponse` as fallback.

## Server (`--features server`)

```sh
yt-transcript serve --port 3000          # binds 127.0.0.1 by default
curl localhost:3000/health
curl -X POST localhost:3000/api/transcript \
  -H 'content-type: application/json' \
  -d '{"url":"dQw4w9WgXcQ","lang":"en","format":"srt"}'
```

Open `http://127.0.0.1:3000/` for the embedded UI. Request fields: `url`,
`lang`, `prefer_asr`, `format`, `merge_paragraphs`. Errors return
`{"error": "..."}` with 400/404/429/502.

## Development

```sh
cargo test -q
cargo clippy --all-targets --features server -- -D warnings
```

Unit tests use fixture payloads and a mock transport; they never touch the network.
