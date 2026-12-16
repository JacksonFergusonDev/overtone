//! `overtone-server`: the headless Overtone server.
//!
//! Logs go to stderr (journald captures them). There is no stdout contract.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use overtone_server::{RunningServer, ServerConfig, logging, run_pass};

#[derive(Parser)]
#[command(
    version,
    about = "Headless Overtone server for an always-on Linux machine"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server: serve phones, and keep the library scanned and audited.
    Run(RunArgs),
    /// Scan and audit once, then exit. Useful for a first import.
    Scan(CommonArgs),
}

#[derive(Args)]
struct CommonArgs {
    /// Folder for the server's own data (library database, transcode cache).
    /// Must not be, contain, or sit inside a music folder.
    #[arg(long, env = "OVERTONE_SERVER_STATE_DIR")]
    state_dir: PathBuf,
    /// A folder that holds music. Read only. Repeat for several folders, or
    /// separate them with colons in the environment variable.
    #[arg(
        long = "music",
        env = "OVERTONE_SERVER_MUSIC",
        value_delimiter = ':',
        required = true
    )]
    music: Vec<PathBuf>,
    /// Seconds a file must stay unmodified before it is read, so files still
    /// copying in are left alone.
    #[arg(long, env = "OVERTONE_SERVER_SETTLE_SECS", default_value_t = 30)]
    settle_secs: u64,
    /// Audio analysis threads. Each can hold about 400 MB; use 2 on a board
    /// with 4 GB of memory.
    #[arg(long, env = "OVERTONE_SERVER_AUDIT_THREADS", default_value_t = 2)]
    audit_threads: usize,
    /// Log level: error, warn, info, debug or trace.
    #[arg(long, env = "OVERTONE_SERVER_LOG", default_value = "info")]
    log: String,
}

#[derive(Args)]
struct RunArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Address to listen on. The default is loopback, meant to sit behind
    /// `tailscale serve`.
    #[arg(long, env = "OVERTONE_SERVER_BIND", default_value = "127.0.0.1:4242")]
    bind: SocketAddr,
    /// Name phones show for this server. Defaults to the machine's host name.
    #[arg(long, env = "OVERTONE_SERVER_NAME")]
    name: Option<String>,
    /// Minutes between scheduled scans. 0 scans only at start and on SIGHUP.
    #[arg(long, env = "OVERTONE_SERVER_SCAN_MINUTES", default_value_t = 10)]
    scan_minutes: u64,
    /// Size in GiB the AAC transcode cache is trimmed to.
    #[arg(long, env = "OVERTONE_SERVER_CACHE_GIB", default_value_t = 4)]
    cache_gib: u64,
    /// ffmpeg encodes that may run at once.
    #[arg(long, env = "OVERTONE_SERVER_TRANSCODES", default_value_t = 1)]
    transcodes: usize,
}

fn host_name() -> String {
    sysinfo::System::host_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Overtone Server".to_owned())
}

fn config(common: &CommonArgs, run: Option<&RunArgs>) -> ServerConfig {
    ServerConfig {
        state_dir: common.state_dir.clone(),
        music_roots: common.music.clone(),
        bind: run.map_or_else(|| SocketAddr::from(([127, 0, 0, 1], 0)), |run| run.bind),
        host_name: run
            .and_then(|run| run.name.clone())
            .unwrap_or_else(host_name),
        scan_interval: Duration::from_secs(run.map_or(0, |run| run.scan_minutes) * 60),
        settle: Duration::from_secs(common.settle_secs),
        audit_threads: common.audit_threads.max(1),
        transcode_cache_limit_bytes: run.map_or(0, |run| run.cache_gib) * 1024 * 1024 * 1024,
        max_concurrent_transcodes: run.map_or(1, |run| run.transcodes).max(1),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Run(args) => {
            logging::init(&args.common.log);
            run(&args).await
        }
        Command::Scan(args) => {
            logging::init(&args.log);
            scan_once(&args).await
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("overtone-server: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn scan_once(args: &CommonArgs) -> Result<(), overtone_server::ServerError> {
    let prepared = config(args, None).prepare()?;
    let (settle, threads) = (Duration::from_secs(args.settle_secs), args.audit_threads);
    let cancel = Arc::new(AtomicBool::new(false));
    let job = tokio::task::spawn_blocking(move || run_pass(&prepared, settle, threads, &cancel));
    match job.await {
        Ok(result) => result.map(|_| ()),
        Err(err) => {
            log::error!("scan stopped unexpectedly: {err}");
            Ok(())
        }
    }
}

async fn run(args: &RunArgs) -> Result<(), overtone_server::ServerError> {
    let config = config(&args.common, Some(args));
    log::info!("overtone-server {} starting", env!("CARGO_PKG_VERSION"));
    if overtone_core::ffmpeg::Ffmpeg::locate().is_err() {
        log::warn!(
            "ffmpeg was not found: compact AAC streaming and the decode fallback are off. \
             Install ffmpeg 6 or newer (apt install ffmpeg), or set OVERTONE_FFMPEG"
        );
    }
    let server = RunningServer::start(config).await?;
    wait_for_signals(&server).await;
    log::info!("shutting down");
    server.shutdown().await;
    log::info!("stopped");
    Ok(())
}

/// Waits for SIGTERM or SIGINT. SIGHUP starts a scan. A second SIGTERM or
/// SIGINT while shutting down exits at once.
#[cfg(unix)]
async fn wait_for_signals(server: &RunningServer) {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) else {
        log::error!("could not listen for signals");
        std::future::pending::<()>().await;
        return;
    };
    loop {
        tokio::select! {
            _ = term.recv() => break,
            _ = int.recv() => break,
            _ = hup.recv() => server.scan_now(),
        }
    }
    tokio::spawn(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        log::warn!("second signal, exiting without waiting");
        std::process::exit(130);
    });
}

#[cfg(not(unix))]
async fn wait_for_signals(_server: &RunningServer) {
    let _ = tokio::signal::ctrl_c().await;
}
