use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use yt_transcript::fetcher::{default_fetcher, FetchOptions, RetryPolicy};
use yt_transcript::formatter::{render, safe_filename, Format, FormatOptions};
use yt_transcript::parser::parse_video_input;

#[derive(Parser)]
#[command(name = "yt-transcript", version, about = "Extract and export YouTube transcripts")]
#[command(args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    /// Video URLs or raw 11-character video ids
    urls: Vec<String>,

    /// Read URLs from a file (one per line; blank lines and `#` comments ignored)
    #[arg(short = 'f', long, value_name = "PATH")]
    file: Option<PathBuf>,

    /// Caption language code (exact match, then prefix e.g. en -> en-US)
    #[arg(short, long, default_value = "en")]
    lang: String,

    /// Prefer auto-generated (ASR) captions over manual ones
    #[arg(long)]
    prefer_asr: bool,

    /// Output format
    #[arg(long, value_enum, default_value = "txt")]
    format: Format,

    /// (txt) merge short segments into paragraphs at sentence boundaries
    #[arg(long)]
    merge_paragraphs: bool,

    /// Write one file per video into this directory instead of printing to stdout
    #[arg(short, long, value_name = "DIR")]
    output_dir: Option<PathBuf>,

    /// Delay between videos in a batch, in milliseconds
    #[arg(long, default_value_t = 500)]
    delay_ms: u64,

    /// Increase log verbosity (-v info, -vv debug)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the local HTTP server (requires the `server` feature)
    #[cfg(feature = "server")]
    Serve {
        #[arg(long, default_value_t = 3000)]
        port: u16,
        /// Bind address (defaults to loopback only)
        #[arg(long, default_value = "127.0.0.1")]
        host: std::net::IpAddr,
    },
}

fn read_inputs(cli: &Cli, file_body: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = cli.urls.clone();
    if let Some(body) = file_body {
        v.extend(
            body.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_owned),
        );
    }
    v
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let level = match cli.verbose {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level)))
        .with_writer(std::io::stderr)
        .init();

    let fetcher = default_fetcher(RetryPolicy::default()).context("building HTTP client")?;

    #[cfg(feature = "server")]
    if let Some(Cmd::Serve { port, host }) = &cli.command {
        eprintln!("listening on http://{host}:{port}");
        yt_transcript::server::run(*host, *port, fetcher).await?;
        return Ok(ExitCode::SUCCESS);
    }

    let file_body = match &cli.file {
        Some(p) => Some(
            tokio::fs::read_to_string(p)
                .await
                .with_context(|| format!("reading {}", p.display()))?,
        ),
        None => None,
    };
    let inputs = read_inputs(&cli, file_body.as_deref());
    if inputs.is_empty() {
        eprintln!("error: no URLs given (pass URLs or --file). See --help.");
        return Ok(ExitCode::from(2));
    }
    if let Some(dir) = &cli.output_dir {
        tokio::fs::create_dir_all(dir)
            .await
            .with_context(|| format!("creating {}", dir.display()))?;
    }

    let fopts = FetchOptions { lang: cli.lang.clone(), prefer_asr: cli.prefer_asr };
    let fmt_opts = FormatOptions { merge_paragraphs: cli.merge_paragraphs };
    let total = inputs.len();
    let mut failures: Vec<(String, String)> = Vec::new();

    let batch = async {
        for (i, input) in inputs.iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(cli.delay_ms)).await;
            }
            eprintln!("[{}/{}] {}", i + 1, total, input);
            let id = match parse_video_input(input) {
                Ok(id) => id,
                Err(e) => {
                    eprintln!("  ✗ {e}");
                    failures.push((input.clone(), e.to_string()));
                    continue;
                }
            };
            match fetcher.fetch(&id, &fopts).await {
                Ok(t) => {
                    let body = render(&t, cli.format, fmt_opts);
                    match &cli.output_dir {
                        Some(dir) => {
                            let name = safe_filename(&t.meta.title, id.as_str(), cli.format.extension());
                            let path = dir.join(name);
                            match tokio::fs::write(&path, body).await {
                                Ok(()) => eprintln!(
                                    "  ✓ {} segments [{}] -> {}",
                                    t.segments.len(),
                                    t.meta.language,
                                    path.display()
                                ),
                                Err(e) => {
                                    eprintln!("  ✗ write failed: {e}");
                                    failures.push((input.clone(), e.to_string()));
                                }
                            }
                        }
                        None => {
                            eprintln!("  ✓ {} segments [{}]", t.segments.len(), t.meta.language);
                            print!("{body}");
                            if total > 1 {
                                println!();
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("  ✗ {e}");
                    failures.push((input.clone(), e.to_string()));
                }
            }
        }
    };

    tokio::select! {
        () = batch => {}
        _ = tokio::signal::ctrl_c() => {
            eprintln!("\ninterrupted; stopping batch");
            return Ok(ExitCode::from(130));
        }
    }

    eprintln!("done: {} ok, {} failed", total - failures.len(), failures.len());
    for (input, err) in &failures {
        eprintln!("  - {input}: {err}");
    }
    Ok(if failures.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) })
}
