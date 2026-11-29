use std::net::{Ipv4Addr, SocketAddr};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use tower::ServiceExt;

use ubcast::VERSION;
use ubcast::capture::Resolution;
use ubcast::lan::Lan;
use ubcast::stream::Publisher;
use ubcast::web::{AccessCode, create_router};

const HOST: &str = "127.0.0.1:8081";

#[tokio::test]
async fn serves_current_viewer_controls_without_caching() -> Result<()> {
    let (router, _) = create_test_app()?;
    let request = Request::get("/").header(header::HOST, HOST).body(Body::empty())?;

    let response = send_request(router, request, "127.0.0.1:3000").await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
    let body = to_bytes(response.into_body(), 16 * 1024).await?;
    let html = std::str::from_utf8(&body)?;
    assert!(html.contains("<html lang=\"en\">"));
    assert!(html.contains("data-auto-connect=\"false\""));
    assert!(html.contains("id=\"sound\""));
    assert!(html.contains("id=\"fullscreen\""));
    assert!(html.contains("id=\"stop-watching\""));
    Ok(())
}

#[tokio::test]
async fn serves_the_landing_icon_for_the_viewer_and_tab() -> Result<()> {
    let (router, _) = create_test_app()?;
    let viewer = Request::get("/").header(header::HOST, HOST).body(Body::empty())?;
    let favicon = Request::get("/favicon.svg").header(header::HOST, HOST).body(Body::empty())?;

    let page = send_request(router.clone(), viewer, "127.0.0.1:3000").await?;
    let icon = send_request(router, favicon, "127.0.0.1:3000").await?;

    assert_eq!(page.status(), StatusCode::OK);
    let policy = page.headers()[header::CONTENT_SECURITY_POLICY].to_str()?;
    assert!(policy.split(';').any(|directive| directive.trim() == "img-src 'self'"));
    let html = to_bytes(page.into_body(), 16 * 1024).await?;
    let html = std::str::from_utf8(&html)?;
    assert!(html.contains("<link rel=\"icon\" href=\"/favicon.svg\""));
    assert!(html.contains("<img src=\"/favicon.svg\""));

    assert_eq!(icon.status(), StatusCode::OK);
    assert_eq!(icon.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(to_bytes(icon.into_body(), 1024).await?.as_ref(), include_bytes!("../docs/ubcast.svg"));
    Ok(())
}

#[tokio::test]
async fn displays_the_same_build_version_in_cli_and_viewer() -> Result<()> {
    let (router, _) = create_test_app()?;
    let request = Request::get("/").header(header::HOST, HOST).body(Body::empty())?;
    let prefix = concat!(env!("CARGO_PKG_VERSION"), "-");
    let timestamp = VERSION.strip_prefix(prefix).context("Missing package version")?;

    let cli = Command::new(env!("CARGO_BIN_EXE_ubcast")).arg("--version").output()?;
    let response = send_request(router, request, "127.0.0.1:3000").await?;
    let html = to_bytes(response.into_body(), 16 * 1024).await?;

    assert_eq!(timestamp.len(), 10);
    assert!(timestamp.bytes().all(|digit| digit.is_ascii_digit()));
    assert!(cli.status.success());
    assert_eq!(String::from_utf8(cli.stdout)?.trim(), format!("ubcast {VERSION}"));
    assert!(std::str::from_utf8(&html)?.contains(&format!(">ubcast {VERSION}<")));
    Ok(())
}

#[tokio::test]
async fn rejects_peers_outside_the_selected_network() -> Result<()> {
    let (router, _) = create_test_app()?;
    let request = Request::get("/").header(header::HOST, HOST).body(Body::empty())?;

    let response = send_request(router, request, "192.168.1.50:3000").await?;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    Ok(())
}

#[tokio::test]
async fn rejects_a_host_other_than_the_served_address() -> Result<()> {
    let (router, _) = create_test_app()?;
    let request = Request::get("/")
        .header(header::HOST, "unexpected.example:8081")
        .body(Body::empty())?;

    let response = send_request(router, request, "127.0.0.1:3000").await?;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn rejects_an_offer_without_the_current_code() -> Result<()> {
    let (router, _) = create_test_app()?;
    let request = Request::post("/offer")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/sdp")
        .header(header::AUTHORIZATION, "Bearer wrong-code")
        .body(Body::from("not SDP"))?;

    let response = send_request(router, request, "127.0.0.1:3000").await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[test]
fn creates_a_six_digit_pin() -> Result<()> {
    let code = AccessCode::generate()?;

    assert_eq!(code.as_str().len(), 6);
    assert!(code.as_str().bytes().all(|digit| digit.is_ascii_digit()));
    Ok(())
}

#[tokio::test]
async fn no_pin_mode_connects_automatically_with_the_placeholder() -> Result<()> {
    let code = AccessCode::disabled();
    let router = create_app(code)?;
    let request = Request::get("/").header(header::HOST, HOST).body(Body::empty())?;

    let response = send_request(router.clone(), request, "127.0.0.1:3000").await?;
    let html = to_bytes(response.into_body(), 16 * 1024).await?;
    let offer = send_offer(router, "000000").await?;

    assert!(std::str::from_utf8(&html)?.contains("data-auto-connect=\"true\""));
    assert_eq!(offer.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn unlocks_pin_validation_after_the_cooldown() -> Result<()> {
    let (router, code) = create_test_app()?;

    for _attempt in 0..5 {
        let rejected = send_offer(router.clone(), "wrong-code").await?;
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    }
    let blocked = send_offer(router.clone(), code.as_str()).await?;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.headers()[header::RETRY_AFTER], "30");

    tokio::time::advance(Duration::from_secs(30)).await;
    let admitted = send_offer(router, code.as_str()).await?;

    assert_eq!(admitted.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn requires_the_pin_to_watch_or_release_a_viewer() -> Result<()> {
    let (router, code) = create_test_app()?;

    for method in [Method::GET, Method::DELETE] {
        let no_pin = Request::builder().method(method.clone()).uri("/viewer/42")
            .header(header::HOST, HOST)
            .body(Body::empty())?;
        let correct_pin = Request::builder().method(method).uri("/viewer/42")
            .header(header::HOST, HOST)
            .header(header::AUTHORIZATION, format!("Bearer {}", code.as_str()))
            .body(Body::empty())?;

        let denied = send_request(router.clone(), no_pin, "127.0.0.1:3000").await?;
        let allowed = send_request(router.clone(), correct_pin, "127.0.0.1:3000").await?;

        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(allowed.status(), StatusCode::NO_CONTENT);
    }
    Ok(())
}

#[tokio::test]
async fn rejects_a_malformed_offer_with_the_current_code() -> Result<()> {
    let (router, code) = create_test_app()?;

    let response = send_offer(router, code.as_str()).await?;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn rejects_oversized_offers() -> Result<()> {
    let (router, code) = create_test_app()?;
    let request = Request::post("/offer")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/sdp")
        .header(header::AUTHORIZATION, format!("Bearer {}", code.as_str()))
        .body(Body::from("v".repeat(32 * 1024)))?;

    let response = send_request(router, request, "127.0.0.1:3000").await?;

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    Ok(())
}

fn create_test_app() -> Result<(Router, AccessCode)> {
    let code = AccessCode::generate()?;
    Ok((create_app(code.clone())?, code))
}

fn create_app(code: AccessCode) -> Result<Router> {
    let lan = Lan::resolve(Some(Ipv4Addr::LOCALHOST))?;
    let address = HOST.parse()?;
    let publisher = Arc::new(Publisher::new(address, Resolution::FullHd, true, 96_000, false));
    Ok(create_router(lan, address, code, publisher))
}

async fn send_offer(router: Router, pin: &str) -> Result<Response> {
    let request = Request::post("/offer")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/sdp")
        .header(header::AUTHORIZATION, format!("Bearer {pin}"))
        .body(Body::from("not SDP"))?;
    send_request(router, request, "127.0.0.1:3000").await
}

async fn send_request(router: Router, mut request: Request<Body>, peer: &str) -> Result<Response> {
    request.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>()?));
    Ok(router.oneshot(request).await?)
}
