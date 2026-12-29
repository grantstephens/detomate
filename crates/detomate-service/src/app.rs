//! The axum router: request parsing and response shaping around [`Flow`].

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::response::Response;
use axum::routing::{any, get, post};
use axum::serve::IncomingStream;
use bytes::Bytes;
use detomate_core::{GateSet, Report, Trust};
use detomate_proto::{FetchKind, Scores};
use http::header::{self, HeaderName, HeaderValue};
use http::{HeaderMap, StatusCode};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

use crate::config::Config;
use crate::flow::{
    Answered, ApiError, BuildError, COOKIE_NAME, Checked, Clock, Continued, Flow, MAX_LABEL_BODY,
    MAX_PHYSICS_BODY, PeerInfo, parse_body,
};
use crate::observe::HiddenVariant;
use crate::signals;
use crate::turnstile::{Fields, MAX_BODY as MAX_TURNSTILE_BODY, OutcomeReply, VerifyReply};

const MAX_ANSWER_BYTES: usize = 16 * 1024;
const MAX_HEAVY_BYTES: usize = 4 * 1024;
const MAX_SMALL_BYTES: usize = 1024;
const MAX_REASONS: usize = 16;
const MAX_LOAD_ID_LEN: usize = 64;

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

const REFUSED_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Access denied</title></head><body><main><h1>Access denied</h1><p>This request looks automated, so it was not let through. If you are a person, try again with a different browser or network.</p></main></body></html>";
const NOSCRIPT_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>JavaScript required</title></head><body><main><h1>JavaScript required</h1><p>This page can only be checked by a browser with JavaScript turned on. Turn it on and reload the page.</p></main></body></html>";
const EXPIRED_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Check expired</title></head><body><main><h1>Check expired</h1><p>This check took too long. Please reload the page.</p></main></body></html>";

const CSS: &str = "html{font-family:system-ui,sans-serif;color:#222;background:#fff}\nbody{margin:0;display:flex;min-height:100vh;align-items:center;justify-content:center}\nmain{max-width:32rem;padding:1.5rem}\nh1{font-size:1.25rem}\n.lead{margin:0 0 1rem;color:#555}\n.dt-credit{margin:2rem 0 0;font-size:.75rem;color:#888}\n.dt-credit a{color:inherit}\n[role=status]{font-weight:600}\n.dt-bar{height:.3rem;margin:1rem 0;border-radius:.3rem;background:rgba(128,128,128,.25);overflow:hidden}\n.dt-bar i{display:block;height:100%;width:6%;background:#2a7d4f;transition:width .45s ease}\n.dt-box[data-p=\"1\"] .dt-bar i{width:33%}\n.dt-box[data-p=\"2\"] .dt-bar i{width:60%}\n.dt-box[data-p=\"3\"] .dt-bar i{width:85%}\n.dt-box[data-p=\"4\"] .dt-bar i{width:100%}\n.dt-box[data-outcome] .dt-bar i{background:#b3402a}\n.dt-steps{list-style:none;margin:0;padding:0}\n.dt-steps li{display:flex;gap:.7rem;margin:.9rem 0;opacity:.5;transition:opacity .3s}\n.dt-steps li[data-state=active],.dt-steps li[data-state=done],.dt-steps li[data-state=stopped]{opacity:1}\n.dt-steps small{display:block;margin-top:.15rem;color:#666;font-size:.85rem}\n.dt-mark{flex:none;width:1.2rem;height:1.2rem;margin-top:.1rem;box-sizing:border-box;border:2px solid #999;border-radius:50%;text-align:center;font-size:.8rem;line-height:1rem}\nli[data-state=active] .dt-mark{border-color:#2a7d4f;animation:dt-pulse 1.4s ease-in-out infinite}\nli[data-state=done] .dt-mark{border-color:#2a7d4f;background:#2a7d4f;color:#fff}\nli[data-state=done] .dt-mark::before{content:\"\\2713\"}\nli[data-state=stopped] .dt-mark{border-color:#b3402a;background:#b3402a;color:#fff}\nli[data-state=stopped] .dt-mark::before{content:\"\\00d7\"}\n.dt-dots{display:none;margin-left:.15rem}\nli[data-state=active] .dt-dots{display:inline}\n.dt-dots i{display:inline-block;width:.28rem;height:.28rem;margin-left:.18rem;border-radius:50%;background:currentColor;opacity:.25;animation:dt-dot 1.2s infinite}\n.dt-dots i:nth-child(2){animation-delay:.2s}\n.dt-dots i:nth-child(3){animation-delay:.4s}\n@keyframes dt-dot{0%,80%,100%{opacity:.25}40%{opacity:1}}\n@keyframes dt-pulse{0%,100%{box-shadow:0 0 0 0 rgba(42,125,79,.45)}50%{box-shadow:0 0 0 .35rem rgba(42,125,79,0)}}\n@media (prefers-reduced-motion:reduce){.dt-bar i,.dt-steps li{transition:none}.dt-dots i,li[data-state=active] .dt-mark{animation:none}.dt-dots i{opacity:.7}}\n@media (prefers-color-scheme:dark){html{color:#eee;background:#111}.lead,.dt-steps small{color:#aaa}.dt-mark{border-color:#777}.dt-bar i{background:#4cc38a}li[data-state=active] .dt-mark{border-color:#4cc38a}li[data-state=done] .dt-mark{border-color:#4cc38a;background:#4cc38a;color:#111}}\n";
/// Transparent 1x1 GIF.
const GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];
/// Transparent 1x1 ICO holding one 32-bit BMP image.
const ICO: [u8; 70] = [
    // ICONDIR: reserved, type 1 (icon), one image
    0, 0, 1, 0, 1, 0, //
    // ICONDIRENTRY: 1x1, no palette, 1 plane, 32 bpp, 48 bytes at offset 22
    1, 1, 0, 0, 1, 0, 32, 0, 48, 0, 0, 0, 22, 0, 0, 0, //
    // BITMAPINFOHEADER: 40 bytes, width 1, height 2 (pixels + mask), 1 plane, 32 bpp, no compression
    40, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, //
    // one transparent BGRA pixel, then the 1-bit AND mask row padded to 4 bytes
    0, 0, 0, 0, 0, 0, 0, 0,
];

/// What the server builds: the router, the startup report and the shared state.
pub struct Built {
    pub router: Router,
    pub report: Report,
    pub flow: Arc<Flow>,
}

/// Build the service from a config, a clock and the gates. Reads the secret, key and ASN files.
pub fn build(config: Config, clock: Clock, gates: GateSet) -> Result<Built, BuildError> {
    build_with_env(config, clock, gates, &|name| std::env::var(name).ok())
}

/// [`build`], reading the environment variables the config names through `env`.
pub fn build_with_env(
    config: Config,
    clock: Clock,
    gates: GateSet,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Built, BuildError> {
    let (flow, report) = Flow::new(config, clock, gates, env)?;
    let flow = Arc::new(flow);
    let mut inner = Router::new()
        .route("/check", any(check))
        .route("/api/start", post(start))
        .route("/api/answer", post(answer))
        .route("/api/heavy", post(heavy))
        .route("/api/verify", post(verify))
        .route("/api/pass", get(has_pass))
        .route("/api/label", post(label))
        .route("/api/physics", post(physics))
        .route("/h/{load}", get(hidden_script))
        .route("/hi/{load}", get(hidden_image))
        .route("/ping/{load}", get(ping))
        .route("/api/up/{load}", post(upload))
        .route("/r/{load}/{file}", get(resource))
        .route("/continue", get(cont))
        .route("/a/{file}", get(asset))
        .route("/admin/mix", get(admin_mix))
        .route("/healthz", get(healthz));
    if flow.turnstile.is_some() {
        inner = inner
            .route("/turnstile/v0/api.js", get(api_js))
            .route("/turnstile/v0/frame", get(frame))
            .route("/turnstile/v0/siteverify", post(siteverify))
            .route("/turnstile/v0/outcome", post(outcome));
    }
    let router = Router::new().nest(flow.prefix(), inner.with_state(flow.clone()));
    Ok(Built {
        router,
        report,
        flow,
    })
}

impl Connected<IncomingStream<'_, TcpListener>> for PeerInfo {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        let addr = *stream.remote_addr();
        #[cfg(unix)]
        let rtt_us = signals::tcp_rtt_us(std::os::fd::AsRawFd::as_raw_fd(stream.io()));
        #[cfg(not(unix))]
        let rtt_us = None;
        Self { addr, rtt_us }
    }
}

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<Body>) -> Response {
    let mut r = Response::new(body.into());
    *r.status_mut() = status;
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn set(r: &mut Response, name: HeaderName, value: &str) {
    match HeaderValue::from_str(value) {
        Ok(v) => {
            r.headers_mut().insert(name, v);
        }
        Err(_) => tracing::error!("refusing to send header {name}: value is not valid"),
    }
}

fn json_reply<T: Serialize>(status: StatusCode, body: &T) -> Response {
    match serde_json::to_vec(body) {
        Ok(b) => reply(status, JSON, b),
        Err(_) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            JSON,
            r#"{"v":1,"error":"internal"}"#,
        ),
    }
}

fn api_error(e: ApiError) -> Response {
    // Only the code: it says which step refused (a heavy answer that never lands shows up here).
    tracing::info!(code = e.code(), "api refused a request");
    let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_REQUEST);
    let mut r = json_reply(status, &serde_json::json!({"v": 1, "error": e.code()}));
    if status == StatusCode::TOO_MANY_REQUESTS {
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    }
    r
}

fn refused() -> Response {
    reply(StatusCode::FORBIDDEN, HTML, REFUSED_PAGE)
}

fn redirect(to: &str) -> Response {
    let mut r = reply(StatusCode::FOUND, HTML, Body::empty());
    set(&mut r, header::LOCATION, to);
    if r.headers().contains_key(header::LOCATION) {
        r
    } else {
        refused()
    }
}

fn not_found() -> Response {
    reply(
        StatusCode::NOT_FOUND,
        "text/plain; charset=utf-8",
        "not found",
    )
}

fn internal() -> Response {
    reply(
        StatusCode::INTERNAL_SERVER_ERROR,
        "text/plain; charset=utf-8",
        "internal error",
    )
}

fn session_cookie(flow: &Flow, note: &str) -> String {
    let s = &flow.config.service;
    let secure = if s.cookie_secure { "; Secure" } else { "" };
    format!(
        "{COOKIE_NAME}={note}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
        s.pass_ttl_secs
    )
}

/// Read at most `limit` bytes of a request body.
async fn read_body(headers: &HeaderMap, body: Body, limit: usize) -> Result<Bytes, ApiError> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n > limit) {
        return Err(ApiError::TooLarge);
    }
    axum::body::to_bytes(body, limit)
        .await
        .map_err(|_| ApiError::TooLarge)
}

fn score_headers(r: &mut Response, s: &Scores, trust: Trust) {
    set(
        r,
        HeaderName::from_static("x-detomate-auto"),
        &format!("{:.3}", s.auto),
    );
    set(
        r,
        HeaderName::from_static("x-detomate-bot"),
        &format!("{:.3}", s.bot),
    );
    set(
        r,
        HeaderName::from_static("x-detomate-proxy"),
        &format!("{:.3}", s.proxy),
    );
    set(
        r,
        HeaderName::from_static("x-detomate-trust"),
        match trust {
            Trust::Full => "full",
            Trust::Low => "low",
        },
    );
    set(r, HeaderName::from_static("x-detomate-verdict"), &s.ver);
    let reasons: Vec<String> = s
        .reasons
        .iter()
        .filter(|x| x.eff != 0.0)
        .take(MAX_REASONS)
        .map(|x| format!("{}:{:+.2}", x.m, x.eff))
        .collect();
    set(
        r,
        HeaderName::from_static("x-detomate-reasons"),
        &reasons.join(","),
    );
}

async fn check(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
) -> Response {
    let now = f.now_ms();
    match f.check(peer, &headers, now) {
        Err(_) => internal(),
        Ok(Checked::Open) => reply(StatusCode::OK, "text/plain; charset=utf-8", "ok"),
        Ok(Checked::Note { band }) => {
            let mut r = reply(StatusCode::OK, "text/plain; charset=utf-8", "ok");
            set(&mut r, HeaderName::from_static("x-detomate-pass"), "1");
            set(
                &mut r,
                HeaderName::from_static("x-detomate-band"),
                &band.to_string(),
            );
            r
        }
        Ok(Checked::Clean { scores, trust }) => {
            let mut r = reply(StatusCode::OK, "text/plain; charset=utf-8", "ok");
            score_headers(&mut r, &scores, trust);
            r
        }
        Ok(Checked::Interstitial(html)) => reply(StatusCode::UNAUTHORIZED, HTML, html),
        Ok(Checked::Redirect(url)) => redirect(&url),
        Ok(Checked::Refuse) => refused(),
    }
}

async fn start(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let now = f.now_ms();
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        turnstile: Option<serde_json::Value>,
        #[serde(default)]
        stamp: Option<String>,
    }
    let run = async {
        let raw = read_body(&headers, body, MAX_SMALL_BYTES).await?;
        let req: Body = parse_body(&raw)?;
        let site = match (&f.turnstile, req.turnstile) {
            (Some(t), Some(object)) => Some(t.visit(object).ok_or(ApiError::BadSite)?),
            _ => None,
        };
        f.start(peer, &headers, site, req.stamp.as_deref(), now)
    };
    match run.await {
        Ok(next) => json_reply(StatusCode::OK, &next),
        Err(e) => api_error(e),
    }
}

async fn answer(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let run = async {
        let raw = read_body(&headers, body, MAX_ANSWER_BYTES).await?;
        let arrival = f.now_ms();
        f.wait_for_hidden(&raw).await;
        f.answer(peer, &headers, &raw, f.now_ms(), arrival)
    };
    match run.await {
        Ok(Answered { next, cookie_note }) => {
            let mut r = json_reply(StatusCode::OK, &next);
            if let Some(note) = cookie_note {
                set(&mut r, header::SET_COOKIE, &session_cookie(&f, &note));
            }
            r
        }
        Err(e) => api_error(e),
    }
}

async fn heavy(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let now = f.now_ms();
    let run = async {
        let raw = read_body(&headers, body, MAX_HEAVY_BYTES).await?;
        f.check_heavy(&raw, now)?;
        // Verifying a heavy answer burns CPU: it runs off the async threads, a few at a time, and
        // a request that finds every slot taken is told to come back instead of queueing.
        let permit = f
            .heavy_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::Busy)?;
        let flow = f.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            flow.heavy(peer, &headers, &raw, now)
        })
        .await
        .map_err(|_| ApiError::Internal)?
    };
    match run.await {
        Ok(Answered { next, cookie_note }) => {
            let mut r = json_reply(StatusCode::OK, &next);
            if let Some(note) = cookie_note {
                set(&mut r, header::SET_COOKIE, &session_cookie(&f, &note));
            }
            r
        }
        Err(e) => api_error(e),
    }
}

async fn verify(State(f): State<Arc<Flow>>, headers: HeaderMap, body: Body) -> Response {
    let now = f.now_ms();
    let run = async {
        let raw = read_body(&headers, body, MAX_SMALL_BYTES).await?;
        f.verify(&raw, now)
    };
    match run.await {
        Ok(v) => json_reply(StatusCode::OK, &v),
        Err(e) => api_error(e),
    }
}

/// `GET P/api/pass`: whether this browser sent back a pass cookie that verifies.
async fn has_pass(State(f): State<Arc<Flow>>, headers: HeaderMap) -> Response {
    let ok = f.has_pass(&headers, f.now_ms());
    let mut r = json_reply(StatusCode::OK, &serde_json::json!({"v": 1, "ok": ok}));
    set(&mut r, header::CACHE_CONTROL, "no-store");
    r
}

/// `POST P/api/label`: a signed development label as a cookie (record mode only).
async fn label(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !f.recording() {
        return not_found();
    }
    let now = f.now_ms();
    let run = async {
        let raw = read_body(&headers, body, MAX_LABEL_BODY).await?;
        f.issue_label(peer, &headers, &raw, now)
    };
    match run.await {
        Ok(cookie) => {
            let mut r = reply(
                StatusCode::NO_CONTENT,
                "text/plain; charset=utf-8",
                Body::empty(),
            );
            set(&mut r, header::SET_COOKIE, &cookie);
            r
        }
        Err(e) => api_error(e),
    }
}

/// The physics page's dump, kept in the record (record mode only, else `404`).
async fn physics(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !f.recording() {
        return not_found();
    }
    let now = f.now_ms();
    let run = async {
        let raw = read_body(&headers, body, MAX_PHYSICS_BODY).await?;
        f.record_physics(peer, &headers, &raw, now)
    };
    match run.await {
        Ok(()) => reply(
            StatusCode::NO_CONTENT,
            "text/plain; charset=utf-8",
            Body::empty(),
        ),
        Err(e) => api_error(e),
    }
}

fn valid_load_id(s: &str) -> bool {
    (1..=MAX_LOAD_ID_LEN).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

async fn hidden_script(
    State(f): State<Arc<Flow>>,
    Path(load): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !valid_load_id(&load) {
        return not_found();
    }
    let from_script = headers
        .get("x-detomate")
        .is_some_and(|v| v.as_bytes() == load.as_bytes())
        && headers
            .get("sec-fetch-dest")
            .is_none_or(|v| v.as_bytes().eq_ignore_ascii_case(b"empty"));
    f.loads
        .record_hidden(&load, HiddenVariant::Script, from_script, f.now_ms());
    reply(
        StatusCode::NO_CONTENT,
        "text/plain; charset=utf-8",
        Body::empty(),
    )
}

/// Latency ping: records the arrival on the service clock, no body.
async fn ping(State(f): State<Arc<Flow>>, Path(load): Path<String>) -> Response {
    if !valid_load_id(&load) || !f.loads.record_ping(&load, f.now_ms()) {
        return not_found();
    }
    reply(
        StatusCode::NO_CONTENT,
        "text/plain; charset=utf-8",
        Body::empty(),
    )
}

/// Upload test: the body is read as a stream and discarded; only its size and the service-clock
/// time from the moment the headers were handled to the last body chunk are kept. Starting at the
/// headers (not at the first body chunk) matters: a small body often arrives in one read, and
/// timing only from that read would count its bytes for free.
async fn upload(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    Path(load): Path<String>,
    headers: HeaderMap,
    mut body: Body,
) -> Response {
    let run = async {
        if !valid_load_id(&load) {
            return Err(ApiError::UnknownLoad);
        }
        let limit = f.upload_limit(&load, f.now_ms())?;
        let declared = headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok());
        if declared.is_some_and(|n| n > limit) {
            return Err(ApiError::TooLarge);
        }
        let start = f.now_ms();
        let (mut bytes, mut last) = (0usize, start);
        // A broken stream still keeps what arrived.
        while let Some(Ok(frame)) = body.frame().await {
            let Ok(data) = frame.into_data() else {
                continue;
            };
            if data.is_empty() {
                continue;
            }
            let now = f.now_ms();
            bytes += data.len();
            if bytes > limit {
                return Err(ApiError::TooLarge);
            }
            last = now;
        }
        let now = f.now_ms();
        let asn = f.asn_of(peer, &headers, now);
        f.record_upload(&load, bytes as u64, start, last, asn, now)
    };
    match run.await {
        Ok(()) => reply(
            StatusCode::NO_CONTENT,
            "text/plain; charset=utf-8",
            Body::empty(),
        ),
        Err(e) => api_error(e),
    }
}

async fn hidden_image(State(f): State<Arc<Flow>>, Path(load): Path<String>) -> Response {
    if !valid_load_id(&load) {
        return not_found();
    }
    f.loads
        .record_hidden(&load, HiddenVariant::Image, false, f.now_ms());
    reply(StatusCode::OK, "image/gif", &GIF[..])
}

async fn resource(
    State(f): State<Arc<Flow>>,
    Path((load, file)): Path<(String, String)>,
) -> Response {
    if !valid_load_id(&load) {
        return not_found();
    }
    let (kind, response) = match file.as_str() {
        "s.css" => (
            FetchKind::Css,
            reply(StatusCode::OK, "text/css; charset=utf-8", CSS),
        ),
        "b.js" => (
            FetchKind::Script,
            reply(
                StatusCode::OK,
                "text/javascript; charset=utf-8",
                // The watchdog: the loader is a module and may never start (blocked, failed
                // download, old browser), which would leave "Checking" on screen for good.
                format!(
                    "window.__detomate_load=\"{load}\";setTimeout(function(){{if(!window.__detomate_started){{var s=document.querySelector('[role=\"status\"]');if(s)s.textContent=\"The check could not load. Reload the page to try again.\"}}}},20000);"
                ),
            ),
        ),
        "i.gif" => (
            FetchKind::Image,
            reply(StatusCode::OK, "image/gif", &GIF[..]),
        ),
        "f.ico" => (
            FetchKind::Favicon,
            reply(StatusCode::OK, "image/x-icon", &ICO[..]),
        ),
        _ => return not_found(),
    };
    f.loads.record_fetch(&load, kind, f.now_ms());
    response
}

#[derive(Deserialize)]
struct ContinueQuery {
    l: String,
    #[serde(default)]
    r: String,
}

async fn cont(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    query: Result<Query<ContinueQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(Query(q)) = query else {
        return reply(StatusCode::BAD_REQUEST, HTML, EXPIRED_PAGE);
    };
    let now = f.now_ms();
    match f.cont(peer, &headers, &q.l, &q.r, now) {
        Err(_) => internal(),
        Ok(Continued::Expired) => reply(StatusCode::GONE, HTML, EXPIRED_PAGE),
        Ok(Continued::Refuse) => refused(),
        Ok(Continued::NoScript) => reply(StatusCode::FORBIDDEN, HTML, NOSCRIPT_PAGE),
        Ok(Continued::Go { to, note }) => {
            let mut r = redirect(&to);
            if let Some(note) = note
                && r.status() == StatusCode::FOUND
            {
                set(&mut r, header::SET_COOKIE, &session_cookie(&f, &note));
            }
            r
        }
    }
}

const JAVASCRIPT: &str = "text/javascript; charset=utf-8";

async fn asset(
    State(f): State<Arc<Flow>>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    let content_type = match file.as_str() {
        "loader.js" | "widget.js" | "worker.js" | "glpool.js" | "client.js" => JAVASCRIPT,
        "frame.js" if f.turnstile.is_some() => JAVASCRIPT,
        "client_bg.wasm" => "application/wasm",
        _ => return not_found(),
    };
    client_file(&f, &headers, &file, content_type).await
}

/// The compressed copies `client/build.sh` writes beside each file, as (coding, suffix), smallest
/// first.
const CODINGS: [(&str, &str); 3] = [("br", "br"), ("zstd", "zst"), ("gzip", "gz")];

/// A file of `service.assets_dir`, cacheable for five minutes. The smallest compressed copy of it
/// that exists and that the client accepts goes instead, if there is one.
async fn client_file(
    f: &Flow,
    headers: &HeaderMap,
    file: &str,
    content_type: &'static str,
) -> Response {
    let dir = &f.config.service.assets_dir;
    let mut packed = None;
    for (coding, suffix) in CODINGS {
        if accepts(headers, coding)
            && let Ok(bytes) = tokio::fs::read(dir.join(format!("{file}.{suffix}"))).await
        {
            packed = Some((bytes, Some(coding)));
            break;
        }
    }
    let read = match packed {
        Some(found) => Ok(found),
        None => tokio::fs::read(dir.join(file))
            .await
            .map(|bytes| (bytes, None)),
    };
    match read {
        Ok((bytes, coding)) => {
            let mut r = reply(StatusCode::OK, content_type, bytes);
            if let Some(coding) = coding {
                r.headers_mut()
                    .insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
            }
            r.headers_mut()
                .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
            r.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            );
            r.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            r
        }
        Err(_) => not_found(),
    }
}

async fn api_js(State(f): State<Arc<Flow>>, headers: HeaderMap) -> Response {
    client_file(&f, &headers, "api.js", JAVASCRIPT).await
}

/// Whether `Accept-Encoding` names `coding` without `q=0`.
fn accepts(headers: &HeaderMap, coding: &str) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|entry| {
            let mut parts = entry.split(';').map(str::trim);
            parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(coding))
                && !parts.any(|p| {
                    p.strip_prefix("q=")
                        .is_some_and(|q| q.parse() == Ok(0.0_f32))
                })
        })
}

#[derive(Deserialize)]
struct FrameQuery {
    #[serde(default)]
    sitekey: String,
    #[serde(default)]
    host: String,
}

/// The challenge document a Turnstile-style widget puts in its iframe; only the pages of the
/// site may frame it. `frame.js` reads the rest of the query string itself.
async fn frame(
    State(f): State<Arc<Flow>>,
    ConnectInfo(peer): ConnectInfo<PeerInfo>,
    headers: HeaderMap,
    query: Result<Query<FrameQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let site = query.ok().and_then(|Query(q)| {
        f.turnstile
            .as_ref()?
            .site(&q.sitekey)
            .filter(|s| s.allows(&q.host))
    });
    let Some(site) = site else {
        return reply(
            StatusCode::BAD_REQUEST,
            "text/plain; charset=utf-8",
            "bad request",
        );
    };
    let stamp = match f.frame_stamp(peer, &headers, f.now_ms()) {
        Ok(stamp) => stamp,
        Err(e) => return api_error(e),
    };
    let p = f.prefix();
    let mut r = reply(
        StatusCode::OK,
        HTML,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"detomate-stamp\" content=\"{stamp}\"><title>Browser check</title></head>\n\
             <body><main><p role=\"status\" aria-live=\"polite\">Checking your browser…</p></main>\n\
             <script type=\"module\" src=\"{p}/a/frame.js\"></script></body></html>\n"
        ),
    );
    r.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, site.frame_csp.clone());
    r.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    r
}

/// The content type and fields of a `siteverify` or `outcome` body; `Err` when it is too large.
async fn turnstile_fields(headers: &HeaderMap, body: Body) -> Result<Option<Fields>, ApiError> {
    let raw = read_body(headers, body, MAX_TURNSTILE_BODY).await?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    Ok(Fields::parse(content_type, &raw))
}

async fn siteverify(State(f): State<Arc<Flow>>, headers: HeaderMap, body: Body) -> Response {
    let Some(t) = &f.turnstile else {
        return not_found();
    };
    match turnstile_fields(&headers, body).await {
        Ok(req) => json_reply(StatusCode::OK, &t.siteverify(&f, req, f.now_ms())),
        Err(_) => json_reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            &VerifyReply::failed("bad-request"),
        ),
    }
}

async fn outcome(State(f): State<Arc<Flow>>, headers: HeaderMap, body: Body) -> Response {
    let Some(t) = &f.turnstile else {
        return not_found();
    };
    match turnstile_fields(&headers, body).await {
        Ok(req) => json_reply(StatusCode::OK, &t.outcome(&f, req, f.now_ms())),
        Err(_) => json_reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            &OutcomeReply::failed("bad-request"),
        ),
    }
}

async fn admin_mix(State(f): State<Arc<Flow>>, headers: HeaderMap) -> Response {
    let Some(token) = &f.config.service.admin_token else {
        return not_found();
    };
    let authorized = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|given| bool::from(Sha256::digest(given).ct_eq(&Sha256::digest(token))));
    if !authorized {
        let mut r = reply(
            StatusCode::UNAUTHORIZED,
            JSON,
            r#"{"v":1,"error":"unauthorized"}"#,
        );
        r.headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return r;
    }
    let m = f.mix.snapshot();
    json_reply(
        StatusCode::OK,
        &serde_json::json!({
            "v": 1,
            "total": m.total,
            "passed_passive": m.passed_passive,
            "passed_probe": m.passed_probe,
            "passed_heavy": m.passed_heavy,
            "gated": m.gated,
            "blocked": m.blocked,
            "rejected_module_outputs": f.engine.rejected(),
            "open_loads": f.loads.len(),
        }),
    )
}

/// Always `200` (a full record must not get the container killed); the body says `ok`, plus
/// `record_capped: true` once the day's record limit has stopped further lines.
async fn healthz(State(f): State<Arc<Flow>>) -> Response {
    let body = if f.record_capped(f.now_ms()) {
        "ok\nrecord_capped: true"
    } else {
        "ok"
    };
    reply(StatusCode::OK, "text/plain; charset=utf-8", body)
}
