use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::capture::{Resolution, Source};
use crate::lan::Lan;
use crate::stream::{Publisher, ViewerEvent};
use crate::web::{AccessCode, create_router};

/// The network and capture settings for one sharing session.
pub struct ServiceOptions {
    pub bind: Option<Ipv4Addr>,
    pub port: u16,
    pub resolution: Resolution,
    pub fps: u8,
    /// Custom video bitrate in bits per second.
    pub video_bitrate: Option<u32>,
    pub audio_enabled: bool,
    /// Audio bitrate in bits per second.
    pub audio_bitrate: u32,
    pub no_pin: bool,
    pub debug: bool,
    pub test_pattern: bool,
}

/// Share the selected source until interrupted or stopped in the desktop.
pub async fn serve(
    options: ServiceOptions,
    on_ready: impl FnOnce(SocketAddr, &str) -> Result<()>,
    on_viewer_event: impl Fn(ViewerEvent),
    interrupted: impl Future<Output = Result<()>>,
) -> Result<()> {
    let lan = Lan::resolve(options.bind)?;
    let code = if options.no_pin { AccessCode::disabled() } else { AccessCode::generate()? };
    let listener = TcpListener::bind((lan.address(), options.port))
        .await
        .context("Could not open the web port; choose another one with --port")?;
    let address = listener.local_addr()?;
    UdpSocket::bind(address).context("Could not open the media port; choose another one with --port")?;

    tokio::pin!(interrupted);
    let source = tokio::select! {
        biased;
        result = &mut interrupted => return result,
        opened = Source::open(options.test_pattern) => opened?,
    };
    let publisher = Arc::new(Publisher::new(
        address,
        options.resolution,
        options.audio_enabled && !options.test_pattern,
        options.audio_bitrate,
        options.debug,
    ));
    let router = create_router(lan, address, code.clone(), publisher.clone());
    let mut viewer_events = publisher.subscribe_viewer_events();
    let mut source_closed = false;
    let running = async {
        on_ready(address, code.as_str())?;
        let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>());

        tokio::select! {
            biased;
            result = &mut interrupted => result,
            closed = source.wait_closed() => {
                source_closed = closed.is_ok();
                closed
            },
            result = server => result.context("The web server stopped"),
            result = publisher.relay(&source, options.fps, options.video_bitrate) => result,
            result = forward_viewer_events(&mut viewer_events, &on_viewer_event) => result,
        }
    }.await;

    let publisher_stopped = publisher.stop().await.context("Could not close the browser connection");
    while let Ok(event) = viewer_events.try_recv() {
        on_viewer_event(event);
    }
    let source_stopped = if source_closed { Ok(()) } else { source.close().await };
    running.and(publisher_stopped).and(source_stopped)
}

async fn forward_viewer_events(
    events: &mut broadcast::Receiver<ViewerEvent>,
    on_event: &impl Fn(ViewerEvent),
) -> Result<()> {
    loop {
        match events.recv().await {
            Ok(event) => on_event(event),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return Ok(()),
        }
    }
}
