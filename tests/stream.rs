use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use rtc::ice::mdns::MulticastDnsMode;
use rtc::peer_connection::RTCPeerConnectionBuilder;
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::rtp_transceiver::rtp_sender::RtpCodecKind;
use rtc::sdp::description::session::SessionDescription;
use tokio::sync::{Notify, broadcast};
use tokio::time::timeout;
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState,
    SettingEngineBuilder,
};

use ubcast::capture::Resolution;
use ubcast::stream::{OfferError, Publisher, ViewerEvent};

const VIEWER_ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn offers_opus_and_h264_in_one_media_stream() -> Result<()> {
    let offer = create_offer(true)?;

    let answer = get_answer(offer, true).await?;

    let [video, audio] = answer.media_descriptions.as_slice() else {
        return Err(anyhow!("Expected two media sections in the answer"));
    };
    assert_eq!(video.media_name.media, "video");
    assert_eq!(audio.media_name.media, "audio");
    assert!(video.has_attribute("sendonly") && audio.has_attribute("sendonly"));
    assert!(audio.codecs().values().any(|codec| codec.name.eq_ignore_ascii_case("opus")
        && codec.clock_rate == 48_000 && codec.encoding_parameters == "2"));
    assert_eq!(video.attribute("msid").flatten(), Some("ubcast screen"));
    assert_eq!(audio.attribute("msid").flatten(), Some("ubcast desktop-audio"));
    Ok(())
}

#[tokio::test]
async fn keeps_video_when_audio_is_disabled_or_unsupported() -> Result<()> {
    let offer = create_offer(true)?;
    let without_opus = offer.replace("opus/48000/2", "unsupported/48000/2");
    let cases = [(offer, false), (without_opus, true)];

    for (offer, audio_enabled) in cases {
        let answer = get_answer(offer, audio_enabled).await?;

        let [video, audio] = answer.media_descriptions.as_slice() else {
            return Err(anyhow!("The answer must address both offered media sections"));
        };
        assert!(video.has_attribute("sendonly") && video.media_name.port.value > 0);
        assert_eq!(audio.media_name.media, "audio");
        assert_eq!(audio.media_name.port.value, 0);
    }
    Ok(())
}

#[tokio::test]
async fn keeps_video_when_the_viewer_only_offers_video() -> Result<()> {
    let offer = create_offer(false)?;

    let answer = get_answer(offer, true).await?;

    let [video] = answer.media_descriptions.as_slice() else {
        return Err(anyhow!("Expected a video-only answer"));
    };
    assert!(video.has_attribute("sendonly"));
    assert!(video.codecs().values().any(|codec| codec.name.eq_ignore_ascii_case("H264")));
    Ok(())
}

#[tokio::test]
async fn rejects_an_offer_to_send_audio_back_to_the_publisher() -> Result<()> {
    let mut offer = create_offer(true)?;
    let direction = offer.rfind("a=recvonly").context("The offer has no audio direction")?;
    offer.replace_range(direction..direction + "a=recvonly".len(), "a=sendrecv");
    let publisher = create_publisher(true);

    let result = publisher.answer(offer, VIEWER_ADDRESS).await;
    publisher.stop().await?;

    assert!(matches!(result, Err(OfferError::Invalid)));
    Ok(())
}

#[tokio::test]
async fn reports_only_established_connections_and_releases_them_once() -> Result<()> {
    let publisher = create_publisher(false);
    let mut events = publisher.subscribe_viewer_events();
    let mut media = MediaEngine::default();
    media.register_default_codecs()?;
    let gathering = Arc::new(ViewerIce::default());
    let settings = SettingEngineBuilder::new()
        .with_multicast_dns_mode(MulticastDnsMode::Disabled)
        .with_include_loopback_candidate(true)
        .build();
    let viewer = PeerConnectionBuilder::new()
        .with_media_engine(media)
        .with_setting_engine(settings)
        .with_handler(gathering.clone())
        .with_udp_addrs(vec![SocketAddr::new(VIEWER_ADDRESS, 0)])
        .build()
        .await?;
    viewer.add_transceiver_from_kind(RtpCodecKind::Video, None).await?;
    viewer.set_local_description(viewer.create_offer(None).await?).await?;
    timeout(HANDSHAKE_TIMEOUT, gathering.complete.notified()).await?;
    let offer = viewer.local_description().await.context("No viewer offer")?;

    let answer = publisher.answer(offer.sdp, VIEWER_ADDRESS).await
        .map_err(|error| anyhow!("Negotiation failed: {error:?}"))?;
    assert!(matches!(events.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
    viewer.set_remote_description(RTCSessionDescription::answer(answer.sdp)?).await?;
    let connected = timeout(HANDSHAKE_TIMEOUT, events.recv()).await??;
    let ended = publisher.wait_for_viewer_end(answer.viewer_id);
    tokio::pin!(ended);

    publisher.close_viewer(answer.viewer_id.wrapping_add(1)).await?;
    assert!(matches!(events.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
    assert!(futures_util::poll!(ended.as_mut()).is_pending());
    publisher.close_viewer(answer.viewer_id).await?;
    timeout(HANDSHAKE_TIMEOUT, ended).await?;
    let disconnected = timeout(HANDSHAKE_TIMEOUT, events.recv()).await??;
    publisher.stop().await?;
    viewer.close().await?;

    assert_eq!(connected, ViewerEvent::Connected(VIEWER_ADDRESS));
    assert_eq!(disconnected, ViewerEvent::Disconnected(VIEWER_ADDRESS));
    assert!(matches!(events.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
    Ok(())
}

#[derive(Default)]
struct ViewerIce {
    complete: Notify,
}

#[async_trait]
impl PeerConnectionEventHandler for ViewerIce {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.complete.notify_one();
        }
    }
}

fn create_offer(with_audio: bool) -> Result<String> {
    let mut engine = MediaEngine::default();
    engine.register_default_codecs()?;
    let mut viewer = RTCPeerConnectionBuilder::new().with_media_engine(engine).build(Instant::now())?;
    viewer.add_transceiver_from_kind(RtpCodecKind::Video, None)?;
    if with_audio {
        viewer.add_transceiver_from_kind(RtpCodecKind::Audio, None)?;
    }
    Ok(viewer.create_offer(None)?.sdp)
}

fn create_publisher(audio_enabled: bool) -> Publisher {
    Publisher::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), Resolution::FullHd, audio_enabled, 96_000, false)
}

async fn get_answer(offer: String, audio_enabled: bool) -> Result<SessionDescription> {
    let publisher = create_publisher(audio_enabled);
    let result = publisher.answer(offer, VIEWER_ADDRESS).await;
    publisher.stop().await?;
    let answer = result.map_err(|error| anyhow!("Negotiation failed: {error:?}"))?;
    Ok(RTCSessionDescription::answer(answer.sdp)?.unmarshal()?)
}
