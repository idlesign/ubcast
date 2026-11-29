use std::env;
use std::future::pending;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use ashpd::desktop::Session;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use command_fds::{CommandFdExt, FdMapping};
use futures_util::{StreamExt, pin_mut};
use rtc::rtp::packet::Packet;
use rtc::shared::marshal::Unmarshal;
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::time::timeout;

const PIPEWIRE_CHILD_FD: i32 = 3;
const RTP_MTU: usize = 1100;
const VIDEO_START_TIMEOUT: Duration = Duration::from_secs(10);
const VIDEO_PACKET_TIMEOUT: Duration = Duration::from_secs(3);
const AUDIO_PACKET_TIMEOUT: Duration = Duration::from_secs(5);

/// The encoded frame size. Smaller sources and non-16:9 screens are letterboxed as needed.
#[derive(Clone, Copy)]
pub enum Resolution {
    FullHd,
    Hd,
}

impl Resolution {
    /// Return the H.264 Constrained Baseline profile and level for the requested size.
    pub fn profile_level_id(self) -> &'static str {
        match self {
            Self::FullHd => "42e028",
            Self::Hd => "42e01f",
        }
    }

    fn settings(self) -> (u32, u32, u32) {
        match self {
            Self::FullHd => (1920, 1080, 4_000_000),
            Self::Hd => (1280, 720, 3_000_000),
        }
    }
}

/// The selected local screen or test source. No encoder is running while it is idle.
pub struct Source(SourceKind);

enum SourceKind {
    Wayland(PortalSource),
    X11,
    TestPattern,
}

impl Source {
    /// Choose the local screen, asking the Wayland portal for permission when needed.
    pub async fn open(test_pattern: bool) -> Result<Self> {
        if test_pattern {
            return Ok(Self(SourceKind::TestPattern));
        }

        let is_wayland = match env::var("XDG_SESSION_TYPE").as_deref() {
            Ok("wayland") => true,
            Ok("x11") => false,
            _ => env::var_os("WAYLAND_DISPLAY").is_some(),
        };
        if is_wayland {
            let portal = PortalSource::open().await.context("Could not start Wayland screen sharing")?;
            return Ok(Self(SourceKind::Wayland(portal)));
        }
        if env::var_os("DISPLAY").is_some() {
            return Ok(Self(SourceKind::X11));
        }

        bail!("Run ubcast from a graphical Wayland or X11 session, or use --test-pattern")
    }

    /// Start a lower-priority encoder for a connected viewer, optionally with a custom bitrate.
    pub async fn start(&self, resolution: Resolution, fps: u8, custom_bitrate: Option<u32>) -> Result<Capture> {
        ensure!(fps > 0, "The capture frame rate must be positive");

        let use_vaapi = matches!(&self.0, SourceKind::Wayland(_)) && has_vaapi().await;
        if use_vaapi {
            eprintln!("Using VA-API H.264 encoding with DMABuf capture.");
        }
        let mut command = create_encoder(true);
        match &self.0 {
            SourceKind::Wayland(portal) => {
                command.args([
                    "pipewiresrc", "do-timestamp=true", "keepalive-time=100", "on-disconnect=error",
                ])
                    .arg(format!("fd={PIPEWIRE_CHILD_FD}"))
                    .arg(&portal.target);
                if use_vaapi {
                    // VA-API can convert DMABuf directly, avoiding Mutter's broken SHM direct-scanout path.
                    command.args(["!", "video/x-raw(memory:DMABuf)"]);
                }
                command
                    .fd_mappings(vec![FdMapping {
                        parent_fd: portal.open_remote().await?,
                        child_fd: PIPEWIRE_CHILD_FD,
                    }])
                    .context("Could not hand the PipeWire connection to GStreamer")?;
            }
            SourceKind::X11 => {
                command.args(["ximagesrc", "show-pointer=true", "use-damage=false", "do-timestamp=true", "!"])
                    .arg(format!("video/x-raw,framerate={fps}/1"));
            }
            SourceKind::TestPattern => {
                command.args(["videotestsrc", "is-live=true", "pattern=smpte", "!"])
                    .arg(format!("video/x-raw,framerate={fps}/1"));
            }
        }

        let (width, height, default_bitrate) = resolution.settings();
        let bitrate = custom_bitrate.unwrap_or(default_bitrate);
        // Two-second GOPs limit large bursts while retaining reasonably fast recovery.
        let keyframe_interval = u16::from(fps) * 2;
        command.args([
            "!", "queue", "max-size-buffers=2", "max-size-bytes=0", "max-size-time=0", "leaky=downstream",
        ])
            .args(["!", "videorate", "drop-only=true"])
            .arg(format!("max-rate={fps}"));
        if matches!(&self.0, SourceKind::X11) {
            // Scaling the smaller I420 planes costs less than scaling X11's packed RGB.
            command.args([
                "!", "videoconvert", "!", "video/x-raw,format=I420",
                "!", "videoscale", "add-borders=true",
            ]);
        } else if use_vaapi {
            command.args(["!", "vapostproc", "add-borders=true", "disable-passthrough=true"]);
        } else {
            command.args(["!", "videoconvertscale", "add-borders=true"]);
        }
        let format = if use_vaapi { "NV12" } else { "I420" };
        command.arg("!")
            .arg(format!(
                "video/x-raw,format={format},width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1"
            ));
        if use_vaapi {
            command.args(["!", "vah264enc", "rate-control=cbr", "target-usage=7"])
                .arg(format!("key-int-max={keyframe_interval}"))
                .arg(format!("bitrate={}", bitrate.div_ceil(1000)));
        } else {
            command.args([
                "!", "openh264enc", "usage-type=screen", "complexity=low", "rate-control=bitrate",
                "multi-thread=2",
            ])
                .arg(format!("gop-size={keyframe_interval}"))
                .arg(format!("bitrate={bitrate}"));
        }
        command
            .args([
                "!", "video/x-h264,profile=constrained-baseline",
                "!", "rtph264pay", "config-interval=-1", "pt=96", "aggregate-mode=none",
            ]);

        Capture::spawn(command, CaptureKind::Video)
    }

    /// Wait until the user revokes capture in the Wayland desktop.
    pub async fn wait_closed(&self) -> Result<()> {
        if let SourceKind::Wayland(portal) = &self.0 {
            let events = portal.session.receive_closed().await
                .context("Could not watch the screen sharing session")?;
            pin_mut!(events);
            events.next().await;
        } else {
            pending::<()>().await;
        }
        Ok(())
    }

    /// Release the screen-share grant when the service is stopped.
    pub async fn close(self) -> Result<()> {
        if let SourceKind::Wayland(portal) = self.0 {
            close_portal(portal.session).await?;
        }
        Ok(())
    }
}

/// Capture the default PipeWire playback monitor without opening an input device.
pub(crate) async fn start_desktop_audio(bitrate: u32) -> Result<Capture> {
    let mut command = create_encoder(false);
    if let Some(monitor) = find_pulse_monitor().await {
        eprintln!("Using PulseAudio-compatible desktop audio capture.");
        command.args(["pulsesrc", "client-name=ubcast", "buffer-time=100000"])
            .arg(format!("device={monitor}"));
    } else {
        // Keep the selected playback monitor for the lifetime of this capture.
        command.args([
            "pipewiresrc", "client-name=ubcast", "on-disconnect=error",
            "stream-properties=props,media.type=Audio,stream.capture.sink=true,node.dont-reconnect=true,node.dont-move=true",
        ]);
    }
    command.stderr(Stdio::null()).args([
        "!", "audio/x-raw,format=S16LE,rate=48000,channels=2",
        "!", "audiobuffersplit", "output-buffer-duration=1/50",
        "!", "opusenc", "complexity=5", "frame-size=20", "max-payload-size=1000", "perfect-timestamp=true",
    ]);
    command.arg(format!("bitrate={bitrate}"))
        .args(["!", "rtpopuspay", "min-ptime=20000000", "max-ptime=20000000"]);

    Capture::spawn(command, CaptureKind::Audio)
}

async fn find_pulse_monitor() -> Option<String> {
    let available = Command::new("gst-inspect-1.0")
        .args(["--exists", "pulsesrc"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status().await.ok()?.success();
    if !available {
        return None;
    }
    let output = Command::new("pactl")
        .arg("get-default-sink")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    let sink = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    if sink.is_empty() {
        return None;
    }
    Some(format!("{sink}.monitor"))
}

async fn has_vaapi() -> bool {
    for element in ["vapostproc", "vah264enc"] {
        let found = Command::new("gst-inspect-1.0")
            .args(["--exists", element])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status().await;
        if !found.is_ok_and(|status| status.success()) {
            return false;
        }
    }
    true
}

fn create_encoder(low_priority: bool) -> Command {
    let mut command = if low_priority {
        let mut encoder = Command::new("nice");
        encoder.args(["-n", "5", "gst-launch-1.0"]);
        encoder
    } else {
        Command::new("gst-launch-1.0")
    };
    command
        .args(["-q", "--no-fault", "--no-position"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    command
}

#[derive(Clone, Copy)]
enum CaptureKind {
    Video,
    Audio,
}

/// An active GStreamer encoder for one media track.
pub struct Capture {
    kind: CaptureKind,
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Capture {
    fn spawn(mut command: Command, kind: CaptureKind) -> Result<Self> {
        command.arg(format!("mtu={RTP_MTU}"))
            .args(["!", "rtpstreampay", "!", "fdsink", "fd=1", "sync=false", "enable-last-sample=false"]);
        let mut child = command.spawn().context("Could not start the GStreamer process")?;
        let output = child.stdout.take().context("GStreamer did not open its output pipe")?;
        Ok(Self { kind, child, output: BufReader::new(output) })
    }

    /// Forward RTP from the first packet until the viewer stops accepting it.
    pub async fn forward(&mut self, mut send_packet: impl AsyncFnMut(Packet) -> bool) -> Result<()> {
        let (label, mut deadline) = match self.kind {
            CaptureKind::Video => ("video", Some(VIDEO_START_TIMEOUT)),
            CaptureKind::Audio => ("audio", Some(AUDIO_PACKET_TIMEOUT)),
        };
        loop {
            let read = read_packet(&mut self.output);
            let packet = if let Some(limit) = deadline {
                timeout(limit, read).await.with_context(|| {
                    format!("No {label} received from GStreamer within {} seconds", limit.as_secs())
                })?
            } else {
                read.await
            }.with_context(|| format!("Could not read {label} from GStreamer"))?;

            if !send_packet(packet).await {
                return Ok(());
            }
            if matches!(self.kind, CaptureKind::Video) {
                // PipeWire keepalives and the other sources must continue even on a stationary desktop.
                deadline = Some(VIDEO_PACKET_TIMEOUT);
            }
        }
    }

    /// Stop capturing and reap the encoder process.
    pub async fn stop(&mut self) -> Result<()> {
        self.child.kill().await.context("Could not stop GStreamer")
    }
}

async fn read_packet(output: &mut BufReader<ChildStdout>) -> Result<Packet> {
    // rtpstreampay writes RFC 4571 framing: a two-byte length followed by the RTP packet.
    let packet_length = usize::from(output.read_u16().await
        .context("GStreamer stopped producing RTP; see its diagnostic output")?);
    ensure!((12..=RTP_MTU).contains(&packet_length), "GStreamer sent an invalid RTP packet length");
    let mut buffer = [0; RTP_MTU];
    output.read_exact(&mut buffer[..packet_length]).await.context("Incomplete RTP packet")?;
    Packet::unmarshal(&mut &buffer[..packet_length]).context("Invalid RTP packet from GStreamer")
}

async fn close_portal(session: Session<Screencast>) -> Result<()> {
    timeout(Duration::from_secs(2), session.close()).await
        .context("Timed out closing the screen sharing session")?
        .context("Could not close the screen sharing session")
}

struct PortalSource {
    portal: Screencast,
    session: Session<Screencast>,
    target: String,
}

impl PortalSource {
    async fn open() -> Result<Self> {
        let portal = Screencast::new().await?;
        let session = portal.create_session(Default::default()).await?;
        let result = Self::select(&portal, &session).await;

        match result {
            Ok(target) => Ok(Self { portal, session, target }),
            Err(error) => {
                // A denied selection may already have closed the session.
                let _ = close_portal(session).await;
                Err(error)
            }
        }
    }

    async fn select(portal: &Screencast, session: &Session<Screencast>) -> Result<String> {
        let sources = portal.available_source_types().await? & (SourceType::MONITOR | SourceType::WINDOW);
        ensure!(!sources.is_empty(), "The desktop portal offers no screen or window capture");
        let mut options = SelectSourcesOptions::default().set_sources(sources).set_multiple(false);
        if portal.available_cursor_modes().await?.contains(CursorMode::EMBEDDED) {
            options = options.set_cursor_mode(CursorMode::EMBEDDED);
        }

        portal.select_sources(session, options).await?.response()?;
        let streams = portal.start(session, None, Default::default()).await?.response()?;
        let stream = streams.streams().first().context("No screen or window was selected")?;
        Ok(if let Some(serial) = stream.pipewire_serial() {
            format!("target-object={serial}")
        } else {
            format!("path={}", stream.pipe_wire_node_id())
        })
    }

    async fn open_remote(&self) -> Result<OwnedFd> {
        self.portal.open_pipe_wire_remote(&self.session, Default::default()).await
            .context("Could not open the PipeWire connection")
    }
}
