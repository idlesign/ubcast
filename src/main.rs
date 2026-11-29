use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;
use tokio::signal::unix::{SignalKind, signal};

use ubcast::VERSION;
use ubcast::capture::Resolution;
use ubcast::service::{ServiceOptions, serve};
use ubcast::stream::ViewerEvent;

#[derive(Parser)]
#[command(version = VERSION, about)]
struct Options {
    /// Local IPv4 address to listen on (defaults to an active LAN interface).
    #[arg(long)]
    bind: Option<Ipv4Addr>,

    /// Port for the web page (TCP) and media (UDP).
    #[arg(long, default_value_t = 8081)]
    port: u16,

    /// Video size.
    #[arg(long, default_value = "720p", value_parser = ["1080p", "720p"])]
    resolution: String,

    /// Maximum frames per second. Lower values leave more CPU for the desktop.
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u8).range(5..=30))]
    fps: u8,

    /// Video bitrate in kbit/s (defaults to 4000 for 1080p or 3000 for 720p).
    #[arg(long, value_parser = clap::value_parser!(u32).range(500..=50_000))]
    vrate: Option<u32>,

    /// Audio bitrate in kbit/s.
    #[arg(long, default_value_t = 96, value_parser = clap::value_parser!(u32).range(16..=512))]
    arate: u32,

    /// Share video only, without capturing desktop audio.
    #[arg(long)]
    no_audio: bool,

    /// Disable PIN validation and connect viewers automatically (trusted networks only).
    #[arg(long)]
    no_pin: bool,

    /// Enable diagnostic reports.
    #[arg(long)]
    debug: bool,

    /// Share a silent test pattern instead of capturing the desktop.
    #[arg(long)]
    test_pattern: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Options::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ubcast: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(options: Options) -> Result<()> {
    let resolution = if options.resolution == "720p" {
        Resolution::Hd
    } else {
        Resolution::FullHd
    };
    let settings = ServiceOptions {
        bind: options.bind,
        port: options.port,
        resolution,
        fps: options.fps,
        video_bitrate: options.vrate.map(|bitrate| bitrate * 1000),
        audio_enabled: !options.no_audio,
        audio_bitrate: options.arate * 1000,
        no_pin: options.no_pin,
        debug: options.debug,
        test_pattern: options.test_pattern,
    };

    serve(
        settings,
        move |address, pin| write_startup_info(address, pin, &options),
        report_viewer_event,
        wait_for_stop(),
    ).await
}

fn write_startup_info(address: SocketAddr, pin: &str, options: &Options) -> Result<()> {
    let default_vrate = if options.resolution == "720p" { 3000 } else { 4000 };
    let vrate = options.vrate.unwrap_or(default_vrate);
    let audio = if options.no_audio { "disabled" } else { "enabled" };
    let source = if options.test_pattern { "test-pattern" } else { "desktop" };
    let pin_mode = if options.no_pin { "disabled" } else { "enabled" };
    let debug = if options.debug { "enabled" } else { "disabled" };
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "ubcast {VERSION}")?;
    writeln!(
        stdout,
        "Settings: resolution={}, fps={}, vrate={} kbit/s, arate={} kbit/s, audio={}, source={}, pin={}, debug={}",
        options.resolution, options.fps, vrate, options.arate, audio, source, pin_mode, debug,
    )?;
    if options.no_pin {
        writeln!(stdout, "Open in a browser: http://{address}/")?;
    } else {
        writeln!(stdout, "Open in a browser: http://{address}/#{pin}")?;
        writeln!(stdout, "PIN: {pin}")?;
    }
    stdout.flush()?;

    if options.no_pin {
        eprintln!("PIN validation is disabled; anyone on the selected local network can connect.");
    }
    eprintln!("Waiting for a viewer in the local network. Press Ctrl+C to stop.");
    Ok(())
}

fn report_viewer_event(event: ViewerEvent) {
    match event {
        ViewerEvent::Connected(address) => eprintln!("Viewer connected: {address}"),
        ViewerEvent::Disconnected(address) => eprintln!("Viewer disconnected: {address}"),
    }
}

async fn wait_for_stop() -> Result<()> {
    let mut terminate = signal(SignalKind::terminate()).context("Could not register a shutdown handler")?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result.context("Could not handle Ctrl+C"),
        _ = terminate.recv() => Ok(()),
    }
}
