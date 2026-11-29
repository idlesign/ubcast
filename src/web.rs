use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::lan::Lan;
use crate::stream::{OfferError, Publisher};

const MAX_OFFER_BYTES: usize = 16 * 1024;
const MAX_PIN_FAILURES: u8 = 5;
const PIN_COOLDOWN: Duration = Duration::from_secs(30);

/// A fresh browser PIN for each run, or a fixed placeholder when authentication is disabled.
#[derive(Clone)]
pub struct AccessCode {
    value: String,
    disabled: bool,
}

impl AccessCode {
    /// Generate the code from the operating system's random number source.
    pub fn generate() -> Result<Self> {
        let random = getrandom::u64().map_err(|error| anyhow!("Could not generate an access code: {error}"))?;
        Ok(Self { value: format!("{:06}", random % 1_000_000), disabled: false })
    }

    /// Use a fixed placeholder for automatic connections with `--no-pin`.
    pub fn disabled() -> Self {
        Self { value: "000000".into(), disabled: true }
    }

    fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Return the code for display to the local user.
    pub fn as_str(&self) -> &str {
        &self.value
    }

    fn allows(&self, headers: &HeaderMap) -> bool {
        let token = headers.get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        token.is_some_and(|value| bool::from(value.as_bytes().ct_eq(self.value.as_bytes())))
    }
}

#[derive(Clone)]
struct WebState {
    lan: Lan,
    address: SocketAddr,
    code: AccessCode,
    failures: Arc<Mutex<PinFailures>>,
    publisher: Arc<Publisher>,
}

#[derive(Default)]
struct PinFailures {
    count: u8,
    expires: Option<Instant>,
}

/// Serve the embedded viewer and authenticated connection endpoints.
pub fn create_router(lan: Lan, address: SocketAddr, code: AccessCode, publisher: Arc<Publisher>) -> Router {
    let auto_connect = code.is_disabled();
    let state = WebState { lan, address, code, failures: Arc::default(), publisher };
    Router::new()
        .route("/", get(move || async move {
            let auto_connect = if auto_connect { "true" } else { "false" };
            Html(include_str!(concat!(env!("OUT_DIR"), "/viewer.html")).replace("{{AUTO_CONNECT}}", auto_connect))
        }))
        .route("/viewer.js", get(|| async {
            ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../assets/viewer.js"))
        }))
        .route("/viewer.css", get(|| async {
            ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../assets/viewer.css"))
        }))
        .route("/favicon.svg", get(|| async {
            ([(header::CONTENT_TYPE, "image/svg+xml")], include_str!("../docs/ubcast.svg"))
        }))
        .route("/offer", post(post_offer))
        .route("/viewer/{viewer_id}", get(watch_viewer).delete(delete_viewer))
        .layer(DefaultBodyLimit::max(MAX_OFFER_BYTES))
        .layer(middleware::from_fn_with_state(state.clone(), restrict_to_lan))
        .with_state(state)
}

async fn restrict_to_lan(
    State(state): State<WebState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if !state.lan.allows_peer(peer.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let authority = request.headers().get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<Authority>().ok());
    let expected_ip = state.address.ip().to_string();
    if !authority.is_some_and(|value| value.host() == expected_ip
        && value.port_u16().unwrap_or(80) == state.address.port())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(concat!(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; ",
            "media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        )),
    );
    response
}

async fn post_offer(
    State(state): State<WebState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    sdp: String,
) -> Response {
    if let Err(denied) = authorize(&state, &headers).await {
        return denied;
    }
    if !headers.get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("application/sdp"))
    {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    match state.publisher.answer(sdp, peer.ip()).await {
        Ok(answer) => (
            StatusCode::CREATED,
            [
                (header::CONTENT_TYPE, "application/sdp".into()),
                (header::LOCATION, format!("/viewer/{}", answer.viewer_id)),
            ],
            answer.sdp,
        ).into_response(),
        Err(OfferError::Invalid) => StatusCode::BAD_REQUEST.into_response(),
        Err(OfferError::Codec) => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        Err(OfferError::Busy) => StatusCode::CONFLICT.into_response(),
        Err(OfferError::Stopping | OfferError::Transport) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn watch_viewer(
    State(state): State<WebState>,
    Path(viewer_id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = authorize(&state, &headers).await {
        return denied;
    }
    state.publisher.wait_for_viewer_end(viewer_id).await;
    StatusCode::NO_CONTENT.into_response()
}

async fn delete_viewer(
    State(state): State<WebState>,
    Path(viewer_id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = authorize(&state, &headers).await {
        return denied;
    }
    match state.publisher.close_viewer(viewer_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn authorize(state: &WebState, headers: &HeaderMap) -> Result<(), Response> {
    let mut failures = state.failures.lock().await;
    let now = Instant::now();

    if failures.expires.is_some_and(|deadline| now >= deadline) {
        *failures = PinFailures::default();
    }
    if failures.count >= MAX_PIN_FAILURES {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, PIN_COOLDOWN.as_secs().to_string())],
        ).into_response());
    }
    if state.code.allows(headers) {
        *failures = PinFailures::default();
        return Ok(());
    }

    failures.count += 1;
    if failures.count == 1 || failures.count == MAX_PIN_FAILURES {
        failures.expires = Some(now + PIN_COOLDOWN);
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
