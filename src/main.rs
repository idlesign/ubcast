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
    #[arg(long, default_value = "1080p", value_parser = ["1080p", "720p"])]
    resolution: String,

    /// Maximum frames per second. Lower values leave more CPU for the desktop.
    #[arg(long, default_value_t = 15, value_parser = clap::value_parser!(u8).range(5..=30))]
    fps: u8,

    /// Share video only, without capturing desktop audio.
    #[arg(long)]
    no_audio: bool,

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
        audio_enabled: !options.no_audio,
        test_pattern: options.test_pattern,
    };

    serve(settings, write_startup_info, report_viewer_event, wait_for_stop()).await
}

fn write_startup_info(address: SocketAddr, pin: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "ubcast {VERSION}")?;
    writeln!(stdout, "Open in a browser: http://{address}/#{pin}")?;
    writeln!(stdout, "PIN: {pin}")?;
    stdout.flush()?;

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
