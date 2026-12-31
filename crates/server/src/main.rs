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
use overtone_server::pairing::{begin_pairing, list_devices, render_qr, revoke_device};
use overtone_server::{DEFAULT_BIND, RunningServer, ServerConfig, ServerError, logging, run_pass};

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
    Scan(ScanArgs),
    /// Show a QR code and a 6-digit code that pair a phone with the running server.
    Pair(PairArgs),
    /// List or revoke the phones paired with the server.
    #[command(subcommand)]
    Devices(DevicesCommand),
}

#[derive(Subcommand)]
enum DevicesCommand {
    /// List every phone that has paired, newest first.
    List(StateArgs),
    /// Stop a phone's access. It can pair again with a new code.
    Revoke {
        #[command(flatten)]
        state: StateArgs,
        /// The phone's device ID, or its name when only one active phone has it.
        device: String,
    },
}

#[derive(Args)]
struct StateArgs {
    /// Folder for the server's own data (library database, transcode cache).
    /// Must not be, contain, or sit inside a music folder.
    #[arg(long, env = "OVERTONE_SERVER_STATE_DIR")]
    state_dir: PathBuf,
    /// Log level: error, warn, info, debug or trace.
    #[arg(long, env = "OVERTONE_SERVER_LOG", default_value = "info")]
    log: String,
}

#[derive(Args)]
struct ScanArgs {
    #[command(flatten)]
    state: StateArgs,
    #[command(flatten)]
    music: MusicArgs,
}

#[derive(Args)]
struct MusicArgs {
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
}

#[derive(Args)]
struct NetworkArgs {
    /// Address the server listens on. `run` defaults to 127.0.0.1:4242, meant
    /// to sit behind `tailscale serve`. `pair` defaults to the address the
    /// server last started on.
    #[arg(long, env = "OVERTONE_SERVER_BIND")]
    bind: Option<SocketAddr>,
    /// Name phones show for this server. Defaults to the machine's host name.
    #[arg(long, env = "OVERTONE_SERVER_NAME")]
    name: Option<String>,
}

#[derive(Args)]
struct RunArgs {
    #[command(flatten)]
    state: StateArgs,
    #[command(flatten)]
    music: MusicArgs,
    #[command(flatten)]
    network: NetworkArgs,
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

#[derive(Args)]
struct PairArgs {
    #[command(flatten)]
    state: StateArgs,
    #[command(flatten)]
    network: NetworkArgs,
    /// The address the phone reaches the server at, such as the https address
    /// `tailscale serve` prints. Repeat to give several, tried in order. If
    /// omitted, the server's own address is used when it listens on one.
    #[arg(
        long = "public-url",
        env = "OVERTONE_SERVER_PUBLIC_URL",
        value_delimiter = ','
    )]
    public_url: Vec<String>,
    /// Draw the QR code for a light terminal (dark text on white).
    #[arg(long)]
    light_terminal: bool,
}

fn host_name() -> String {
    overtone_companion::default_host_name("Overtone Server")
}

fn config(state: &StateArgs, music: &MusicArgs, run: Option<&RunArgs>) -> ServerConfig {
    ServerConfig {
        state_dir: state.state_dir.clone(),
        music_roots: music.music.clone(),
        bind: run.map_or_else(
            || SocketAddr::from(([127, 0, 0, 1], 0)),
            |run| run.network.bind.unwrap_or(DEFAULT_BIND),
        ),
        host_name: run
            .and_then(|run| run.network.name.clone())
            .unwrap_or_else(host_name),
        scan_interval: Duration::from_secs(run.map_or(0, |run| run.scan_minutes) * 60),
        settle: Duration::from_secs(music.settle_secs),
        audit_threads: music.audit_threads.max(1),
        transcode_cache_limit_bytes: run.map_or(0, |run| run.cache_gib) * 1024 * 1024 * 1024,
        max_concurrent_transcodes: run.map_or(1, |run| run.transcodes).max(1),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Run(args) => {
            logging::init(&args.state.log);
            run(&args).await
        }
        Command::Scan(args) => {
            logging::init(&args.state.log);
            scan_once(&args).await
        }
        Command::Pair(args) => pair(&args),
        Command::Devices(DevicesCommand::List(args)) => devices_list(&args),
        Command::Devices(DevicesCommand::Revoke { state, device }) => {
            devices_revoke(&state, &device)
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

async fn scan_once(args: &ScanArgs) -> Result<(), ServerError> {
    let config = config(&args.state, &args.music, None);
    let prepared = config.prepare()?;
    let (settle, threads) = (config.settle, config.audit_threads);
    let cancel = Arc::new(AtomicBool::new(false));
    let job = tokio::task::spawn_blocking(move || run_pass(&prepared, settle, threads, &cancel));
    match job.await {
        Ok(result) => result.map(|_| ()),
        Err(err) => Err(ServerError::ScanStopped(err.to_string())),
    }
}

fn pair(args: &PairArgs) -> Result<(), ServerError> {
    let name = args.network.name.clone().unwrap_or_else(host_name);
    let payload = begin_pairing(
        &args.state.state_dir,
        &name,
        args.network.bind,
        &args.public_url,
    )?;
    let qr = render_qr(&payload.to_link(), args.light_terminal)?;
    println!("Pair a phone with {}.\n", payload.host_name);
    println!("In Overtone on the phone, open Settings > Desktop companion and tap Scan QR code:\n");
    println!("{qr}\n");
    println!("Or enter the address and code by hand:");
    for url in &payload.urls {
        println!("  Address: {url}");
    }
    println!("  Code:    {}", payload.code);
    println!("\nThe code works once and expires in 5 minutes.");
    Ok(())
}

fn devices_list(args: &StateArgs) -> Result<(), ServerError> {
    let devices = list_devices(&args.state_dir)?;
    if devices.is_empty() {
        println!("No phone has paired yet. Run `overtone-server pair`.");
        return Ok(());
    }
    println!(
        "{:<38} {:<24} {:<17} {:<17} STATUS",
        "ID", "NAME", "PAIRED", "LAST SEEN"
    );
    for device in devices {
        println!(
            "{:<38} {:<24} {:<17} {:<17} {}",
            device.device_id,
            device.name,
            format_utc(device.created_at),
            device
                .last_seen_at
                .map_or_else(|| "never".to_owned(), format_utc),
            if device.revoked { "revoked" } else { "active" }
        );
    }
    Ok(())
}

fn devices_revoke(args: &StateArgs, selector: &str) -> Result<(), ServerError> {
    let device = revoke_device(&args.state_dir, selector)?;
    println!("Revoked {} ({}).", device.name, device.device_id);
    Ok(())
}

/// `YYYY-MM-DD HH:MM` in UTC, from Unix milliseconds.
fn format_utc(millis: i64) -> String {
    let secs = millis.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

async fn run(args: &RunArgs) -> Result<(), ServerError> {
    let config = config(&args.state, &args.music, Some(args));
    log::info!("overtone-server {} starting", env!("CARGO_PKG_VERSION"));
    if let Err(err) = overtone_core::ffmpeg::Ffmpeg::locate() {
        log::warn!(
            "ffmpeg is unavailable ({err}): compact AAC streaming and the decode fallback are off. \
             Install ffmpeg {} or newer and make sure it's on your PATH, or set {}",
            overtone_core::ffmpeg::MIN_MAJOR_VERSION,
            overtone_core::ffmpeg::ENV_VAR,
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
