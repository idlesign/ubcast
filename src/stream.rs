use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Context;
use async_trait::async_trait;
use rtc::ice::mdns::MulticastDnsMode;
use rtc::rtp::packet::Packet;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind,
};
use rtc::sdp::description::media::MediaDescription;
use tokio::sync::{Mutex, Notify, broadcast, watch};
use tokio::time::timeout;
use webrtc::media_stream::MediaStreamTrack;
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::media_stream::track_local::static_rtp::TrackLocalStaticRTP;
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState,
    RTCPeerConnectionState, RTCSessionDescription, Registry, SettingEngineBuilder, register_default_interceptors,
};

use crate::capture::{Capture, Resolution, Source, start_desktop_audio};

const OFFER_TIMEOUT: Duration = Duration::from_secs(6);
const AUDIO_PACKET_INTERVAL: Duration = Duration::from_millis(20);
const AUDIO_SEND_DELAY: Duration = Duration::from_millis(20);
const AUDIO_REPORT_INTERVAL: Duration = Duration::from_secs(5);

/// Why a new browser viewer could not connect.
#[derive(Debug)]
pub enum OfferError {
    Invalid,
    Codec,
    Busy,
    Stopping,
    Transport,
}

/// The negotiated SDP and the handle the browser can later release.
pub struct Answer {
    pub sdp: String,
    pub viewer_id: u64,
}

/// Changes to the active WebRTC connection and the viewer's LAN address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerEvent {
    Connected(IpAddr),
    Disconnected(IpAddr),
}

/// Publishes the screen and optional playback audio to one browser over WebRTC.
pub struct Publisher {
    address: SocketAddr,
    resolution: Resolution,
    audio_enabled: bool,
    audio_bitrate: u32,
    debug: bool,
    stopping: AtomicBool,
    peer: Mutex<Option<Peer>>,
    output: ViewerOutput,
}

impl Publisher {
    /// Prepare the publisher. The UDP socket uses the same address and port as the web server.
    pub fn new(address: SocketAddr, resolution: Resolution, audio_enabled: bool, audio_bitrate: u32, debug: bool) -> Self {
        Self {
            address,
            resolution,
            audio_enabled,
            audio_bitrate,
            debug,
            stopping: AtomicBool::new(false),
            peer: Mutex::new(None),
            output: ViewerOutput::new(),
        }
    }

    /// Receive changes to established viewer connections.
    pub fn subscribe_viewer_events(&self) -> broadcast::Receiver<ViewerEvent> {
        self.output.events.subscribe()
    }

    /// Negotiate a receive-only browser connection, replacing the previous viewer.
    pub async fn answer(&self, sdp: String, address: IpAddr) -> Result<Answer, OfferError> {
        let (offer, accepts_audio) = check_offer(sdp)?;
        let mut peer = self.peer.try_lock().map_err(|_| OfferError::Busy)?;

        if self.stopping.load(Ordering::Acquire) {
            return Err(OfferError::Stopping);
        }
        self.output.clear(None);
        if let Some(previous) = peer.take() {
            previous.connection.close().await.map_err(|_| OfferError::Transport)?;
        }

        let viewer_id = getrandom::u64().map_err(|_| OfferError::Transport)?;
        let video_ssrc = getrandom::u32().map_err(|_| OfferError::Transport)?.max(1);
        let audio_ssrc = if self.audio_enabled && accepts_audio {
            let candidate = getrandom::u32().map_err(|_| OfferError::Transport)?.max(1);
            Some(if candidate == video_ssrc { candidate.wrapping_add(1).max(1) } else { candidate })
        } else {
            None
        };
        let (viewer, connection) = self.open_peer(viewer_id, address, video_ssrc, audio_ssrc).await
            .map_err(|_| OfferError::Transport)?;
        let active = peer.insert(Peer { viewer_id, connection });
        let result = timeout(OFFER_TIMEOUT, finish_signaling(active.connection.as_ref(), &viewer, offer)).await
            .unwrap_or(Err(OfferError::Transport));

        match result {
            Ok((answer, payload_types)) => {
                viewer.payload_types.set(payload_types).map_err(|_| OfferError::Transport)?;
                // The browser cannot establish the connection until it has received this answer.
                self.output.state.send_replace(ViewerState { viewer_id: Some(viewer_id), playback: None });
                Ok(Answer { sdp: answer, viewer_id })
            }
            Err(error) => {
                if let Some(active) = peer.take() {
                    // Preserve the negotiation failure even if cleanup also fails.
                    let _ = active.connection.close().await;
                }
                Err(error)
            }
        }
    }

    /// Encode media while a viewer is ready, keeping video running if audio is unavailable.
    pub async fn relay(&self, source: &Source, fps: u8, video_bitrate: Option<u32>) -> anyhow::Result<()> {
        let mut feed = ViewerFeed(self.output.state.subscribe());

        loop {
            let playback = feed.wait_for_viewer().await?;
            let mut capture = tokio::select! {
                biased;
                changed = feed.0.changed() => {
                    changed?;
                    continue;
                }
                started = source.start(self.resolution, fps, video_bitrate) => started?,
            };
            let result = tokio::select! {
                biased;
                changed = feed.0.changed() => changed.map(|()| true).context("Viewer feed closed"),
                finished = playback.forward(&mut capture) => finished.map(|()| false),
            };
            let stopped = capture.stop().await;
            stopped?;
            let viewer_changed = match result {
                Ok(changed) => changed,
                Err(error) => {
                    eprintln!("Capture interrupted: {error:#}. Waiting for the viewer to reconnect.");
                    self.close_viewer(playback.viewer_id).await
                        .context("Could not release the interrupted connection")?;
                    continue;
                }
            };

            if !viewer_changed {
                self.close_viewer(playback.viewer_id).await.context("Could not release the browser connection")?;
            }
        }
    }

    /// Wait until the viewer is released, replaced, or disconnected.
    pub async fn wait_for_viewer_end(&self, viewer_id: u64) {
        let mut state = self.output.state.subscribe();
        let _ = state.wait_for(|current| current.viewer_id != Some(viewer_id)).await;
    }

    /// Release a browser connection. A stale browser cannot stop a replacement viewer.
    pub async fn close_viewer(&self, viewer_id: u64) -> webrtc::error::Result<()> {
        let mut peer = self.peer.lock().await;

        if peer.as_ref().is_some_and(|active| active.viewer_id == viewer_id) {
            self.output.clear(Some(viewer_id));
            if let Some(active) = peer.take() {
                active.connection.close().await?;
            }
        }
        Ok(())
    }

    /// Stop accepting viewers and close the media socket.
    pub async fn stop(&self) -> webrtc::error::Result<()> {
        self.stopping.store(true, Ordering::Release);
        let mut peer = self.peer.lock().await;
        self.output.clear(None);

        if let Some(active) = peer.take() {
            active.connection.close().await?;
        }
        Ok(())
    }

    async fn open_peer(
        &self,
        viewer_id: u64,
        address: IpAddr,
        video_ssrc: u32,
        audio_ssrc: Option<u32>,
    ) -> webrtc::error::Result<(Arc<Viewer>, Box<dyn PeerConnection>)> {
        let video_codec = RTCRtpCodec {
            mime_type: "video/H264".into(),
            clock_rate: 90_000,
            sdp_fmtp_line: format!(
                "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={}",
                self.resolution.profile_level_id()
            ),
            ..Default::default()
        };
        let mut media = MediaEngine::default();
        let video = MediaTrack::create(
            &mut media,
            RtpCodecKind::Video,
            "screen",
            video_ssrc,
            video_codec,
            96,
        )?;
        let audio = if let Some(ssrc) = audio_ssrc {
            Some(MediaTrack::create(
                &mut media,
                RtpCodecKind::Audio,
                "desktop-audio",
                ssrc,
                RTCRtpCodec {
                    mime_type: "audio/opus".into(),
                    clock_rate: 48_000,
                    channels: 2,
                    sdp_fmtp_line: "minptime=10;sprop-stereo=1;useinbandfec=1".into(),
                    ..Default::default()
                },
                111,
            )?)
        } else {
            None
        };
        let registry = register_default_interceptors(Registry::new(), &mut media)?;
        let viewer = Arc::new(Viewer {
            viewer_id,
            address,
            video,
            audio,
            audio_bitrate: self.audio_bitrate,
            debug: self.debug,
            output: self.output.clone(),
            gathered: Notify::new(),
            payload_types: OnceLock::new(),
        });

        // The browser performs the connectivity checks. The publisher advertises only its LAN
        // address without contacting any STUN, TURN or multicast DNS server.
        let settings = SettingEngineBuilder::new()
            .with_lite(true)
            .with_multicast_dns_mode(MulticastDnsMode::Disabled)
            .with_include_loopback_candidate(self.address.ip().is_loopback())
            .build();
        let connection = PeerConnectionBuilder::new()
            .with_setting_engine(settings)
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .with_handler(viewer.clone())
            .with_udp_addrs(vec![self.address])
            .build()
            .await?;

        Ok((viewer, Box::new(connection)))
    }
}

struct Peer {
    viewer_id: u64,
    connection: Box<dyn PeerConnection>,
}

#[derive(Default)]
struct ViewerState {
    viewer_id: Option<u64>,
    playback: Option<Playback>,
}

#[derive(Clone)]
struct ViewerOutput {
    state: watch::Sender<ViewerState>,
    events: broadcast::Sender<ViewerEvent>,
}

impl ViewerOutput {
    fn new() -> Self {
        Self {
            state: watch::Sender::new(ViewerState::default()),
            events: broadcast::Sender::new(16),
        }
    }

    fn connect(&self, playback: Playback) {
        self.state.send_if_modified(|state| {
            if state.viewer_id != Some(playback.viewer_id) || state.playback.is_some() {
                return false;
            }
            let address = playback.address;
            state.playback = Some(playback);
            let _ = self.events.send(ViewerEvent::Connected(address));
            true
        });
    }

    fn clear(&self, expected: Option<u64>) {
        self.state.send_if_modified(|state| {
            if state.viewer_id.is_none() || expected.is_some_and(|viewer_id| state.viewer_id != Some(viewer_id)) {
                return false;
            }
            if let Some(playback) = state.playback.take() {
                let _ = self.events.send(ViewerEvent::Disconnected(playback.address));
            }
            *state = ViewerState::default();
            true
        });
    }
}

struct ViewerFeed(watch::Receiver<ViewerState>);

impl ViewerFeed {
    async fn wait_for_viewer(&mut self) -> Result<Playback, watch::error::RecvError> {
        loop {
            let playback = self.0.borrow_and_update().playback.clone();
            if let Some(playback) = playback {
                return Ok(playback);
            }
            self.0.changed().await?;
        }
    }
}

#[derive(Clone)]
struct Playback {
    viewer_id: u64,
    address: IpAddr,
    video: PlaybackTrack,
    audio: Option<PlaybackTrack>,
    audio_bitrate: u32,
}

impl Playback {
    async fn forward(&self, capture: &mut Capture) -> anyhow::Result<()> {
        let video = capture.forward(async |packet| self.video.send(packet).await);
        let Some(audio) = &self.audio else {
            return video.await;
        };
        tokio::pin!(video);

        // Keep the video running if the optional audio capture stops.
        tokio::select! {
            result = &mut video => result,
            _audio_stopped = audio.forward_audio(self.audio_bitrate) => video.await,
        }
    }
}

#[derive(Default)]
struct AudioTimestampNormalizer {
    origin: Option<(u16, u32)>,
}

impl AudioTimestampNormalizer {
    fn normalize(&mut self, packet: &mut Packet) {
        let sequence = packet.header.sequence_number;
        let (first_sequence, first_timestamp) = *self.origin.get_or_insert((sequence, packet.header.timestamp));
        // The pipeline fixes every Opus packet at 20 ms, or 960 ticks at 48 kHz.
        let packets = u32::from(sequence.wrapping_sub(first_sequence));
        packet.header.timestamp = first_timestamp.wrapping_add(packets * 960);
    }
}

#[derive(Default)]
struct AudioMetrics {
    last_sequence: Option<u16>,
    last_timestamp: Option<u32>,
    last_arrival: Option<Instant>,
    last_report: Option<Instant>,
    sequence_gaps: u32,
    timestamp_gaps: u32,
    arrival_gaps: u32,
    send_delays: u32,
    max_arrival_gap: Duration,
    max_send_delay: Duration,
}

impl AudioMetrics {
    fn record(&mut self, sequence: u16, timestamp: u32, started: Instant, send_delay: Duration) {
        if self.last_sequence.is_some_and(|last| sequence != last.wrapping_add(1)) {
            self.sequence_gaps += 1;
        }
        if self.last_timestamp.is_some_and(|last| timestamp.wrapping_sub(last) != 960) {
            self.timestamp_gaps += 1;
        }
        if let Some(last) = self.last_arrival {
            let arrival_gap = started.duration_since(last);
            if arrival_gap > AUDIO_PACKET_INTERVAL * 2 {
                self.arrival_gaps += 1;
                self.max_arrival_gap = self.max_arrival_gap.max(arrival_gap);
            }
        }
        if send_delay > AUDIO_SEND_DELAY {
            self.send_delays += 1;
        }
        self.max_send_delay = self.max_send_delay.max(send_delay);
        self.last_sequence = Some(sequence);
        self.last_timestamp = Some(timestamp);
        self.last_arrival = Some(started);

        let should_report = self.last_report.is_none_or(|last| started.duration_since(last) >= AUDIO_REPORT_INTERVAL);
        if should_report && (self.sequence_gaps > 0 || self.timestamp_gaps > 0 || self.arrival_gaps > 0 || self.send_delays > 0) {
            eprintln!(
                "Audio RTP: sequence gaps={}, timestamp gaps (not 20 ms)={}, arrival gaps (>40 ms)={}, max arrival gap={:.1} ms, send delays (>20 ms)={}, max send delay={:.1} ms",
                self.sequence_gaps,
                self.timestamp_gaps,
                self.arrival_gaps,
                self.max_arrival_gap.as_secs_f64() * 1000.0,
                self.send_delays,
                self.max_send_delay.as_secs_f64() * 1000.0,
            );
            self.sequence_gaps = 0;
            self.timestamp_gaps = 0;
            self.arrival_gaps = 0;
            self.send_delays = 0;
            self.max_arrival_gap = Duration::default();
            self.max_send_delay = Duration::default();
        }
        if should_report {
            self.last_report = Some(started);
        }
    }
}

#[derive(Clone)]
struct PlaybackTrack {
    media: MediaTrack,
    payload_type: u8,
    audio_metrics: Option<Arc<Mutex<AudioMetrics>>>,
}

impl PlaybackTrack {
    async fn send(&self, mut packet: Packet) -> bool {
        packet.header.payload_type = self.payload_type;
        packet.header.ssrc = self.media.ssrc;
        let sequence = packet.header.sequence_number;
        let timestamp = packet.header.timestamp;
        let started = Instant::now();
        let sent = self.media.track.write_rtp(packet).await.is_ok();
        if let Some(metrics) = &self.audio_metrics {
            metrics.lock().await.record(sequence, timestamp, started, started.elapsed());
        }
        sent
    }

    async fn forward_audio(&self, bitrate: u32) -> anyhow::Result<()> {
        let mut capture = start_desktop_audio(bitrate).await?;
        let mut timestamps = AudioTimestampNormalizer::default();
        let result = capture.forward(async |mut packet| {
            timestamps.normalize(&mut packet);
            self.send(packet).await
        }).await;
        let stopped = capture.stop().await;
        result.and(stopped)
    }
}

#[derive(Clone)]
struct MediaTrack {
    ssrc: u32,
    track: Arc<TrackLocalStaticRTP>,
    is_audio: bool,
}

impl MediaTrack {
    fn create(
        engine: &mut MediaEngine,
        kind: RtpCodecKind,
        id: &str,
        ssrc: u32,
        codec: RTCRtpCodec,
        payload_type: u8,
    ) -> webrtc::error::Result<Self> {
        engine.register_codec(RTCRtpCodecParameters {
            rtp_codec: codec.clone(),
            payload_type,
            ..Default::default()
        }, kind)?;

        // The tracks share an SDP stream ID and RTCP CNAME so browsers can synchronize them.
        let track = Arc::new(TrackLocalStaticRTP::new(MediaStreamTrack::new(
            "ubcast".into(),
            id.into(),
            "ubcast".into(),
            kind,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(ssrc),
                    ..Default::default()
                },
                codec,
                ..Default::default()
            }],
        )));
        Ok(Self { ssrc, track, is_audio: kind == RtpCodecKind::Audio })
    }

    fn prepare_playback(&self, payload_type: u8, debug: bool) -> PlaybackTrack {
        PlaybackTrack {
            media: self.clone(),
            payload_type,
            audio_metrics: (self.is_audio && debug).then(|| Arc::new(Mutex::new(AudioMetrics::default()))),
        }
    }
}

struct PayloadTypes {
    video: u8,
    audio: Option<u8>,
}

struct Viewer {
    viewer_id: u64,
    address: IpAddr,
    video: MediaTrack,
    audio: Option<MediaTrack>,
    audio_bitrate: u32,
    debug: bool,
    output: ViewerOutput,
    gathered: Notify,
    payload_types: OnceLock<PayloadTypes>,
}

#[async_trait]
impl PeerConnectionEventHandler for Viewer {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathered.notify_one();
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        match state {
            RTCPeerConnectionState::Connected => {
                if let Some(payload_types) = self.payload_types.get() {
                    self.output.connect(Playback {
                        viewer_id: self.viewer_id,
                        address: self.address,
                        video: self.video.prepare_playback(payload_types.video, self.debug),
                        audio: self.audio.as_ref().zip(payload_types.audio)
                            .map(|(track, payload_type)| track.prepare_playback(payload_type, self.debug)),
                        audio_bitrate: self.audio_bitrate,
                    });
                }
            }
            RTCPeerConnectionState::Disconnected | RTCPeerConnectionState::Failed
            | RTCPeerConnectionState::Closed => {
                self.output.clear(Some(self.viewer_id));
            }
            _ => {}
        }
    }
}

fn check_offer(sdp: String) -> Result<(RTCSessionDescription, bool), OfferError> {
    let offer = RTCSessionDescription::offer(sdp).map_err(|_| OfferError::Invalid)?;
    let parsed = offer.unmarshal().map_err(|_| OfferError::Invalid)?;
    let (video, audio) = match parsed.media_descriptions.as_slice() {
        [video] => (video, None),
        [video, audio] if audio.media_name.media == "audio" && is_recv_only(audio) => (video, Some(audio)),
        _ => return Err(OfferError::Invalid),
    };
    if video.media_name.media != "video" || !is_recv_only(video) {
        return Err(OfferError::Invalid);
    }
    if find_payload_type(video, "H264").is_none() {
        return Err(OfferError::Codec);
    }
    let accepts_audio = audio.is_some_and(|audio| {
        (audio.media_name.port.value > 0 || audio.has_attribute("bundle-only"))
            && audio.codecs().values().any(|codec| codec.name.eq_ignore_ascii_case("opus")
                && codec.clock_rate == 48_000 && codec.encoding_parameters == "2")
    });
    Ok((offer, accepts_audio))
}

fn is_recv_only(media: &MediaDescription) -> bool {
    media.has_attribute("recvonly") && !media.has_attribute("sendrecv")
        && !media.has_attribute("sendonly") && !media.has_attribute("inactive")
}

fn find_payload_type(media: &MediaDescription, name: &str) -> Option<u8> {
    media.codecs().values().find(|codec| codec.name.eq_ignore_ascii_case(name))
        .map(|codec| codec.payload_type)
}

async fn finish_signaling(
    connection: &dyn PeerConnection,
    viewer: &Viewer,
    offer: RTCSessionDescription,
) -> Result<(String, PayloadTypes), OfferError> {
    connection.add_track(viewer.video.track.clone()).await.map_err(|_| OfferError::Transport)?;
    if let Some(audio) = &viewer.audio {
        connection.add_track(audio.track.clone()).await.map_err(|_| OfferError::Transport)?;
    }
    connection.set_remote_description(offer).await.map_err(|_| OfferError::Invalid)?;
    let answer = connection.create_answer(None).await.map_err(|_| OfferError::Codec)?;
    let media = answer.unmarshal().map_err(|_| OfferError::Transport)?;
    let video = media.media_descriptions.first()
        .filter(|video| video.media_name.port.value > 0 && video.has_attribute("sendonly"))
        .and_then(|video| find_payload_type(video, "H264"))
        .ok_or(OfferError::Codec)?;
    let audio = media.media_descriptions.get(1)
        .filter(|audio| audio.media_name.port.value > 0 && audio.has_attribute("sendonly"))
        .and_then(|audio| find_payload_type(audio, "opus"));
    connection.set_local_description(answer).await.map_err(|_| OfferError::Transport)?;
    viewer.gathered.notified().await;
    let answer = connection.local_description().await.ok_or(OfferError::Transport)?;
    Ok((answer.sdp, PayloadTypes { video, audio }))
}
