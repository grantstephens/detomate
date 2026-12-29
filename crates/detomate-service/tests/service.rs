//! End-to-end tests of the real router, driven in-process with a fake clock.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use detomate_core::{DEFAULT_ON_MODULES, Gate, GateAction, GateCost, GateRequest, GateSet};
use detomate_pow::{HeavyPuzzle, Puzzle};
use detomate_service::app::build_with_env;
use detomate_service::config::Config;
use detomate_service::flow::{Flow, PeerInfo};
use hmac::{Hmac, KeyInit, Mac};
use http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

/// Ends in .500 so a challenge (whole seconds) expires half a second before its load (300 s).
const T0: u64 = 1_700_000_000_500;
const EDGE_KEY: &[u8] = b"test-edge-key";
const PROXY: &str = "10.0.0.1";
const BROWSER: &str = "192.0.2.10";
const HOSTING_IP: &str = "198.51.100.7";
const HOME_IP: &str = "203.0.113.9";
const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const TSV: &str = "198.51.100.0\t198.51.100.255\t64500\tUS\tEXAMPLE-HOSTING Cloud Hosting\n\
                   203.0.113.0\t203.0.113.255\t64501\tGB\tEXAMPLE-ISP Broadband\n";

/// Hosting networks count; everything else only records.
const HOSTING: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[engine.modules.asn_geo_rdns]
mode = "on"
"#;

/// Unknown clients go to the probe; the hidden URL is the one thing that can clear them.
const PROBE_PASS: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[service]
admin_token = "sekrit"
[stage2]
min_bits = 4
max_bits = 6
[engine.modules.hidden_url_timing]
mode = "on"
[engine.threshold.explicit]
low = 0.49
high = 0.9
"#;

/// A client that never hit the hidden URL has a little bot evidence at the probe (over
/// `probe_pass_bot_nats`, under `high`), so it is sent on to the heavy stage. The puzzles are tiny:
/// 4 bits x 8 at stage 2, 2 bits x 2 over 1024 blocks at stage 3. Paying it under `high` passes with
/// low trust.
const HEAVY: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[service]
admin_token = "sekrit"
[stage2]
min_bits = 4
max_bits = 4
[heavy]
mem_log2 = 10
count = 2
min_bits = 2
max_bits = 2
[engine.modules.hidden_url_timing]
mode = "on"
[engine.threshold.explicit]
low = 0.42
high = 0.9
"#;

/// `toml` with `high` brought down to where the evidence these tests raise crosses it.
fn high_at(toml: &str, high: &str) -> String {
    toml.replace("high = 0.9", &format!("high = {high}"))
}

/// `toml` where a heavy solve no tab could manage takes a client that was under `high` over it.
/// The puzzle is big enough that solving it in 1 ms is past what any tab can hash.
fn outrun_refuses(toml: &str) -> String {
    format!(
        "{}\n[engine.modules.heavy_rate_vs_device]\nmode = \"on\"\n",
        high_at(toml, "0.6").replace("mem_log2 = 10", "mem_log2 = 14")
    )
}

/// `toml` with the heavy stage off: a client that would reach it goes to the cheapest gate.
fn heavy_off(toml: &str) -> String {
    if toml.contains("[heavy]\n") {
        toml.replacen("[heavy]\n", "[heavy]\nenabled = false\n", 1)
    } else {
        format!("{toml}\n[heavy]\nenabled = false\n")
    }
}

/// Without script, only fetching the page resources clears a client.
const NO_SCRIPT: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[engine.modules.resource_fetch_coherence]
mode = "on"
# The pass line after the probe is low + the default 0.07 margin, i.e. 0.49.
[engine.threshold.explicit]
low = 0.42
high = 0.9
"#;

/// Hosting networks go straight to the (refusing) gate.
const SKIP_TO_GATE: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[engine]
min_stage_to_skip_to_gate = "passive"
# One module is enough to refuse at the first stage here (the default asks for two).
passive_refuse_min_modules = 1
[engine.modules.asn_geo_rdns]
mode = "on"
[engine.threshold.explicit]
low = 0.3
high = 0.6
"#;

const CDN_CLEAN: &str = r#"
[net]
mode = "cdn"
trusted_proxies = ["10.0.0.0/8"]
[engine]
# Only listed modules may count evidence that a client looks human; a client with no evidence sits
# at 0.5, above any `low`.
human_credit_modules = ["tls_ua_coherence"]
[engine.modules.tls_ua_coherence]
mode = "on"
[engine.threshold.explicit]
low = 0.49
high = 0.9
"#;

struct Env {
    dir: tempfile::TempDir,
    clock: Arc<AtomicU64>,
    router: Router,
    flow: Arc<Flow>,
}

impl Env {
    fn new(toml: &str) -> Self {
        Self::with_gates(toml, GateSet::default())
    }

    fn with_gates(toml: &str, gates: GateSet) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(T0));
        let (router, flow) = router_in(dir.path(), toml, &clock, gates);
        Self {
            dir,
            clock,
            router,
            flow,
        }
    }

    /// The same deployment after a process restart: same files, fresh memory.
    fn restarted(&self, toml: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(self.dir.path().join("secret"), dir.path().join("secret")).unwrap();
        let clock = self.clock.clone();
        let (router, flow) = router_in(dir.path(), toml, &clock, GateSet::default());
        Self {
            dir,
            clock,
            router,
            flow,
        }
    }

    fn advance(&self, ms: u64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }

    fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    async fn send(&self, req: Request<Body>) -> Resp {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let (parts, body) = res.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX)
            .await
            .unwrap()
            .to_vec();
        Resp {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    async fn get(&self, uri: &str, peer: &str, headers: &[(&str, &str)]) -> Resp {
        self.send(request("GET", uri, peer, headers, Vec::new()))
            .await
    }

    async fn post(&self, uri: &str, peer: &str, body: &Value) -> Resp {
        // A browser sends the same user agent on every request; a pass note is bound to it.
        self.send(request(
            "POST",
            uri,
            peer,
            &[("user-agent", CHROME)],
            serde_json::to_vec(body).unwrap(),
        ))
        .await
    }

    /// Forward-auth check as a proxy would send it for a visitor.
    async fn check(&self, uri: &str, extra: &[(&str, &str)]) -> Resp {
        let mut h = vec![
            ("x-forwarded-for", BROWSER),
            ("x-forwarded-uri", uri),
            ("user-agent", CHROME),
        ];
        h.extend_from_slice(extra);
        self.get("/__detomate/check", PROXY, &h).await
    }
}

fn router_in(
    dir: &Path,
    toml: &str,
    clock: &Arc<AtomicU64>,
    gates: GateSet,
) -> (Router, Arc<Flow>) {
    std::fs::write(dir.join("ip2asn.tsv"), TSV).unwrap();
    std::fs::write(dir.join("edge.key"), EDGE_KEY).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let mut c = Config::from_toml(toml).unwrap();
    // Each config here names the modules it is about; the rest only record.
    for name in DEFAULT_ON_MODULES {
        c.engine.modules.entry(name.into()).or_default();
    }
    // The grace has its own test; everywhere else a missing hit must not slow the tests down.
    if !toml.contains("hidden_grace_ms") {
        c.service.hidden_grace_ms = 0;
    }
    c.service.secret_file = dir.join("secret");
    c.service.assets_dir = dir.join("assets");
    c.net.asn_tsv = Some(dir.join("ip2asn.tsv"));
    c.net.edge_key_file = Some(dir.join("edge.key"));
    if c.record.dir.is_some() {
        c.record.dir = Some(dir.join("record"));
    }
    if !c.turnstile.sites.is_empty() {
        std::fs::write(dir.join("assets/api.js"), "// api").unwrap();
        std::fs::write(dir.join("assets/frame.js"), "// frame").unwrap();
    }
    let clock = clock.clone();
    let built = build_with_env(
        c,
        Arc::new(move || clock.load(Ordering::SeqCst)),
        gates,
        &site_secrets,
    )
    .unwrap();
    (built.router, built.flow)
}

/// The environment the sites' secrets are read from.
fn site_secrets(name: &str) -> Option<String> {
    match name {
        "DT_OPEN" => Some(OPEN_SECRET.to_owned()),
        "DT_SHADOW" => Some(SHADOW_SECRET.to_owned()),
        _ => None,
    }
}

fn request(
    method: &str,
    uri: &str,
    peer: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> Request<Body> {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    if !body.is_empty() {
        req = req.header("content-length", body.len());
    }
    let mut req = req.body(Body::from(body)).unwrap();
    let addr = (peer.parse::<std::net::IpAddr>().unwrap(), 40_000).into();
    req.extensions_mut()
        .insert(ConnectInfo(PeerInfo { addr, rtt_us: None }));
    req
}

struct Resp {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Resp {
    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }

    /// The probe object embedded in an interstitial page.
    fn challenge(&self) -> Value {
        assert_eq!(self.status, StatusCode::UNAUTHORIZED, "{}", self.text());
        let marker = "<script type=\"application/json\" id=\"detomate-challenge\">";
        let html = self.text();
        let start = html.find(marker).expect("challenge element") + marker.len();
        let end = start + html[start..].find("</script>").unwrap();
        serde_json::from_str(&html[start..end]).unwrap()
    }
}

fn edge_headers(ts: u64, extra: Value) -> Vec<(String, String)> {
    let mut obj = json!({"ts": ts});
    obj.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let bytes = serde_json::to_vec(&obj).unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(EDGE_KEY).unwrap();
    mac.update(&bytes);
    vec![
        ("x-detomate-edge".into(), B64.encode(&bytes)),
        (
            "x-detomate-edge-sig".into(),
            B64.encode(mac.finalize().into_bytes()),
        ),
    ]
}

fn s0() -> Value {
    json!({"clock_tz_consistency": {"ts0": 1, "p0": 2.0, "res": 0.1}})
}

/// What a browser would send: solve the challenge bound to `s0`.
fn answer_body(probe: &Value, mode: &str, s0: &Value, s1: Value) -> Value {
    let s0_bytes = serde_json::to_vec(s0).unwrap();
    let hash: [u8; 32] = Sha256::digest(&s0_bytes).into();
    let prefix: [u8; 16] = B64
        .decode(probe["prefix"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let puzzle = Puzzle::new(
        prefix,
        probe["bits"].as_u64().unwrap() as u8,
        probe["count"].as_u64().unwrap() as u8,
    )
    .unwrap();
    json!({
        "v": 1, "mode": mode, "load": probe["load"], "chal": probe["chal"],
        "nonces": detomate_pow::solve(&puzzle, hash),
        "s0": B64.encode(s0_bytes), "s1": s1,
    })
}

fn s1() -> Value {
    json!({"clock_tz_consistency": {"ts1": 101, "p1": 102.0}})
}

/// Fetch the hidden URL the way the loader does.
async fn hit_hidden(env: &Env, probe: &Value) -> Resp {
    let load = probe["load"].as_str().unwrap();
    env.get(
        probe["h"].as_str().unwrap(),
        BROWSER,
        &[("x-detomate", load), ("sec-fetch-dest", "empty")],
    )
    .await
}

fn cookie_pair(r: &Resp) -> String {
    r.header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

/// Lets in whoever reaches it. Costs `Medium`, so only a client that paid the heavy puzzle does.
struct AllowGate;

impl Gate for AllowGate {
    fn name(&self) -> &str {
        "allow"
    }

    fn cost(&self) -> GateCost {
        GateCost::Medium
    }

    fn handle(&self, _: &GateRequest) -> GateAction {
        GateAction::Allow
    }
}

/// A deployment where whoever pays the heavy puzzle is let in.
fn paid_env(toml: &str) -> Env {
    Env::with_gates(toml, GateSet::new(vec![Box::new(AllowGate)]))
}

struct RedirectGate;

impl Gate for RedirectGate {
    fn name(&self) -> &str {
        "redirect"
    }

    fn cost(&self) -> GateCost {
        GateCost::Free
    }

    fn handle(&self, _: &GateRequest) -> GateAction {
        GateAction::Redirect("https://gate.example/start?x=1".into())
    }
}

#[tokio::test]
async fn soft_evidence_alone_never_gates_a_client_without_a_heavy_stage() {
    let toml = heavy_off(&format!("{HEAVY}\n[engine]\nrefuse_needs_hard = true\n"));
    let env = Env::new(&toml);
    // Never fetched the hidden URL: bot evidence, but of the soft kind, and no gate can let in.
    let (_, r) = probe_answered(&env, "widget").await;
    assert_eq!(
        (&r.json()["next"], &r.json()["trust"]),
        (&json!("pass"), &json!("low")),
        "{}",
        r.text()
    );
    assert_eq!(mix(&env).await["gated"], 0.0);
}

// ---- stage 1 ----

#[tokio::test]
async fn clean_request_passes_with_score_headers() {
    let env = Env::new(CDN_CLEAN);
    let edge = edge_headers(
        T0,
        json!({"ip": HOME_IP, "ja4": "t13d1516h2_8daaf6152771_02713d6af862"}),
    );
    let mut h: Vec<(&str, &str)> = vec![("user-agent", CHROME)];
    h.extend(edge.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let r = env.get("/__detomate/check", PROXY, &h).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("x-detomate-trust"), Some("full"));
    assert_eq!(r.header("x-detomate-verdict"), Some("2"));
    assert_eq!(
        r.header("x-detomate-reasons"),
        Some("tls_ua_coherence:-0.20")
    );
    let auto: f32 = r.header("x-detomate-auto").unwrap().parse().unwrap();
    assert!((0.44..0.46).contains(&auto), "{auto}");
    assert_eq!(
        r.header("x-detomate-auto").unwrap().len(),
        5,
        "three decimals"
    );
    assert!(r.header("x-detomate-bot").is_some() && r.header("x-detomate-proxy").is_some());
}

#[tokio::test]
async fn cdn_edge_headers_must_be_signed_fresh_and_from_a_trusted_peer() {
    let env = Env::new(CDN_CLEAN);
    let ja4 = json!({"ja4": "t13d1516h2_8daaf6152771_02713d6af862"});
    let good = edge_headers(T0, ja4.clone());
    let skewed = edge_headers(T0 - 30_001, ja4.clone());
    let mut forged = edge_headers(T0, ja4.clone());
    forged[1].1 = B64.encode([0u8; 32]);
    let mut swapped = edge_headers(T0, ja4.clone());
    swapped[0] =
        edge_headers(T0, json!({"ja4": "t13d1516h2_aaaaaaaaaaaa_bbbbbbbbbbbb"}))[0].clone();
    let status = |peer: &'static str, edge: &Vec<(String, String)>| {
        let env = &env;
        let mut h: Vec<(String, String)> = vec![("user-agent".into(), CHROME.into())];
        h.extend(edge.iter().cloned());
        async move {
            let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            env.get("/__detomate/check", peer, &h).await.status
        }
    };
    assert_eq!(status(PROXY, &good).await, StatusCode::OK);
    assert_eq!(status(PROXY, &skewed).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(PROXY, &forged).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(PROXY, &swapped).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(PROXY, &vec![]).await, StatusCode::UNAUTHORIZED);
    // The same valid signature from a peer that is not a trusted proxy is ignored.
    assert_eq!(status("192.0.2.99", &good).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn hosting_network_gets_an_interstitial_with_the_challenge() {
    let env = Env::new(HOSTING);
    let r = env
        .get(
            "/__detomate/check",
            PROXY,
            &[
                ("x-forwarded-for", HOSTING_IP),
                ("x-forwarded-uri", "/page?x=1&y=<2>"),
                ("user-agent", "python-requests/2.31"),
            ],
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(
        r.headers
            .keys()
            .all(|k| !k.as_str().starts_with("x-detomate-"))
    );

    let probe = r.challenge();
    let load = probe["load"].as_str().unwrap();
    assert_eq!(probe["v"], 1);
    assert_eq!(probe["next"], "probe");
    assert_eq!(load.len(), 22);
    assert_eq!(probe["h"], format!("/__detomate/h/{load}"));
    assert_eq!(probe["hi"], format!("/__detomate/hi/{load}"));
    assert_eq!(probe["api"], "/__detomate/api/answer");
    assert_eq!(probe["ttl_s"], 300);
    assert_eq!(
        B64.decode(probe["prefix"].as_str().unwrap()).unwrap().len(),
        16
    );
    let bits = probe["bits"].as_u64().unwrap();
    assert!(
        (12..=20).contains(&bits) && bits > 12,
        "hosting networks get a harder puzzle: {bits}"
    );
    assert_eq!(probe["count"], 8);

    let html = r.text();
    for needle in [
        "<meta name=\"viewport\"".to_string(),
        format!("<link rel=\"stylesheet\" href=\"/__detomate/r/{load}/s.css\">"),
        format!("<link rel=\"icon\" href=\"/__detomate/r/{load}/f.ico\">"),
        format!("<noscript><meta http-equiv=\"refresh\" content=\"5;url=/__detomate/continue?l={load}&amp;r=%2Fpage%3Fx%3D1%26y%3D%3C2%3E\"></noscript>"),
        "<main>".to_string(),
        format!("<img src=\"/__detomate/r/{load}/i.gif\" width=\"1\" height=\"1\" alt=\"\">"),
        format!("<img src=\"/__detomate/hi/{load}\" width=\"1\" height=\"1\" alt=\"\" style=\"display:none\">"),
        format!("<script src=\"/__detomate/r/{load}/b.js\"></script>"),
        "<script type=\"module\" src=\"/__detomate/a/loader.js\" data-mode=\"interstitial\" data-return=\"/page?x=1&amp;y=&lt;2&gt;\"></script>".to_string(),
    ] {
        assert!(html.contains(&needle), "missing {needle}\n{html}");
    }
    assert!(!html.contains("<2>"), "return path must be escaped");
    assert!(
        html.contains("Protected by <a href=\"https://detomate.hub13.xyz/\""),
        "the credit line is on by default\n{html}"
    );
}

#[tokio::test]
async fn the_credit_line_can_be_removed_and_nothing_else_changes() {
    async fn page(toml: &str) -> String {
        let env = Env::new(toml);
        env.get(
            "/__detomate/check",
            PROXY,
            &[
                ("x-forwarded-for", HOSTING_IP),
                ("x-forwarded-uri", "/p"),
                ("user-agent", "python-requests/2.31"),
            ],
        )
        .await
        .text()
        .to_owned()
    }
    let on = page(HOSTING).await;
    let off = page(&format!("{HOSTING}\n[service]\ncredit = false\n")).await;
    assert!(
        on.contains("dt-credit") && !off.contains("dt-credit") && !off.contains("Protected by")
    );
    assert!(off.contains("Checking your browser") && off.contains("detomate-challenge"));
}

#[tokio::test]
async fn service_paths_are_open_but_path_tricks_and_untrusted_peers_are_not() {
    let env = Env::new(HOSTING);
    let via = |uri: &'static str, peer: &'static str| {
        let env = &env;
        async move {
            env.get(
                "/__detomate/check",
                peer,
                &[("x-forwarded-for", HOSTING_IP), ("x-forwarded-uri", uri)],
            )
            .await
            .status
        }
    };
    for open in [
        "/__detomate/a/loader.js",
        "/__detomate/api/answer",
        "/__detomate",
        "/__detomate/r/x/s.css?q=1",
    ] {
        assert_eq!(via(open, PROXY).await, StatusCode::OK, "{open}");
    }
    for closed in [
        "/__detomate/../admin",
        "/__detomate/%2e%2e/admin",
        "/__detomate/a/..\\x",
        "/__detomate/./../x",
        "/__detomatex/a",
        "//__detomate/a",
        "/other",
    ] {
        assert_eq!(
            via(closed, PROXY).await,
            StatusCode::UNAUTHORIZED,
            "{closed}"
        );
    }
    // An untrusted peer cannot claim the original request was for a service path.
    assert_eq!(
        via("/__detomate/a/loader.js", "192.0.2.50").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn untrusted_peer_cannot_borrow_a_forwarded_identity() {
    let env = Env::new(SKIP_TO_GATE);
    let check = |peer: &'static str, ip: &'static str| {
        let env = &env;
        async move {
            env.get("/__detomate/check", peer, &[("x-forwarded-for", ip)])
                .await
        }
    };
    // Trusted proxy forwarding a hosting address: straight to the gate, which refuses.
    let r = check(PROXY, HOSTING_IP).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.text().contains("Access denied"));
    // The same header from a peer nobody trusts is just a header; the peer is a home address.
    assert_eq!(
        check("203.0.113.77", HOSTING_IP).await.status,
        StatusCode::UNAUTHORIZED
    );
    // And a spoofed leftmost entry does not hide the real (rightmost untrusted) client.
    let spoofed = format!("{HOME_IP}, {HOSTING_IP}");
    let r = env
        .get("/__detomate/check", PROXY, &[("x-forwarded-for", &spoofed)])
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn gate_redirect_carries_a_gate_token_that_is_not_a_pass() {
    let env = Env::with_gates(SKIP_TO_GATE, GateSet::new(vec![Box::new(RedirectGate)]));
    let r = env
        .get(
            "/__detomate/check",
            PROXY,
            &[("x-forwarded-for", HOSTING_IP)],
        )
        .await;
    assert_eq!(r.status, StatusCode::FOUND);
    let loc = r.header("location").unwrap();
    let note = loc
        .strip_prefix("https://gate.example/start?x=1&detomate_token=")
        .expect(loc);
    let v = env
        .post(
            "/__detomate/api/verify",
            BROWSER,
            &json!({"v": 1, "pass": note}),
        )
        .await
        .json();
    assert_eq!(
        (v["ok"].clone(), v["gate"].clone(), v["band"].clone()),
        (json!(false), json!(true), json!(3))
    );
    assert_eq!(v["exp"], (T0 / 1000 + 300));

    // Handed back as the pass cookie by the same client it opens nothing.
    let cookie = format!("detomate_pass={note}");
    let again = env
        .get(
            "/__detomate/check",
            PROXY,
            &[("x-forwarded-for", HOSTING_IP), ("cookie", &cookie)],
        )
        .await;
    assert_eq!(again.status, StatusCode::FOUND);
    let asked = env
        .get("/__detomate/api/pass", BROWSER, &[("cookie", &cookie)])
        .await
        .json();
    assert_eq!(asked["ok"], false);

    let next = env
        .send(request(
            "POST",
            "/__detomate/api/start",
            PROXY,
            &[("x-forwarded-for", HOSTING_IP)],
            br#"{"v":1}"#.to_vec(),
        ))
        .await
        .json();
    assert_eq!(next["next"], "gate");
    assert!(
        next["url"]
            .as_str()
            .unwrap()
            .starts_with("https://gate.example/start?x=1&detomate_token=")
    );
}

// ---- stage 2 ----

#[tokio::test]
async fn interstitial_flow_passes_and_sets_the_admission_cookie() {
    let env = Env::new(PROBE_PASS);
    let r = env.check("/page", &[]).await;
    let probe = r.challenge();
    let load = probe["load"].as_str().unwrap().to_owned();
    assert_eq!(
        probe["bits"], 5,
        "unknown client at score 0.5 in a 4..6 range"
    );

    // Per-load sub-resources.
    let p = format!("/__detomate/r/{load}");
    for (file, ct, kind) in [
        ("s.css", "text/css; charset=utf-8", "css"),
        ("b.js", "text/javascript; charset=utf-8", "js"),
        ("i.gif", "image/gif", "gif"),
        ("f.ico", "image/x-icon", "ico"),
    ] {
        let r = env.get(&format!("{p}/{file}"), BROWSER, &[]).await;
        assert_eq!(r.status, StatusCode::OK, "{file}");
        assert_eq!(r.header("content-type"), Some(ct));
        assert_eq!(r.header("cache-control"), Some("no-store"));
        match kind {
            "js" => assert!(
                r.text()
                    .starts_with(&format!("window.__detomate_load=\"{load}\";")),
                "{}",
                r.text()
            ),
            "gif" => {
                assert!(r.body.starts_with(b"GIF89a\x01\x00\x01\x00") && r.body.ends_with(&[0x3b]))
            }
            "ico" => {
                assert_eq!(&r.body[..6], &[0, 0, 1, 0, 1, 0]);
                let size = u32::from_le_bytes(r.body[14..18].try_into().unwrap()) as usize;
                let offset = u32::from_le_bytes(r.body[18..22].try_into().unwrap()) as usize;
                assert_eq!(offset + size, r.body.len());
            }
            _ => assert!(r.text().contains("font-family")),
        }
    }
    assert_eq!(
        env.get(&format!("{p}/nope.txt"), BROWSER, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    // Unknown loads still get the asset.
    assert_eq!(
        env.get("/__detomate/r/unknownload/s.css", BROWSER, &[])
            .await
            .status,
        StatusCode::OK
    );

    env.advance(50);
    let h = hit_hidden(&env, &probe).await;
    assert_eq!(h.status, StatusCode::NO_CONTENT);
    assert!(h.body.is_empty());
    env.advance(50);

    let answer = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let body = answer.json();
    assert_eq!(
        (
            body["v"].clone(),
            body["next"].clone(),
            body["trust"].clone()
        ),
        (json!(1), json!("pass"), json!("full"))
    );
    assert_eq!(body["exp"], T0 / 1000 + 3600);
    let cookie = answer.header("set-cookie").unwrap().to_owned();
    assert!(cookie.starts_with(&format!("detomate_pass={}", body["pass"].as_str().unwrap())));
    for attr in [
        "Path=/",
        "Max-Age=3600",
        "HttpOnly",
        "SameSite=Lax",
        "Secure",
    ] {
        assert!(cookie.contains(attr), "{cookie}");
    }

    // The cookie is the admission ticket.
    let pair = cookie.split(';').next().unwrap();
    let ok = env
        .check("/page", &[("cookie", &format!("a=b; {pair}; c=d"))])
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.header("x-detomate-pass"), Some("1"));
    assert_eq!(ok.header("x-detomate-band"), Some("1"));
    let tampered = pair.replace('.', ".A");
    assert_eq!(
        env.check("/page", &[("cookie", &tampered)]).await.status,
        StatusCode::UNAUTHORIZED
    );

    // The same answer again.
    let replay = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(
        (replay.status, replay.json()["error"].clone()),
        (StatusCode::CONFLICT, json!("replayed"))
    );

    // Notes verify through the API, and only through our own secret.
    let v = env
        .post(
            "/__detomate/api/verify",
            BROWSER,
            &json!({"v": 1, "pass": body["pass"]}),
        )
        .await
        .json();
    assert_eq!(
        (v["ok"].clone(), v["band"].clone(), v["exp"].clone()),
        (json!(true), json!(1), body["exp"].clone())
    );
    let bad = env
        .post(
            "/__detomate/api/verify",
            BROWSER,
            &json!({"v": 1, "pass": tampered_note(&body)}),
        )
        .await
        .json();
    assert_eq!(bad, json!({"v": 1, "ok": false}));

    // One probe-stage exit so far.
    let mix = env
        .get(
            "/__detomate/admin/mix",
            BROWSER,
            &[("authorization", "Bearer sekrit")],
        )
        .await
        .json();
    assert_eq!(
        (mix["total"].clone(), mix["passed_probe"].clone()),
        (json!(1), json!(1.0))
    );
}

fn tampered_note(body: &Value) -> String {
    // Not the last character: its low bits can be base64 padding that decoding ignores.
    let mut n = body["pass"].as_str().unwrap().to_owned();
    let i = n.len() / 2;
    let c = if n.as_bytes()[i] == b'A' { "B" } else { "A" };
    n.replace_range(i..=i, c);
    n
}

#[tokio::test]
async fn widget_start_issues_a_challenge_and_answer_returns_the_note_without_a_cookie() {
    let env = Env::new(PROBE_PASS);
    let start = env
        .send(request(
            "POST",
            "/__detomate/api/start",
            BROWSER,
            &[("user-agent", CHROME)],
            br#"{"v":1}"#.to_vec(),
        ))
        .await;
    assert_eq!(start.status, StatusCode::OK);
    assert!(start.header("set-cookie").is_none());
    let probe = start.json();
    assert_eq!(probe["next"], "probe");
    env.advance(100);
    hit_hidden(&env, &probe).await;
    let r = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "widget", &s0(), s1()),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(r.header("set-cookie").is_none());
    let pass = r.json();
    assert_eq!(pass["next"], "pass");
    let v = env
        .post(
            "/__detomate/api/verify",
            BROWSER,
            &json!({"v": 1, "pass": pass["pass"]}),
        )
        .await
        .json();
    assert_eq!(v["ok"], true);
}

#[tokio::test]
async fn failing_the_probe_refuses_through_the_gate_path() {
    // Without a heavy stage, a client that fails the probe but is not blocked goes to the
    // cheapest gate; there is none here.
    let env = Env::new(&heavy_off(&high_at(PROBE_PASS, "0.5")));
    let probe = env.check("/", &[]).await.challenge();
    // The hidden URL fetched within the same millisecond as the HTML: faster than any round trip.
    hit_hidden(&env, &probe).await;
    env.advance(100);
    let r = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!({"v": 1, "next": "refuse"}));
    assert!(r.header("set-cookie").is_none());
}

#[tokio::test]
async fn bad_answers_are_rejected_without_burning_the_challenge() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    let other = env.check("/", &[]).await.challenge();
    env.advance(100);
    hit_hidden(&env, &probe).await;
    let url = "/__detomate/api/answer";
    let good = answer_body(&probe, "widget", &s0(), s1());
    let error = |r: Resp, status: StatusCode, code: &str| {
        assert_eq!(
            (r.status, r.json()),
            (status, json!({"v": 1, "error": code}))
        );
    };
    let with = |f: &dyn Fn(&mut Value)| {
        let mut b = good.clone();
        f(&mut b);
        b
    };

    // Not the contract's fault: all of these leave the challenge redeemable.
    error(
        env.post(
            url,
            BROWSER,
            &with(&|b| b["nonces"] = json!([0, 1, 2, 3, 4, 5, 6, 7])),
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "bad_solution",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["nonces"] = json!([])))
            .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "bad_solution",
    );
    error(
        env.post(
            url,
            BROWSER,
            &with(&|b| b["s0"] = json!(B64.encode(b"{\"clock_tz_consistency\":{}}"))),
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "bad_solution",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["load"] = other["load"].clone()))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(
            url,
            BROWSER,
            &with(&|b| b["load"] = json!("nosuchloadnosuchload00")),
        )
        .await,
        StatusCode::NOT_FOUND,
        "unknown_load",
    );
    let mut chal = probe["chal"].as_str().unwrap().to_owned();
    chal.replace_range(chal.len() - 2.., "AA");
    error(
        env.post(url, BROWSER, &with(&|b| b["chal"] = json!(chal)))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(
            url,
            BROWSER,
            &with(&|b| b["chal"] = json!("x".repeat(5000))),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["v"] = json!(2))).await,
        StatusCode::BAD_REQUEST,
        "unsupported",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["mode"] = json!("other")))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["nonces"] = json!([1.5])))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(
            url,
            BROWSER,
            &with(&|b| b["nonces"] = json!([9007199254740992u64])),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["nonces"] = json!(vec![0; 33])))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.post(url, BROWSER, &with(&|b| b["s0"] = json!("!!!")))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        env.send(request("POST", url, BROWSER, &[], b"not json".to_vec()))
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );

    // Reserved server keys anywhere, in either half, and the same key in both halves.
    let (probe_ref, env_ref) = (&probe, &env);
    let reserved = |s0: Value, s1: Value| async move {
        let body = answer_body(probe_ref, "widget", &s0, s1);
        env_ref.post(url, BROWSER, &body).await
    };
    error(
        reserved(json!({"clock_tz_consistency": {"srv_dt_ms": 1}}), s1()).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        reserved(s0(), json!({"hash_rate_vs_device": {"hps": 1e12}})).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        reserved(
            json!({"unknown_module": {"deep": [{"html_age_ms": 1}]}}),
            s1(),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        reserved(s0(), json!({"clock_tz_consistency": {"p0": 1.0}})).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    error(
        reserved(json!({"clock_tz_consistency": 5}), s1()).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );

    // Body size: declared and undeclared.
    let big = json!({"v": 1, "pad": "x".repeat(17 * 1024)});
    error(
        env.post(url, BROWSER, &big).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
    );
    let mut streamed = request("POST", url, BROWSER, &[], serde_json::to_vec(&big).unwrap());
    streamed.headers_mut().remove("content-length");
    error(
        env.send(streamed).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
    );
    let huge_small = json!({"v": 1, "pad": "x".repeat(2000)});
    error(
        env.post("/__detomate/api/verify", BROWSER, &huge_small)
            .await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
    );

    // Unknown modules and nested junk are dropped quietly; the untouched challenge still works.
    let mut ok = good.clone();
    ok["s1"] = json!({"clock_tz_consistency": {"ts1": 101}, "nonexistent": {"a": [1, 2]}});
    let r = env.post(url, BROWSER, &ok).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json()["next"], "pass");
}

#[tokio::test]
async fn expired_challenge_is_reported_as_expired() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    // The challenge lives to a whole second; its load half a second longer.
    env.advance(299_700);
    let r = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "widget", &s0(), s1()),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (StatusCode::GONE, json!("expired"))
    );
    env.advance(400);
    let r = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "widget", &s0(), s1()),
        )
        .await;
    assert_eq!(r.json()["error"], "unknown_load");
}

#[tokio::test]
async fn record_mode_shows_what_the_server_injected() {
    let toml = format!("{PROBE_PASS}\n[record]\ndir = \"x\"\n");
    let env = Env::new(&toml);
    let probe = env
        .check("/", &[("x-detomate-label", "test-1")])
        .await
        .challenge();
    env.advance(40);
    hit_hidden(&env, &probe).await;
    env.advance(60);
    let r = env
        .send(request(
            "POST",
            "/__detomate/api/answer",
            BROWSER,
            &[("x-detomate-label", "test-1")],
            serde_json::to_vec(&answer_body(&probe, "widget", &s0(), s1())).unwrap(),
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let dir = env.dir.path().join("record");
    let mut files = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1);
    let text = std::fs::read_to_string(files.pop().unwrap()).unwrap();
    assert!(!text.contains(BROWSER));
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        (lines[0]["stage"].clone(), lines[0]["label"].clone()),
        (json!("passive"), json!("test-1"))
    );
    let cli = &lines[1]["cli"];
    assert_eq!(cli["clock_tz_consistency"]["srv_dt_ms"], 100);
    assert_eq!(cli["clock_tz_consistency"]["ts0"], 1);
    assert_eq!(cli["clock_tz_consistency"]["ts1"], 101);
    // The load is a check page's, so it has an age even though the client called itself a widget.
    assert_eq!(cli["resource_fetch_coherence"]["html_age_ms"], 100);
    assert_eq!(lines[1]["src"], "interstitial");
    // The work the solver did (the last nonce plus one, derived by the server), over the 100 ms
    // from the challenge's issue to the answer.
    let hashes = cli["hash_rate_vs_device"]["hashes"].as_f64().unwrap();
    assert!(hashes >= 8.0);
    // Equal up to float rounding: which way the last digit falls depends on the (random) nonce count.
    let hps = cli["hash_rate_vs_device"]["hps"].as_f64().unwrap();
    let want = hashes / (100.0 / 1000.0);
    assert!((hps - want).abs() <= want * 1e-9, "{hps} vs {want}");
}

// ---- per-visit randomness (docs/contracts/randomness.md) ----

/// The profile `p` of a probe object, checked against section 2: 8 and 2 distinct, ascending,
/// in-range values.
fn profile_of(probe: &Value) -> (Vec<u64>, Vec<u64>) {
    let list = |k: &str, n: usize, pool: u64| {
        let v: Vec<u64> = probe["p"][k]
            .as_array()
            .unwrap_or_else(|| panic!("no p.{k} in {probe}"))
            .iter()
            .map(|x| x.as_u64().unwrap())
            .collect();
        assert_eq!(v.len(), n, "{k}");
        assert!(v.windows(2).all(|w| w[0] < w[1]), "{k} ascending, distinct");
        assert!(v.iter().all(|&x| x < pool), "{k} in range");
        v
    };
    let keys: Vec<_> = probe["p"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["g", "s"]);
    (list("g", 8, 25), list("s", 2, 64))
}

#[tokio::test]
async fn every_probe_carries_a_valid_profile_that_differs_between_loads() {
    let env = Env::new(PROBE_PASS);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..12 {
        // The interstitial's embedded JSON.
        let probe = env.check("/", &[]).await.challenge();
        seen.insert(profile_of(&probe));
    }
    for _ in 0..12 {
        // The widget's `Next`.
        let r = env
            .send(request(
                "POST",
                "/__detomate/api/start",
                BROWSER,
                &[("user-agent", CHROME)],
                br#"{"v":1}"#.to_vec(),
            ))
            .await;
        let probe = r.json();
        assert_eq!(probe["next"], "probe");
        seen.insert(profile_of(&probe));
    }
    assert!(seen.len() > 1, "24 loads, one profile: {seen:?}");
}

#[tokio::test]
async fn the_heavy_challenge_carries_no_profile() {
    let env = Env::new(HEAVY);
    let (probe, r) = probe_answered(&env, "widget").await;
    assert!(probe["p"].is_object());
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    assert!(next.get("p").is_none(), "{next}");
}

/// The `cli` of the probe line of a record-mode answer to `probe` with `s0`.
async fn answered_cli(env: &Env, probe: &Value, s0: &Value) -> Value {
    let r = env
        .send(request(
            "POST",
            ANSWER,
            BROWSER,
            &[("x-detomate-label", "test-1"), ("user-agent", CHROME)],
            serde_json::to_vec(&answer_body(probe, "widget", s0, s1())).unwrap(),
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    record_lines(env)
        .into_iter()
        .find(|l| l["stage"] == "probe")
        .expect("a probe line")["cli"]
        .clone()
}

fn gl_s0(gl: Value) -> Value {
    let mut s0 = s0();
    s0["gl_signature"] = gl;
    s0
}

#[tokio::test]
async fn gl_signature_is_cut_to_what_was_asked_and_gets_the_asked_key() {
    let env = Env::new(&with_record(PROBE_PASS));
    let probe = env
        .check("/", &[("x-detomate-label", "test-1")])
        .await
        .challenge();
    let (g, s) = profile_of(&probe);
    let g_unasked = (0..25u64).find(|i| !g.contains(i)).unwrap();
    let s_unasked = (0..64u64).find(|i| !s.contains(i)).unwrap();
    let (g0, g1, s0_, s1_) = (
        g[0].to_string(),
        g[1].to_string(),
        s[0].to_string(),
        s[1].to_string(),
    );
    let long = "x".repeat(33);
    let page = json!({
        "g": {g0.clone(): "8192", g1.clone(): long, g_unasked.to_string(): "5", "junk": "1"},
        "s": {s0_.clone(): "d88c0103", s1_.clone(): "D88C0103", s_unasked.to_string(): "0cc6c156"},
        "extra": "x",
    });
    let worker = json!({
        "g": {g0.clone(): "x".repeat(32), g1.clone(): 5},
        "s": {s0_.clone(): "0cc6c1561", s1_.clone(): "0cc6c156"},
    });
    let gl = json!({"r": "r".repeat(300), "page": page, "worker": worker, "zzz": 1, "asked": {"g": [1]}});
    env.advance(100);
    let cli = answered_cli(&env, &probe, &gl_s0(gl)).await;
    let got = &cli["gl_signature"];
    assert_eq!(
        got,
        &json!({
            "r": "r".repeat(200),
            "page": {"g": {g0.clone(): "8192"}, "s": {s0_.clone(): "d88c0103"}},
            "worker": {"g": {g0: "x".repeat(32)}, "s": {s1_: "0cc6c156"}},
            "asked": {"g": g, "s": s},
        })
    );
}

#[tokio::test]
async fn a_load_without_a_profile_drops_the_gl_signature_payload() {
    let env = Env::new(&with_record(PROBE_PASS));
    // A load as an older process would have left it: no profile.
    let load = env.flow.loads.create(env.now());
    let ctx: [u8; 32] = Sha256::digest(load.as_bytes()).into();
    let chal = env
        .flow
        .tokens
        .issue_challenge(detomate_proto::Stage::Probe, 4, 8, Some(&ctx), env.now())
        .unwrap();
    let open = env.flow.tokens.open_challenge(&chal, env.now()).unwrap();
    let probe = json!({
        "load": load, "chal": chal, "bits": 4, "count": 8,
        "prefix": B64.encode(open.work.prefix()),
    });
    env.advance(100);
    let gl = json!({"r": "x", "page": {"g": {"0": "8192"}}});
    let cli = answered_cli(&env, &probe, &gl_s0(gl)).await;
    assert!(cli["gl_signature"].is_null(), "{cli}");
    assert_eq!(cli["clock_tz_consistency"]["ts0"], 1);
}

#[tokio::test]
async fn static_assets_include_the_shared_webgl_reader() {
    let env = Env::new(HOSTING);
    let assets = env.dir.path().join("assets");
    std::fs::write(assets.join("glpool.js"), "export {};").unwrap();
    let r = env.get("/__detomate/a/glpool.js", BROWSER, &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(r.text(), "export {};");
}

// ---- stage 3 ----

const ANSWER: &str = "/__detomate/api/answer";
const HEAVY_API: &str = "/__detomate/api/heavy";
/// Hash rate of the probe in these tests: 8 x 2^4 = 128 hashes in the 100 ms before the answer.
const PROBE_HPS: f64 = 128.0 / (100.0 / 1000.0);

/// A clean client answers its probe 100 ms after the challenge was issued. Returns the probe and
/// the `Next` that came back.
async fn probe_answered(env: &Env, mode: &str) -> (Value, Resp) {
    let probe = env.check("/", &[]).await.challenge();
    env.advance(100);
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, mode, &s0(), s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    (probe, r)
}

/// Solve the puzzle of a `heavy` Next.
fn solve_heavy(next: &Value) -> (HeavyPuzzle, Vec<u64>) {
    let prefix: [u8; 16] = B64
        .decode(next["prefix"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let p = HeavyPuzzle::new(
        prefix,
        next["bits"].as_u64().unwrap() as u8,
        next["count"].as_u64().unwrap() as u8,
        next["mem"].as_u64().unwrap() as u8,
    )
    .unwrap();
    let nonces = detomate_pow::solve_heavy(&p, [0; 32]);
    (p, nonces)
}

fn heavy_body(next: &Value, mode: &str, nonces: &[u64]) -> Value {
    json!({"v": 1, "mode": mode, "load": next["load"], "chal": next["chal"], "nonces": nonces})
}

/// Milliseconds a solver hashing at the probe's rate needs for these nonces.
fn at_probe_rate_ms(p: &HeavyPuzzle, nonces: &[u64]) -> u64 {
    (detomate_pow::heavy_hashes(p, nonces).unwrap() / PROBE_HPS * 1000.0).round() as u64
}

async fn mix(env: &Env) -> Value {
    env.get(
        "/__detomate/admin/mix",
        BROWSER,
        &[("authorization", "Bearer sekrit")],
    )
    .await
    .json()
}

fn error_of(r: &Resp) -> (StatusCode, Value) {
    (r.status, r.json()["error"].clone())
}

/// `HEAVY` with the network module on and room above the base difficulty for the proxy scaling.
const HEAVY_PROXY: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[service]
admin_token = "sekrit"
[stage2]
min_bits = 4
max_bits = 4
[heavy]
target_ms = 1
mem_log2 = 10
count = 2
min_bits = 2
max_bits = 8
[engine.modules.asn_geo_rdns]
mode = "on"
[engine.modules.hidden_url_timing]
mode = "on"
[engine.threshold.explicit]
low = 0.42
high = 0.95
"#;

/// Bits of the heavy puzzle a client at `ip` is given (its own address, so not a trusted proxy).
async fn heavy_bits_for(toml: &str, ip: &str) -> u64 {
    let env = Env::new(toml);
    let r = env
        .get(
            "/__detomate/check",
            PROXY,
            &[
                ("x-forwarded-for", ip),
                ("x-forwarded-uri", "/"),
                ("user-agent", CHROME),
            ],
        )
        .await;
    let probe = r.challenge();
    env.advance(100);
    let r = env
        .post(
            ANSWER,
            ip,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let next = r.json();
    assert_eq!(next["next"], "heavy", "{next}");
    next["bits"].as_u64().unwrap()
}

#[tokio::test]
async fn a_proxy_looking_client_gets_a_bigger_heavy_puzzle() {
    let home = heavy_bits_for(HEAVY_PROXY, BROWSER).await;
    let hosting = heavy_bits_for(HEAVY_PROXY, HOSTING_IP).await;
    assert_eq!(home, 2, "no proxy evidence adds nothing to the base");
    assert!(hosting > home, "hosting {hosting} vs home {home}");
    assert!(
        hosting <= 2 + 4,
        "capped at the configured extra bits: {hosting}"
    );
    // Switching the scaling off gives both the base difficulty.
    let off = HEAVY_PROXY.replace(
        "max_bits = 8
",
        "max_bits = 8
proxy_bits_per_nat = 0.0
",
    );
    assert_eq!(heavy_bits_for(&off, HOSTING_IP).await, 2);
    // The total never passes `max_bits`.
    let tight = HEAVY_PROXY.replace("max_bits = 8", "max_bits = 2");
    assert_eq!(heavy_bits_for(&tight, HOSTING_IP).await, 2);
}

#[tokio::test]
async fn a_client_that_pays_the_heavy_puzzle_is_let_in_with_low_trust() {
    let env = paid_env(HEAVY);
    let (_, r) = probe_answered(&env, "interstitial").await;
    // Still in the funnel: no note, no cookie, nothing counted yet.
    assert!(r.header("set-cookie").is_none());
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let mut keys: Vec<_> = next.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "api", "bits", "chal", "count", "load", "mem", "next", "prefix", "ttl_s", "up", "v"
        ]
    );
    assert_eq!(
        (
            next["v"].clone(),
            next["api"].clone(),
            next["bits"].clone(),
            next["count"].clone(),
            next["mem"].clone(),
            next["ttl_s"].clone(),
        ),
        (
            json!(1),
            json!("/__detomate/api/heavy"),
            json!(2),
            json!(2),
            json!(10),
            json!(300)
        )
    );
    assert_eq!(next["load"].as_str().unwrap().len(), 22);
    assert_eq!(
        B64.decode(next["prefix"].as_str().unwrap()).unwrap().len(),
        16
    );
    assert_eq!(mix(&env).await["total"], 0);

    let (p, nonces) = solve_heavy(&next);
    env.advance(at_probe_rate_ms(&p, &nonces));
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &heavy_body(&next, "interstitial", &nonces),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let body = r.json();
    assert_eq!(
        (body["next"].clone(), body["trust"].clone()),
        (json!("pass"), json!("low"))
    );
    let cookie = r.header("set-cookie").unwrap();
    assert!(cookie.starts_with(&format!("detomate_pass={}", body["pass"].as_str().unwrap())));
    let ok = env
        .check("/page", &[("cookie", cookie.split(';').next().unwrap())])
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    let m = mix(&env).await;
    // Under `high` no gate is consulted.
    assert_eq!(
        (m["total"].clone(), m["gated"].clone()),
        (json!(1), json!(0.0))
    );
}

#[tokio::test]
async fn the_widget_gets_the_note_in_json_without_a_cookie() {
    let env = paid_env(HEAVY);
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (p, nonces) = solve_heavy(&next);
    env.advance(at_probe_rate_ms(&p, &nonces));
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(r.header("set-cookie").is_none());
    let pass = r.json();
    assert_eq!(pass["next"], "pass");
    let v = env
        .post(
            "/__detomate/api/verify",
            BROWSER,
            &json!({"v": 1, "pass": pass["pass"]}),
        )
        .await
        .json();
    assert_eq!(v["ok"], true);
}

#[tokio::test]
async fn a_client_whose_heavy_solve_outruns_its_probe_goes_to_the_gate() {
    let env = Env::with_gates(
        &outrun_refuses(HEAVY),
        GateSet::new(vec![Box::new(RedirectGate)]),
    );
    let (_, r) = probe_answered(&env, "interstitial").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let (_, nonces) = solve_heavy(&next);
    // The solve took 1 ms: thousands of times what its own probe rate allows.
    env.advance(1);
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &heavy_body(&next, "interstitial", &nonces),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let body = r.json();
    assert_eq!(body["next"], "gate");
    assert!(
        body["url"]
            .as_str()
            .unwrap()
            .starts_with("https://gate.example/start?x=1&detomate_token=")
    );
    assert!(r.header("set-cookie").is_none());
    let m = mix(&env).await;
    assert_eq!(
        (m["total"].clone(), m["gated"].clone()),
        (json!(1), json!(1.0))
    );
}

#[tokio::test]
async fn without_a_gate_a_failed_heavy_stage_refuses() {
    let env = Env::new(&outrun_refuses(HEAVY));
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (_, nonces) = solve_heavy(&next);
    env.advance(1);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.json(), json!({"v": 1, "next": "refuse"}));
}

#[tokio::test]
async fn with_heavy_off_the_client_goes_straight_to_the_cheapest_gate() {
    let toml = heavy_off(&high_at(HEAVY, "0.5"));
    let env = Env::with_gates(&toml, GateSet::new(vec![Box::new(RedirectGate)]));
    let (probe, r) = probe_answered(&env, "interstitial").await;
    let body = r.json();
    assert_eq!(body["next"], "gate");
    assert!(body["url"].as_str().unwrap().contains("detomate_token="));
    let m = mix(&env).await;
    assert_eq!(
        (m["total"].clone(), m["gated"].clone()),
        (json!(1), json!(1.0))
    );
    // The load was consumed and nothing was left to answer at heavy.
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &heavy_body(&probe, "interstitial", &[0, 1]),
        )
        .await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));

    // No gate configured: refuse, as before.
    let env = Env::new(&toml);
    let (_, r) = probe_answered(&env, "interstitial").await;
    assert_eq!(r.json(), json!({"v": 1, "next": "refuse"}));
}

#[tokio::test]
async fn a_probe_answer_that_ended_the_funnel_cannot_be_resubmitted_to_heavy() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    env.advance(100);
    hit_hidden(&env, &probe).await;
    env.advance(100);
    let answer = answer_body(&probe, "widget", &s0(), s1());
    let r = env.post(ANSWER, BROWSER, &answer).await;
    assert_eq!(r.json()["next"], "pass");
    let nonces = answer["nonces"].clone();
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &json!({"v": 1, "mode": "widget", "load": probe["load"], "chal": probe["chal"], "nonces": nonces}),
        )
        .await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
}

#[tokio::test]
async fn challenges_only_work_at_their_own_stage() {
    let env = paid_env(HEAVY);
    let (probe, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (p, nonces) = solve_heavy(&next);

    // The probe's challenge at heavy: the load is waiting for heavy, the token is the wrong kind.
    let probe_nonces = answer_body(&probe, "widget", &s0(), s1())["nonces"].clone();
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &json!({"v": 1, "mode": "widget", "load": probe["load"], "chal": probe["chal"], "nonces": probe_nonces}),
        )
        .await;
    assert_eq!(
        error_of(&r),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );

    // The heavy challenge at the probe endpoint, with a signals hash it could never match.
    let mut as_probe = answer_body(&probe, "widget", &s0(), s1());
    as_probe["chal"] = next["chal"].clone();
    as_probe["nonces"] = json!(nonces);
    let r = env.post(ANSWER, BROWSER, &as_probe).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );

    // Another load's heavy token is bound to that load.
    let (other, _) = probe_answered(&env, "widget").await;
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &json!({"v": 1, "mode": "widget", "load": other["load"], "chal": next["chal"], "nonces": nonces}),
        )
        .await;
    assert_eq!(
        error_of(&r),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );
    let r = env
        .post(
            HEAVY_API,
            BROWSER,
            &json!({"v": 1, "mode": "widget", "load": "nosuchloadnosuchload00", "chal": next["chal"], "nonces": nonces}),
        )
        .await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));

    // None of that spent the real one.
    env.advance(at_probe_rate_ms(&p, &nonces));
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.json()["next"], "pass");
}

#[tokio::test]
async fn a_wrong_heavy_answer_burns_nothing_and_a_right_one_only_counts_once() {
    let env = paid_env(&HEAVY.replace("[heavy]\n", "[heavy]\nmax_wrong_answers = 8\n"));
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (p, nonces) = solve_heavy(&next);
    let bad_nonce = (0..)
        .find(|&n| {
            detomate_pow::heavy_hash(&p, &[0; 32], n)[0].leading_zeros() < u32::from(p.bits())
        })
        .unwrap();
    for wrong in [
        json!([]),
        json!(&nonces[..1]),
        json!([nonces[1], nonces[0]]),
        json!([bad_nonce, bad_nonce + 1_000_000]),
    ] {
        let mut body = heavy_body(&next, "widget", &[]);
        body["nonces"] = wrong;
        let r = env.post(HEAVY_API, BROWSER, &body).await;
        assert_eq!(
            error_of(&r),
            (StatusCode::UNPROCESSABLE_ENTITY, json!("bad_solution"))
        );
    }
    let m = mix(&env).await;
    assert_eq!(m["total"], 0);

    env.advance(at_probe_rate_ms(&p, &nonces));
    let good = heavy_body(&next, "widget", &nonces);
    let r = env.post(HEAVY_API, BROWSER, &good).await;
    assert_eq!(r.json()["next"], "pass");
    let again = env.post(HEAVY_API, BROWSER, &good).await;
    assert_eq!(error_of(&again), (StatusCode::CONFLICT, json!("replayed")));
    assert_eq!(mix(&env).await["total"], 1);
}

#[tokio::test]
async fn a_heavy_answer_has_as_long_as_its_challenge_not_as_long_as_the_load() {
    let env = paid_env(HEAVY);
    let probe = env.check("/", &[]).await.challenge();
    // Close to the end of the probe challenge's life; the load is as old.
    env.advance(250_000);
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let (_, nonces) = solve_heavy(&next);

    // 450 s after the load was created, 200 s after the heavy challenge: the load is still there
    // (a wrong answer reaches the solution check).
    env.advance(200_000);
    let wrong = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &[]))
        .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    // 301 s after the heavy challenge was issued: it and the load are gone.
    env.advance(101_000);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
}

#[tokio::test]
async fn heavy_requests_are_bounded_and_versioned() {
    let env = paid_env(HEAVY);
    let big = format!(
        r#"{{"v":1,"mode":"widget","load":"{}","chal":"x","nonces":[]}}"#,
        "a".repeat(5000)
    );
    let r = env
        .send(request("POST", HEAVY_API, BROWSER, &[], big.into_bytes()))
        .await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    for (body, status, code) in [
        ("not json", StatusCode::BAD_REQUEST, "bad_request"),
        (r#"{"v":2}"#, StatusCode::BAD_REQUEST, "unsupported"),
        (
            r#"{"v":1,"mode":"widget","load":"l","chal":"c","nonces":[1,2,3,4,5,6,7,8,9]}"#,
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
        (
            r#"{"v":1,"mode":"widget","load":"l","chal":"c","nonces":[9007199254740992]}"#,
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
        (
            r#"{"v":1,"mode":"widget","load":"l","chal":"c"}"#,
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
    ] {
        let r = env
            .send(request(
                "POST",
                HEAVY_API,
                BROWSER,
                &[],
                body.as_bytes().to_vec(),
            ))
            .await;
        assert_eq!(error_of(&r), (status, json!(code)), "{body}");
    }
    assert_eq!(
        env.get(HEAVY_API, BROWSER, &[]).await.status,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn the_heavy_answer_is_recorded_with_what_the_server_injected() {
    let toml = format!("{HEAVY}\n[record]\ndir = \"x\"\n");
    let env = paid_env(&toml);
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (p, nonces) = solve_heavy(&next);
    let ms = at_probe_rate_ms(&p, &nonces);
    env.advance(ms);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.json()["next"], "pass");
    let dir = env.dir.path().join("record");
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(!text.contains(BROWSER));
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let stages: Vec<_> = lines.iter().map(|l| l["stage"].clone()).collect();
    assert_eq!(stages, [json!("passive"), json!("probe"), json!("heavy")]);
    let cli = &lines[2]["cli"];
    // What the probe was scored on is scored again, with the heavy evidence added.
    assert_eq!(cli["clock_tz_consistency"]["ts1"], 101);
    // The stage-2 rate is the work actually done over the 100 ms from issue to answer, and the
    // work is
    // recorded next to it.
    let done = cli["hash_rate_vs_device"]["hashes"].as_f64().unwrap();
    assert!(done >= 1.0);
    assert_eq!(
        cli["hash_rate_vs_device"]["hps"].as_f64().unwrap(),
        done / 0.1
    );
    let hashes = detomate_pow::heavy_hashes(&p, &nonces).unwrap();
    assert_eq!(
        cli["heavy_rate_vs_device"]["heavy_hps"],
        hashes / (ms as f64 / 1000.0)
    );
    assert!(cli.get("heavy_rate_vs_probe").is_none());
}

// ---- no script ----

#[tokio::test]
async fn continue_passes_a_client_that_fetched_the_page_resources() {
    let env = Env::new(NO_SCRIPT);
    let probe = env.check("/page?a=b", &[]).await.challenge();
    let load = probe["load"].as_str().unwrap();
    for f in ["s.css", "b.js", "i.gif", "f.ico"] {
        env.get(&format!("/__detomate/r/{load}/{f}"), BROWSER, &[])
            .await;
    }
    env.get(
        probe["hi"].as_str().unwrap(),
        BROWSER,
        &[("sec-fetch-dest", "image")],
    )
    .await;
    env.advance(5_000);
    let uri = format!("/__detomate/continue?l={load}&r=%2Fpage%3Fa%3Db");
    let r = env.get(&uri, BROWSER, &[("user-agent", CHROME)]).await;
    assert_eq!(r.status, StatusCode::FOUND, "{}", r.text());
    assert_eq!(r.header("location"), Some("/page?a=b"));
    let cookie = r.header("set-cookie").unwrap();
    assert!(cookie.starts_with("detomate_pass=") && cookie.contains("HttpOnly"));
    assert_eq!(
        env.check("/page", &[("cookie", cookie.split(';').next().unwrap())])
            .await
            .status,
        StatusCode::OK
    );
    // The load is spent.
    assert_eq!(env.get(&uri, BROWSER, &[]).await.status, StatusCode::GONE);
}

#[tokio::test]
async fn continue_refuses_a_client_that_fetched_nothing() {
    let env = Env::new(NO_SCRIPT);
    let probe = env.check("/", &[]).await.challenge();
    env.advance(5_000);
    let r = env
        .get(
            &format!(
                "/__detomate/continue?l={}&r=%2F",
                probe["load"].as_str().unwrap()
            ),
            BROWSER,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.header("set-cookie").is_none());
}

#[tokio::test]
async fn continue_never_redirects_off_site() {
    let env = Env::new(NO_SCRIPT);
    for (raw, expected) in [
        ("%2F%2Fevil.example%2Fx", "/"),
        ("%2F%5Cevil.example", "/"),
        ("https%3A%2F%2Fevil.example", "/"),
        ("javascript%3Aalert(1)", "/"),
        ("%2Fa%0D%0ASet-Cookie%3A%20x%3Dy", "/"),
        ("evil.example", "/"),
        ("", "/"),
        ("%2Fok%2Fpath%3Fq%3D1", "/ok/path?q=1"),
        ("%2F", "/"),
    ] {
        let probe = env.check("/", &[]).await.challenge();
        let load = probe["load"].as_str().unwrap();
        for f in ["s.css", "b.js"] {
            env.get(&format!("/__detomate/r/{load}/{f}"), BROWSER, &[])
                .await;
        }
        env.advance(5_000);
        let r = env
            .get(
                &format!("/__detomate/continue?l={load}&r={raw}"),
                BROWSER,
                &[],
            )
            .await;
        assert_eq!(r.status, StatusCode::FOUND, "{raw}");
        assert_eq!(r.header("location"), Some(expected), "{raw}");
    }
    assert_eq!(
        env.get("/__detomate/continue?l=nope", BROWSER, &[])
            .await
            .status,
        StatusCode::GONE
    );
    assert_eq!(
        env.get("/__detomate/continue", BROWSER, &[]).await.status,
        StatusCode::BAD_REQUEST
    );
}

// ---- hidden URLs ----

#[tokio::test]
async fn hidden_urls_record_what_the_request_looked_like() {
    let env = Env::new(&heavy_off(&high_at(PROBE_PASS, "0.5")));
    let load_of = |p: &Value| p["load"].as_str().unwrap().to_owned();
    // Script variant with correct header, wrong header, and the wrong destination.
    let a = env.check("/", &[]).await.challenge();
    let b = env.check("/", &[]).await.challenge();
    let c = env.check("/", &[]).await.challenge();
    let d = env.check("/", &[]).await.challenge();
    env.advance(100);
    env.get(
        a["h"].as_str().unwrap(),
        BROWSER,
        &[("x-detomate", &load_of(&a))],
    )
    .await;
    env.get(
        b["h"].as_str().unwrap(),
        BROWSER,
        &[("x-detomate", "other")],
    )
    .await;
    env.get(
        c["h"].as_str().unwrap(),
        BROWSER,
        &[("x-detomate", &load_of(&c)), ("sec-fetch-dest", "image")],
    )
    .await;
    // The image variant never counts as script-initiated.
    let r = env
        .get(
            d["hi"].as_str().unwrap(),
            BROWSER,
            &[("x-detomate", &load_of(&d))],
        )
        .await;
    assert_eq!(
        (r.status, r.header("content-type")),
        (StatusCode::OK, Some("image/gif"))
    );
    assert_eq!(
        env.get("/__detomate/h/unknownunknownunknown00", BROWSER, &[])
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.get("/__detomate/h/bad%20id", BROWSER, &[]).await.status,
        StatusCode::NOT_FOUND
    );

    // hidden_url_timing is the only module that is on: a script request with script headers is the
    // one that clears (negative contribution), the others carry bot evidence.
    let mut verdicts = Vec::new();
    for p in [&a, &b, &c] {
        env.advance(10);
        let r = env
            .post(
                "/__detomate/api/answer",
                BROWSER,
                &answer_body(p, "widget", &s0(), s1()),
            )
            .await;
        verdicts.push(r.json()["next"].as_str().unwrap().to_owned());
    }
    assert_eq!(verdicts, ["pass", "refuse", "refuse"]);
}

// ---- operations ----

#[tokio::test]
async fn pass_notes_survive_a_restart_and_die_with_the_secret() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    env.advance(100);
    hit_hidden(&env, &probe).await;
    let r = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    let cookie = cookie_pair(&r);
    let again = env.restarted(PROBE_PASS);
    assert_eq!(
        again.check("/", &[("cookie", &cookie)]).await.status,
        StatusCode::OK
    );
    // A deployment with a different secret file rejects it.
    let other = Env::new(PROBE_PASS);
    assert_eq!(
        other.check("/", &[("cookie", &cookie)]).await.status,
        StatusCode::UNAUTHORIZED
    );
    // An expired note is not a ticket.
    again.advance(3_600_000);
    assert_eq!(
        again.check("/", &[("cookie", &cookie)]).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_compressed_asset_goes_to_clients_that_accept_it() {
    let env = Env::new(HOSTING);
    let assets = env.dir.path().join("assets");
    for (file, body) in [
        ("loader.js", "plain"),
        ("loader.js.br", "br"),
        ("loader.js.zst", "zstd"),
        ("loader.js.gz", "gzip"),
        ("client.js", "plain"),
        ("client.js.gz", "gzip"),
        ("worker.js", "plain"),
    ] {
        std::fs::write(assets.join(file), body).unwrap();
    }
    for (file, accept, body, encoding) in [
        ("loader.js", "gzip, deflate, br, zstd", "br", Some("br")),
        ("loader.js", "gzip, ZSTD;q=0.8", "zstd", Some("zstd")),
        ("loader.js", "br;q=0, zstd;q=0, gzip", "gzip", Some("gzip")),
        ("loader.js", "br;q=0, deflate", "plain", None),
        // No smaller copy was built: the next one the client accepts.
        ("client.js", "br, zstd, gzip", "gzip", Some("gzip")),
        ("worker.js", "br, zstd, gzip", "plain", None),
    ] {
        let r = env
            .get(
                &format!("/__detomate/a/{file}"),
                BROWSER,
                &[("accept-encoding", accept)],
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{file} {accept}");
        assert_eq!(r.text(), body, "{file} {accept}");
        assert_eq!(r.header("content-encoding"), encoding, "{file} {accept}");
        assert_eq!(r.header("vary"), Some("accept-encoding"));
        assert_eq!(
            r.header("content-type"),
            Some("text/javascript; charset=utf-8")
        );
    }
    // A compressed file is not a second way to ask for an asset.
    for file in ["loader.js.br", "loader.js.zst", "loader.js.gz"] {
        let r = env
            .get(&format!("/__detomate/a/{file}"), BROWSER, &[])
            .await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{file}");
    }
}

#[tokio::test]
async fn static_assets_come_from_the_whitelist_only() {
    let env = Env::new(HOSTING);
    let assets = env.dir.path().join("assets");
    std::fs::write(assets.join("loader.js"), "export {};").unwrap();
    std::fs::write(assets.join("client_bg.wasm"), b"\0asm").unwrap();
    std::fs::write(assets.join("secret.js"), "nope").unwrap();
    let r = env.get("/__detomate/a/loader.js", BROWSER, &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(r.header("cache-control"), Some("public, max-age=300"));
    assert_eq!(r.text(), "export {};");
    let w = env.get("/__detomate/a/client_bg.wasm", BROWSER, &[]).await;
    assert_eq!(w.header("content-type"), Some("application/wasm"));
    for bad in [
        "secret.js",
        "worker.js",
        "..%2Fsecret",
        "%2e%2e%2fsecret.js",
        "loader.js%00",
    ] {
        assert_eq!(
            env.get(&format!("/__detomate/a/{bad}"), BROWSER, &[])
                .await
                .status,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn routing_admin_and_methods() {
    let env = Env::new(HOSTING);
    assert_eq!(
        env.get("/__detomate/healthz", BROWSER, &[]).await.text(),
        "ok"
    );
    assert_eq!(
        env.get("/__detomate/nope", BROWSER, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        env.get("/__detomate/api/answer", BROWSER, &[]).await.status,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        env.post("/__detomate/healthz", BROWSER, &json!({}))
            .await
            .status,
        StatusCode::METHOD_NOT_ALLOWED
    );
    // Admin is off without a token.
    let r = env
        .get(
            "/__detomate/admin/mix",
            BROWSER,
            &[("authorization", "Bearer ")],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let env = Env::new(PROBE_PASS);
    for h in [
        vec![],
        vec![("authorization", "Bearer wrong")],
        vec![("authorization", "sekrit")],
        vec![("authorization", "Basic sekrit")],
    ] {
        let r = env.get("/__detomate/admin/mix", BROWSER, &h).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{h:?}");
    }
    let ok = env
        .get(
            "/__detomate/admin/mix",
            BROWSER,
            &[("authorization", "Bearer sekrit")],
        )
        .await;
    assert_eq!(
        (ok.status, ok.json()["total"].clone()),
        (StatusCode::OK, json!(0))
    );
    assert_eq!(env.now(), T0);
}

// ---- review fixes ----

#[tokio::test]
async fn a_duplicated_forwarded_uri_is_not_believed() {
    let env = Env::new(HOSTING);
    let r = env
        .get(
            "/__detomate/check",
            PROXY,
            &[
                ("x-forwarded-for", HOSTING_IP),
                ("x-forwarded-uri", "/__detomate/x"),
                ("x-forwarded-uri", "/page"),
            ],
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_planted_pass_cookie_does_not_shadow_a_valid_one() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/page", &[]).await.challenge();
    env.advance(50);
    hit_hidden(&env, &probe).await;
    env.advance(50);
    let answer = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    let good = cookie_pair(&answer);
    let both = format!("detomate_pass=garbage; {good}");
    let r = env.check("/page", &[("cookie", &both)]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("x-detomate-pass"), Some("1"));
}

#[tokio::test]
async fn an_answer_that_overtakes_the_hidden_hit_still_sees_it() {
    // Different connections can deliver the answer first. Without a grace the honest client
    // would be scored as having never fetched the hidden URL.
    let toml = PROBE_PASS.replace("[service]\n", "[service]\nhidden_grace_ms = 2000\n");
    let env = Env::new(&toml);
    let probe = env.check("/page", &[]).await.challenge();
    env.advance(50);
    let body = answer_body(&probe, "interstitial", &s0(), s1());
    let late_hit = async {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        hit_hidden(&env, &probe).await
    };
    let (answer, hit) = tokio::join!(env.post("/__detomate/api/answer", BROWSER, &body), late_hit);
    assert_eq!(hit.status, StatusCode::NO_CONTENT);
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    // The hit counted: the only module that is On cleared the client instead of scoring silence.
    assert_eq!(answer.json()["next"], "pass");
}

#[tokio::test]
async fn without_any_hidden_hit_the_answer_waits_out_the_grace_and_is_scored_silent() {
    let toml = PROBE_PASS.replace("[service]\n", "[service]\nhidden_grace_ms = 300\n");
    let env = Env::new(&toml);
    let probe = env.check("/page", &[]).await.challenge();
    env.advance(50);
    let started = std::time::Instant::now();
    let answer = env
        .post(
            "/__detomate/api/answer",
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(250),
        "waited the grace"
    );
    assert_ne!(answer.json()["next"], "pass");
}

// ---- latency pings and the upload test ----

/// The reason a record line carries for `module`.
fn reason_of(line: &Value, module: &str) -> Value {
    line["scores"]["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["m"] == module)
        .unwrap_or_else(|| panic!("no reason from {module} in {line}"))
        .clone()
}

fn record_lines(env: &Env) -> Vec<Value> {
    let file = std::fs::read_dir(env.dir.path().join("record"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::read_to_string(file)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn with_record(toml: &str) -> String {
    format!("{toml}\n[record]\ndir = \"x\"\n")
}

/// `HEAVY` with a 4 KiB upload test.
fn heavy_up() -> String {
    HEAVY.replace("[heavy]\n", "[heavy]\nupload_bytes = 4096\n")
}

async fn ping(env: &Env, probe: &Value) -> Resp {
    env.get(probe["ping"].as_str().unwrap(), BROWSER, &[]).await
}

#[tokio::test]
async fn the_probe_names_its_ping_endpoint_and_the_ping_records_without_a_body() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    let load = probe["load"].as_str().unwrap();
    assert_eq!(probe["ping"], format!("/__detomate/ping/{load}"));
    let r = ping(&env, &probe).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    assert_eq!(r.header("cache-control"), Some("no-store"));
    // The widget's probe has it too.
    let r = env
        .post("/__detomate/api/start", BROWSER, &json!({"v": 1}))
        .await;
    if r.json()["next"] == "probe" {
        assert!(
            r.json()["ping"]
                .as_str()
                .unwrap()
                .starts_with("/__detomate/ping/")
        );
    }
    // Unknown, malformed and wrongly-methoded requests behave like the other service paths.
    let r = env.get("/__detomate/ping/nope", BROWSER, &[]).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = env.get("/__detomate/ping/bad%20id", BROWSER, &[]).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = env
        .send(request(
            "POST",
            &format!("/__detomate/ping/{load}"),
            BROWSER,
            &[],
            vec![],
        ))
        .await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn the_answer_carries_the_gaps_between_ping_arrivals_on_the_server_clock() {
    let env = Env::new(&with_record(PROBE_PASS));
    let probe = env.check("/", &[]).await.challenge();
    for gap in [0, 40, 25, 70] {
        env.advance(gap);
        assert_eq!(ping(&env, &probe).await.status, StatusCode::NO_CONTENT);
    }
    // Only the first 16 pings count.
    for _ in 0..20 {
        env.advance(1);
        ping(&env, &probe).await;
    }
    let mut s = s0();
    s["latency_probe"] = json!({"rtts": [38.5, 24.0, 69.25]});
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s, s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let lp = &record_lines(&env)[1]["cli"]["latency_probe"];
    assert_eq!(lp["rtts"], json!([38.5, 24.0, 69.25]));
    let mut expect = vec![40, 25, 70];
    expect.extend([1; 12]);
    assert_eq!(lp["srv_rtts"], json!(expect));
    // The module reads the payload the engine hands it and records the measurement as a
    // zero-strength datapoint, not "no answer".
    let reason = reason_of(&record_lines(&env)[1], "latency_probe");
    assert_eq!(reason["str"], 0.0);
    assert_eq!(reason["val"]["srv_n"], 15);
    assert_eq!(reason["val"]["cli_n"], 3);
    assert_eq!(reason["val"]["cli_min"], 24.0);
}

#[tokio::test]
async fn an_answer_without_pings_still_gets_an_empty_srv_rtts() {
    let env = Env::new(&with_record(PROBE_PASS));
    let probe = env.check("/", &[]).await.challenge();
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        record_lines(&env)[1]["cli"]["latency_probe"]["srv_rtts"],
        json!([])
    );
}

/// Answer a load with three 150 ms pings through the proxy, which says the visitor's edge round trip.
async fn answer_with_edge_rtt(toml: &str, edge_ms: Option<&str>) -> Value {
    let extra: Vec<(&str, &str)> = edge_ms
        .map(|ms| ("x-edge-tcp-rtt", ms))
        .into_iter()
        .collect();
    answer_with_headers(toml, &extra).await
}

/// The same, with any headers the proxy adds.
async fn answer_with_headers(toml: &str, extra: &[(&str, &str)]) -> Value {
    let env = Env::new(&with_record(toml));
    let probe = env.check("/", &[]).await.challenge();
    for gap in [0, 150, 150, 150] {
        env.advance(gap);
        assert_eq!(ping(&env, &probe).await.status, StatusCode::NO_CONTENT);
    }
    let mut headers = vec![("x-forwarded-for", BROWSER), ("user-agent", CHROME)];
    headers.extend_from_slice(extra);
    let body = answer_body(&probe, "widget", &s0(), s1());
    let r = env
        .send(request(
            "POST",
            ANSWER,
            PROXY,
            &headers,
            serde_json::to_vec(&body).unwrap(),
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    record_lines(&env).remove(1)
}

#[tokio::test]
async fn the_cdn_data_centre_reaches_the_record_as_letters_only_never_the_ray_id() {
    let on = PROBE_PASS.replace("[net]\n", "[net]\ncolo_header = \"CF-Ray\"\n");
    let line = answer_with_headers(&on, &[("cf-ray", "8a1b2c3d4e5f6071-LHR")]).await;
    assert_eq!(line["sig"]["colo"], "LHR");
    let text = line.to_string();
    assert!(
        !text.contains("8a1b2c3d4e5f6071"),
        "the per-request id must not be recorded: {text}"
    );
    // Off by default; a value that is not a data centre code is dropped.
    let line = answer_with_headers(PROBE_PASS, &[("cf-ray", "8a1b2c3d4e5f6071-LHR")]).await;
    assert!(line["sig"]["colo"].is_null());
    let line = answer_with_headers(&on, &[("cf-ray", "8a1b2c3d4e5f6071")]).await;
    assert!(line["sig"]["colo"].is_null());
}

#[tokio::test]
async fn a_configured_data_centre_leg_is_used_for_that_data_centre_only() {
    let base = PROBE_PASS.replace(
        "[net]\n",
        "[net]\nclient_rtt_header = \"X-Edge-Tcp-Rtt\"\ncolo_header = \"CF-Ray\"\n",
    );
    let table = format!("{base}\n[net.origin_rtt_by_colo]\nLHR = 100\n");
    // Pings 150 ms apart and an edge of 20 ms: a 130 ms gap. London's own leg is 100 ms: 30 extra, nothing.
    let ray = [("x-edge-tcp-rtt", "20"), ("cf-ray", "8a1b2c3d4e5f6071-LHR")];
    let line = answer_with_headers(&table, &ray).await;
    let r = reason_of(&line, "latency_probe");
    assert_eq!(r["str"], 0.0, "{r}");
    assert_eq!(r["val"]["origin_src"], "colo");
    assert_eq!(r["val"]["origin_rtt_ms"], 100.0);
    // Another data centre, and no data centre, fall back to the default (0): the same gap is strong.
    for headers in [
        vec![("x-edge-tcp-rtt", "20"), ("cf-ray", "8a1b2c3d4e5f6071-AMS")],
        vec![("x-edge-tcp-rtt", "20")],
    ] {
        let r = reason_of(
            &answer_with_headers(&table, &headers).await,
            "latency_probe",
        );
        assert_eq!(r["str"].as_f64(), Some(0.6), "{r}");
        assert_eq!(r["val"]["origin_src"], "default");
    }
    // Without the table nothing changes for London either.
    let line = answer_with_headers(&base, &ray).await;
    assert_eq!(reason_of(&line, "latency_probe")["str"].as_f64(), Some(0.6));
}

#[tokio::test]
async fn the_edge_round_trip_header_reaches_the_record_and_the_gap_rule() {
    let on = PROBE_PASS.replace("[net]\n", "[net]\nclient_rtt_header = \"X-Edge-Tcp-Rtt\"\n");
    // Pings 150 ms apart, the edge sees 20 ms: a 130 ms gap is a hop the edge cannot see.
    let line = answer_with_edge_rtt(&on, Some("20")).await;
    assert_eq!(line["sig"]["client_rtt_us"], 20_000);
    let reason = reason_of(&line, "latency_probe");
    assert_eq!(
        (
            reason["dir"].as_str(),
            reason["feed"].as_str(),
            reason["str"].as_f64()
        ),
        (Some("bot"), Some("proxy"), Some(0.6))
    );
    assert_eq!(reason["val"]["client_rtt_ms"], 20.0);
    assert_eq!(reason["val"]["gap_ms"], 130.0);
    // Record mode: nothing is counted yet.
    assert_eq!(reason["eff"], 0.0);
    // The CDN-to-origin round trip is not a hidden hop: 130 - 100 = 30 ms is under both lines.
    let near = on.replace("[net]\n", "[net]\norigin_rtt_ms = 100\n");
    let line = answer_with_edge_rtt(&near, Some("20")).await;
    assert_eq!(line["sig"]["client_rtt_us"], 20_000);
    assert_eq!(reason_of(&line, "latency_probe")["str"], 0.0);
    // 130 - 80 = 50 ms: the weak line.
    let weak = on.replace("[net]\n", "[net]\norigin_rtt_ms = 80\n");
    let line = answer_with_edge_rtt(&weak, Some("20")).await;
    assert_eq!(reason_of(&line, "latency_probe")["str"].as_f64(), Some(0.3));
    // Without the configuration (the default), or without the header, there is no gap at all.
    for (toml, hdr) in [
        (PROBE_PASS, Some("20")),
        (on.as_str(), None),
        (on.as_str(), Some("junk")),
    ] {
        let line = answer_with_edge_rtt(toml, hdr).await;
        assert!(line["sig"]["client_rtt_us"].is_null(), "{hdr:?}");
        let reason = reason_of(&line, "latency_probe");
        assert!(reason["val"]["gap_ms"].is_null());
        assert_eq!(reason["str"], 0.0);
    }
}

#[tokio::test]
async fn server_keys_and_bad_rtts_are_refused_before_the_challenge_is_burnt() {
    let env = Env::new(PROBE_PASS);
    let probe = env.check("/", &[]).await.challenge();
    let too_many: Vec<u32> = (0..17).collect();
    let mut bad = vec![
        json!({"latency_probe": {"srv_rtts": [1]}}),
        json!({"latency_probe": {"rtts": [1], "x": {"srv_rtts": []}}}),
        json!({"upload_vs_network": {"bytes": 1}}),
        json!({"upload_vs_network": {"ms": 1}}),
        json!({"upload_vs_network": {"cli_ms": 1}}),
        json!({"upload_vs_network": {"chunks": 1}}),
        json!({"upload_vs_network": {"ms_adj": 1}}),
        json!({"upload_vs_network": {"rtt_ms": 1}}),
        json!({"upload_vs_network": {"detail": [[1, 1, 1]]}}),
        json!({"latency_probe": {"rtts": too_many}}),
        json!({"latency_probe": {"rtts": [-1]}}),
        json!({"latency_probe": {"rtts": [600001]}}),
        json!({"latency_probe": {"rtts": ["5"]}}),
        json!({"latency_probe": {"rtts": 5}}),
        json!({"latency_probe": {"rtts": [null]}}),
        json!({"latency_probe": {"nav": [1, 2]}}),
        json!({"latency_probe": {"nav": [1, 2, 3, 4]}}),
        json!({"latency_probe": {"nav": [1, -2, 3]}}),
        json!({"latency_probe": {"nav": [1, 2, 600001]}}),
        json!({"latency_probe": {"nav": ["1", 2, 3]}}),
        json!({"latency_probe": {"nav": 5}}),
        json!({"latency_probe": {"navp": 5}}),
        json!({"latency_probe": {"navp": ""}}),
        json!({"latency_probe": {"navp": "h2 and way too long"}}),
        json!({"latency_probe": {"navp": "h2<script>"}}),
    ];
    bad.push(json!({"clock_tz_consistency": {"ts0": 1, "deep": [{"ms": 3}]}}));
    for s in bad {
        let r = env
            .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s, s1()))
            .await;
        assert_eq!(
            error_of(&r),
            (StatusCode::BAD_REQUEST, json!("bad_request")),
            "{s}"
        );
    }
    // The same in s1.
    let r = env
        .post(
            ANSWER,
            BROWSER,
            &answer_body(&probe, "widget", &s0(), json!({"m": {"srv_rtts": 1}})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Bounds are inclusive and the challenge is still good.
    let mut s = s0();
    s["latency_probe"] = json!({"rtts": (0..16).map(|_| 600000).collect::<Vec<_>>()});
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s, s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
}

/// A request body that moves the test clock before each chunk is handed over.
struct ClockedBody {
    chunks: std::collections::VecDeque<(usize, u64)>,
    clock: Arc<AtomicU64>,
}

impl futures_core::Stream for ClockedBody {
    type Item = Result<bytes::Bytes, std::convert::Infallible>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Ready(self.chunks.pop_front().map(|(len, advance)| {
            self.clock.fetch_add(advance, Ordering::SeqCst);
            Ok(bytes::Bytes::from(vec![7u8; len]))
        }))
    }
}

/// An upload without a `Content-Length` whose chunks (`(length, ms before it)`) arrive on the
/// test clock.
async fn upload_chunks(env: &Env, api: &str, chunks: &[(usize, u64)]) -> Resp {
    let body = Body::from_stream(ClockedBody {
        chunks: chunks.iter().copied().collect(),
        clock: env.clock.clone(),
    });
    let mut req = request("POST", api, BROWSER, &[], vec![]);
    *req.body_mut() = body;
    env.send(req).await
}

async fn upload_bytes(env: &Env, api: &str, len: usize) -> Resp {
    env.send(request("POST", api, BROWSER, &[], vec![7u8; len]))
        .await
}

/// `HEAVY` with a 1 MiB upload test, for chunked uploads.
fn heavy_up_big() -> String {
    HEAVY.replace("[heavy]\n", "[heavy]\nupload_bytes = 1048576\n")
}

/// Probe answered, heavy offered: the `Next` and the upload endpoint.
async fn heavy_next(env: &Env) -> (Value, String) {
    heavy_next_sized(env, 4096).await
}

#[tokio::test]
async fn the_upload_budget_grows_with_the_clients_round_trips() {
    let env = paid_env(HEAVY);
    let probe = env.check("/", &[]).await.challenge();
    env.advance(100);
    let mut s1 = s1();
    s1["latency_probe"] = json!({"rtts": [816, 515]});
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1))
        .await;
    assert_eq!(r.json()["up"]["budget_ms"], 1500 + 4 * 515);
}

#[tokio::test]
async fn interstitial_answers_carry_the_html_age() {
    let toml = format!("{PROBE_PASS}\n[record]\ndir = \"x\"\n");
    let env = Env::new(&toml);
    let probe = env.check("/", &[]).await.challenge();
    env.advance(100);
    let r = env
        .post(
            ANSWER,
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let dir = env.dir.path().join("record");
    let text: String = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(
        text.contains(r#""html_age_ms":100"#),
        "an interstitial load has sub-resource links, so its age is reported: {text}"
    );
}

async fn heavy_next_sized(env: &Env, bytes: u64) -> (Value, String) {
    let (_, r) = probe_answered(env, "widget").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let up = next["up"].clone();
    assert_eq!(up["bytes"], bytes);
    assert_eq!(up["budget_ms"], 1500);
    let api = up["api"].as_str().unwrap().to_owned();
    assert_eq!(
        api,
        format!("/__detomate/api/up/{}", next["load"].as_str().unwrap())
    );
    (next, api)
}

#[tokio::test]
async fn sequential_chunks_are_accepted_within_the_remaining_bytes_and_the_17th_is_replayed() {
    let env = paid_env(&with_record(&heavy_up_big()));
    let (next, api) = heavy_next_sized(&env, 1_048_576).await;
    let r = upload_bytes(&env, &api, 32768).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    assert!(r.body.is_empty());
    assert_eq!(r.header("cache-control"), Some("no-store"));
    // A chunk over UP_CHUNK_MAX is too large, declared or not, and records nothing.
    let r = upload_bytes(&env, &api, 262_145).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    let r = upload_chunks(&env, &api, &[(262_144, 0), (1, 0)]).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    // 14 more chunks make 15 so far; 16 are allowed, the 17th is replayed.
    for _ in 0..14 {
        assert_eq!(
            upload_bytes(&env, &api, 1000).await.status,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        upload_bytes(&env, &api, 1000).await.status,
        StatusCode::NO_CONTENT
    );
    let r = upload_bytes(&env, &api, 1).await;
    assert_eq!(error_of(&r), (StatusCode::CONFLICT, json!("replayed")));
    let (_, nonces) = solve_heavy(&next);
    env.advance(2000);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let up = &record_lines(&env)[2]["cli"]["upload_vs_network"];
    assert_eq!(up["bytes"], 32768 + 15 * 1000);
    assert_eq!(up["chunks"], 16);
}

#[tokio::test]
async fn a_chunk_over_the_bytes_still_allowed_is_too_large() {
    let env = paid_env(&heavy_up());
    let (_, api) = heavy_next(&env).await;
    assert_eq!(
        upload_bytes(&env, &api, 3000).await.status,
        StatusCode::NO_CONTENT
    );
    // 1096 left.
    let r = upload_bytes(&env, &api, 1097).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    let r = upload_chunks(&env, &api, &[(1000, 0), (97, 0)]).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    assert_eq!(
        upload_bytes(&env, &api, 1096).await.status,
        StatusCode::NO_CONTENT
    );
    // Nothing left to send.
    let r = upload_bytes(&env, &api, 1).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
}

#[tokio::test]
async fn the_loads_upload_time_is_the_sum_of_chunk_transfers_not_the_gaps_between() {
    let env = paid_env(&with_record(&heavy_up_big()));
    let (next, api) = heavy_next_sized(&env, 1_048_576).await;
    // Chunk 1: timed from its headers to its last data: 100 + 40 ms.
    let r = upload_chunks(&env, &api, &[(1000, 100), (1000, 40)]).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    // A long idle gap between the chunk requests.
    env.advance(5000);
    // Chunk 2: 7 + 60 ms; an empty chunk 3 adds a chunk but no bytes or time. The 5 s and 3 s idle
    // gaps between requests are not counted.
    let r = upload_chunks(&env, &api, &[(500, 7), (500, 60)]).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    env.advance(3000);
    assert_eq!(
        upload_bytes(&env, &api, 0).await.status,
        StatusCode::NO_CONTENT
    );
    let (_, nonces) = solve_heavy(&next);
    env.advance(1000);
    let mut body = heavy_body(&next, "widget", &nonces);
    body["up_ms"] = json!(9300);
    let r = env.post(HEAVY_API, BROWSER, &body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let up = &record_lines(&env)[2]["cli"]["upload_vs_network"];
    assert_eq!(up["bytes"], 3000);
    assert_eq!(up["ms"], 207);
    assert_eq!(up["chunks"], 3);
    assert_eq!(up["cli_ms"], 9300.0);
}

#[tokio::test]
async fn an_over_long_upload_is_too_large_and_records_nothing() {
    let env = paid_env(&with_record(&heavy_up()));
    let (next, api) = heavy_next(&env).await;
    // Declared: refused before anything is read.
    let r = upload_bytes(&env, &api, 4097).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    // Undeclared: stops one byte over.
    let r = upload_chunks(&env, &api, &[(4000, 0), (97, 5), (4000, 5)]).await;
    assert_eq!(
        error_of(&r),
        (StatusCode::PAYLOAD_TOO_LARGE, json!("too_large"))
    );
    // Nothing was recorded (not even a chunk): the exact size still works.
    let r = upload_chunks(&env, &api, &[(4096, 0)]).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let (_, nonces) = solve_heavy(&next);
    env.advance(2000);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        record_lines(&env)[2]["cli"]["upload_vs_network"]["bytes"],
        4096
    );
}

#[tokio::test]
async fn only_a_load_with_a_heavy_challenge_takes_an_upload() {
    let env = paid_env(&heavy_up());
    // A probe that was never answered.
    let probe = env.check("/", &[]).await.challenge();
    let load = probe["load"].as_str().unwrap();
    let api = format!("/__detomate/api/up/{load}");
    let r = upload_bytes(&env, &api, 100).await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
    let r = upload_bytes(&env, "/__detomate/api/up/nope", 100).await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
    // A heavy load whose heavy answer already spent it.
    let (next, api) = heavy_next(&env).await;
    let (_, nonces) = solve_heavy(&next);
    env.advance(2000);
    env.post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    let r = upload_bytes(&env, &api, 100).await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
}

#[tokio::test]
async fn with_uploads_off_the_heavy_next_has_no_up_and_the_endpoint_is_unknown() {
    let env = Env::new(&HEAVY.replace("[heavy]\n", "[heavy]\nupload_bytes = 0\n"));
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    assert!(next.get("up").is_none());
    let api = format!("/__detomate/api/up/{}", next["load"].as_str().unwrap());
    let r = upload_bytes(&env, &api, 4096).await;
    assert_eq!(error_of(&r), (StatusCode::NOT_FOUND, json!("unknown_load")));
}

#[tokio::test]
async fn upload_timing_comes_from_the_service_clock_per_chunk() {
    let env = paid_env(&with_record(&heavy_up()));
    let (next, api) = heavy_next(&env).await;
    // The clock starts when the headers are handled, so the 100 ms before the first data count; the
    // last chunk ends it. A short body (3000 of 4096) records what arrived.
    let r = upload_chunks(&env, &api, &[(0, 0), (1000, 100), (1000, 120), (1000, 130)]).await;
    // (one request: 100 + 120 + 130 = 350 ms from its headers to its last data chunk)
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let (_, nonces) = solve_heavy(&next);
    env.advance(1000);
    let mut body = heavy_body(&next, "widget", &nonces);
    body["up_ms"] = json!(260.5);
    let r = env.post(HEAVY_API, BROWSER, &body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let lines = record_lines(&env);
    assert_eq!(lines[2]["stage"], "heavy");
    let up = &lines[2]["cli"]["upload_vs_network"];
    assert_eq!(up["bytes"], 3000);
    assert_eq!(up["ms"], 350);
    assert_eq!(up["chunks"], 1);
    assert_eq!(up["cli_ms"], 260.5);
    let reason = reason_of(&lines[2], "upload_vs_network");
    assert_eq!(reason["str"], 0.0);
    assert_eq!(reason["val"]["bytes"].as_f64(), Some(3000.0));
    assert_eq!(reason["val"]["ms"].as_f64(), Some(350.0));
    // 3000 bytes in 350 ms is 0.0685714 Mbit/s.
    assert!((reason["val"]["mbps"].as_f64().unwrap() - 3000.0 * 8.0 / 350.0 / 1000.0).abs() < 1e-9);
}

#[tokio::test]
async fn the_heavy_answer_carries_chunk_spacing_without_pings() {
    let env = paid_env(&with_record(&heavy_up_big()));
    let (next, api) = heavy_next_sized(&env, 1_048_576).await;
    // 70 ms after the issue the first chunk starts (gap 70); its body takes 0 ms (buffered).
    env.advance(70);
    assert_eq!(
        upload_chunks(&env, &api, &[(100, 0)]).await.status,
        StatusCode::NO_CONTENT
    );
    env.advance(50);
    assert_eq!(
        upload_chunks(&env, &api, &[(100, 20), (100, 10)])
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let (_, nonces) = solve_heavy(&next);
    env.advance(500);
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let up = &record_lines(&env)[2]["cli"]["upload_vs_network"];
    assert_eq!(up["ms"], 30);
    assert_eq!(up["ms_adj"], 150.0);
    assert!(up.get("rtt_ms").is_none());
    assert_eq!(up["detail"], json!([[100, 0, 70], [200, 30, 50]]));
}

#[tokio::test]
async fn the_heavy_answer_without_chunks_has_no_chunk_spacing_keys() {
    let env = paid_env(&with_record(&heavy_up()));
    let (next, _) = heavy_next(&env).await;
    let (_, nonces) = solve_heavy(&next);
    env.advance(500);
    let mut body = heavy_body(&next, "widget", &nonces);
    body["up_ms"] = json!(10.0);
    let r = env.post(HEAVY_API, BROWSER, &body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let up = &record_lines(&env)[2]["cli"]["upload_vs_network"];
    for k in ["ms_adj", "rtt_ms", "detail"] {
        assert!(up.get(k).is_none(), "{k}");
    }
}

#[tokio::test]
async fn the_heavy_answer_is_scored_the_same_whatever_the_upload_did() {
    let nonce_ms = |next: &Value| {
        let (p, n) = solve_heavy(next);
        (n.clone(), at_probe_rate_ms(&p, &n))
    };
    // present, absent, short, and a slow solve still goes to the gate.
    for (upload, up_ms) in [
        (Some(4096), Some(30.0)),
        (None, Some(30.0)),
        (Some(10), None),
        (None, None),
    ] {
        let env = paid_env(&heavy_up());
        let (next, api) = heavy_next(&env).await;
        if let Some(n) = upload {
            assert_eq!(
                upload_bytes(&env, &api, n).await.status,
                StatusCode::NO_CONTENT
            );
        }
        let (nonces, ms) = nonce_ms(&next);
        env.advance(ms);
        let mut body = heavy_body(&next, "widget", &nonces);
        if let Some(u) = up_ms {
            body["up_ms"] = json!(u);
        }
        let r = env.post(HEAVY_API, BROWSER, &body).await;
        assert_eq!(r.json()["next"], "pass", "{upload:?} {up_ms:?}");
    }
    let env = Env::with_gates(
        &outrun_refuses(&heavy_up()),
        GateSet::new(vec![Box::new(RedirectGate)]),
    );
    let (next, api) = heavy_next(&env).await;
    upload_bytes(&env, &api, 4096).await;
    let (_, nonces) = solve_heavy(&next);
    env.advance(1);
    let mut body = heavy_body(&next, "widget", &nonces);
    body["up_ms"] = json!(5);
    assert_eq!(
        env.post(HEAVY_API, BROWSER, &body).await.json()["next"],
        "gate"
    );
}

#[tokio::test]
async fn a_proxy_looking_visit_is_asked_for_more_and_what_it_skips_or_reroutes_is_scored() {
    let toml = with_record(&HEAVY_PROXY.replace(
        "[heavy]\n",
        "[heavy]\nupload_bytes = 4096\nupload_proxied_bytes = 8192\n",
    )) + "[engine.modules.upload_vs_network]\nmode = \"on\"\n";

    // (visit from, chunk sent from, asked, budget, elsewhere, why)
    for (ip, from, asked, budget, elsewhere, why) in [
        (
            BROWSER,
            None,
            4096,
            1500,
            false,
            "did not send the upload it was asked for",
        ),
        (
            HOSTING_IP,
            Some(HOME_IP),
            8192,
            6000,
            true,
            "the upload came from a different network than the visit",
        ),
    ] {
        let env = Env::new(&toml);
        let probe = env
            .get(
                "/__detomate/check",
                PROXY,
                &[
                    ("x-forwarded-for", ip),
                    ("x-forwarded-uri", "/"),
                    ("user-agent", CHROME),
                ],
            )
            .await
            .challenge();
        env.advance(100);
        let r = env
            .post(ANSWER, ip, &answer_body(&probe, "widget", &s0(), s1()))
            .await;
        let next = r.json();
        assert_eq!(next["next"], "heavy", "{next}");
        assert_eq!(next["up"]["bytes"], asked, "{ip}");
        assert_eq!(next["up"]["budget_ms"], budget, "{ip}");
        if let Some(from) = from {
            let api = next["up"]["api"].as_str().unwrap();
            let r = env
                .send(request("POST", api, from, &[], vec![7u8; 100]))
                .await;
            assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
        }
        let (_, nonces) = solve_heavy(&next);
        env.advance(100);
        let r = env
            .post(HEAVY_API, ip, &heavy_body(&next, "widget", &nonces))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        let lines = record_lines(&env);
        let heavy = lines.iter().find(|l| l["stage"] == "heavy").unwrap();
        let up = &heavy["cli"]["upload_vs_network"];
        assert_eq!(up["up_asked"], asked);
        assert_eq!(up["up_elsewhere"], elsewhere, "{ip}");
        let reasons = heavy["scores"]["reasons"].as_array().unwrap();
        let said = reasons.iter().find(|r| r["why"] == why);
        let said = said.unwrap_or_else(|| panic!("{ip}: no '{why}' in {reasons:?}"));
        assert_eq!(
            (&said["m"], &said["dir"]),
            (&json!("upload_vs_network"), &json!("bot"))
        );
        assert!(said["eff"].as_f64().unwrap() > 0.0, "{said}");
    }
}

#[tokio::test]
async fn up_ms_is_bounded_and_nothing_else_is_taken_for_it() {
    let env = paid_env(&heavy_up());
    let (next, _) = heavy_next(&env).await;
    let (_, nonces) = solve_heavy(&next);
    for bad in [
        json!(-1),
        json!(600_001),
        json!("5"),
        json!(true),
        json!([1]),
    ] {
        let mut body = heavy_body(&next, "widget", &nonces);
        body["up_ms"] = bad.clone();
        let r = env.post(HEAVY_API, BROWSER, &body).await;
        assert_eq!(
            error_of(&r),
            (StatusCode::BAD_REQUEST, json!("bad_request")),
            "{bad}"
        );
    }
}

// ---- hardening: pass-note binding, heavy limits, record rules, labels ----

const MOBILE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

/// A check as a proxy sends it: the client's address, user agent and extra headers.
async fn check_as(env: &Env, ip: &str, ua: &str, extra: &[(&str, &str)]) -> Resp {
    let mut h = vec![
        ("x-forwarded-for", ip),
        ("x-forwarded-uri", "/"),
        ("user-agent", ua),
    ];
    h.extend_from_slice(extra);
    env.get("/__detomate/check", PROXY, &h).await
}

/// Walk the interstitial flow as `BROWSER` with `CHROME` and return the `name=value` pass cookie.
async fn pass_cookie(env: &Env) -> String {
    let probe = env.check("/page", &[]).await.challenge();
    env.advance(50);
    hit_hidden(env, &probe).await;
    env.advance(50);
    let r = env
        .post(
            ANSWER,
            BROWSER,
            &answer_body(&probe, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json()["next"], "pass");
    cookie_pair(&r)
}

#[tokio::test]
async fn a_pass_note_only_works_for_the_browser_class_and_network_it_was_issued_to() {
    let env = Env::new(PROBE_PASS);
    let cookie = pass_cookie(&env).await;
    let with = [("cookie", cookie.as_str())];
    assert_eq!(
        check_as(&env, BROWSER, CHROME, &with)
            .await
            .header("x-detomate-pass"),
        Some("1")
    );
    // Another device class (a phone) with the same cookie is challenged again.
    let r = check_as(&env, BROWSER, MOBILE, &with).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert!(r.header("x-detomate-pass").is_none());
    // So is the same browser on another network (a different ASN).
    let r = check_as(&env, HOME_IP, CHROME, &with).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = check_as(&env, HOSTING_IP, CHROME, &with).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // And back on the original one it still works.
    assert_eq!(
        check_as(&env, BROWSER, CHROME, &with).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_pass_note_runs_out_of_uses() {
    let toml = PROBE_PASS.replace("[service]\n", "[service]\npass_max_uses = 3\n");
    let env = Env::new(&toml);
    let cookie = pass_cookie(&env).await;
    let with = [("cookie", cookie.as_str())];
    for i in 0..3 {
        let r = check_as(&env, BROWSER, CHROME, &with).await;
        assert_eq!(r.header("x-detomate-pass"), Some("1"), "use {i}");
    }
    let r = check_as(&env, BROWSER, CHROME, &with).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "the fourth use");
    // Waiting does not refill it; a fresh pass does.
    env.advance(60_000);
    assert_eq!(
        check_as(&env, BROWSER, CHROME, &with).await.status,
        StatusCode::UNAUTHORIZED
    );
    let fresh = pass_cookie(&env).await;
    assert_eq!(
        check_as(&env, BROWSER, CHROME, &[("cookie", fresh.as_str())])
            .await
            .header("x-detomate-pass"),
        Some("1")
    );
    // A browser may hold the spent one as well (another path or domain) and send it first.
    let both = format!("{cookie}; {fresh}");
    let r = check_as(&env, BROWSER, CHROME, &[("cookie", both.as_str())]).await;
    assert_eq!(r.header("x-detomate-pass"), Some("1"), "spent note first");
}

#[tokio::test]
async fn a_load_is_dropped_after_two_wrong_heavy_answers() {
    let env = paid_env(HEAVY);
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let (p, nonces) = solve_heavy(&next);
    let wrong = heavy_body(&next, "widget", &[]);
    for _ in 0..2 {
        assert_eq!(
            error_of(&env.post(HEAVY_API, BROWSER, &wrong).await),
            (StatusCode::UNPROCESSABLE_ENTITY, json!("bad_solution"))
        );
    }
    // The right answer is too late: the load is gone (and its challenge, still valid, is spent).
    env.advance(at_probe_rate_ms(&p, &nonces));
    let good = heavy_body(&next, "widget", &nonces);
    assert_eq!(
        error_of(&env.post(HEAVY_API, BROWSER, &good).await),
        (StatusCode::CONFLICT, json!("replayed"))
    );
}

#[tokio::test]
async fn a_full_set_of_verification_slots_answers_busy_instead_of_waiting() {
    let env = paid_env(HEAVY);
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    let (p, nonces) = solve_heavy(&next);
    env.advance(at_probe_rate_ms(&p, &nonces));
    let good = heavy_body(&next, "widget", &nonces);
    let held = env
        .flow
        .heavy_permits
        .clone()
        .try_acquire_many_owned(2)
        .unwrap();
    let r = env.post(HEAVY_API, BROWSER, &good).await;
    assert_eq!(error_of(&r), (StatusCode::TOO_MANY_REQUESTS, json!("busy")));
    assert_eq!(r.header("retry-after"), Some("1"));
    // Nothing was spent: with a slot free the same answer goes through.
    drop(held);
    let r = env.post(HEAVY_API, BROWSER, &good).await;
    assert_eq!(r.json()["next"], "pass");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flood_of_bogus_heavy_answers_does_not_block_the_service() {
    // A real puzzle (2^16 blocks) so that every verification takes real time.
    // 12 difficulty bits: at 2 bits the made-up nonces below were a valid solution 1 time in 16, and a
    // lucky solve answers 200 instead of refusing, which made this test fail at random.
    let toml = HEAVY
        .replace("mem_log2 = 10", "mem_log2 = 16")
        .replace("min_bits = 2\nmax_bits = 2", "min_bits = 12\nmax_bits = 12")
        .replace(
            "[heavy]\n",
            "[heavy]\nmax_wrong_answers = 255\nverify_parallelism = 1\n",
        );
    let env = paid_env(&toml);
    let (_, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let wrong = serde_json::to_vec(&heavy_body(&next, "widget", &[1, 2])).unwrap();
    let mut floods = Vec::new();
    for _ in 0..24 {
        let router = env.router.clone();
        let req = request("POST", HEAVY_API, BROWSER, &[], wrong.clone());
        floods.push(tokio::spawn(async move {
            router.oneshot(req).await.unwrap().status()
        }));
    }
    let health = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        env.get("/__detomate/healthz", BROWSER, &[]),
    )
    .await
    .expect("healthz answered while verifications were running");
    assert_eq!(health.status, StatusCode::OK);
    let mut busy = 0;
    for f in floods {
        let status = f.await.unwrap();
        assert!(
            status == StatusCode::UNPROCESSABLE_ENTITY || status == StatusCode::TOO_MANY_REQUESTS,
            "{status}"
        );
        busy += usize::from(status == StatusCode::TOO_MANY_REQUESTS);
    }
    assert!(busy > 0, "with one slot, a burst of 24 is turned away");
}

/// The record's lines, none when nothing was written yet.
fn lines_so_far(env: &Env) -> Vec<Value> {
    let Ok(mut dir) = std::fs::read_dir(env.dir.path().join("record")) else {
        return Vec::new();
    };
    let Some(Ok(file)) = dir.next() else {
        return Vec::new();
    };
    std::fs::read_to_string(file.path())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test]
async fn only_declared_payload_keys_are_kept_and_nothing_over_4_kib() {
    let env = Env::new(&with_record(PROBE_PASS));
    let probe = env.check("/", &[]).await.challenge();
    env.advance(50);
    hit_hidden(&env, &probe).await;
    env.advance(50);
    let big = "x".repeat(5000);
    let s0 = json!({
        "clock_tz_consistency": {"ts0": 1, "p0": 2.0, "res": 0.1, "junk": "kept?", "deep": {"a": 1}},
        "hardware_probes": {"nan": 255, "gl": {"renderer": big, "vendor": "v"}},
        "latency_probe": {"rtts": [10.0, 11.0]},
        "no_such_module": {"a": 1},
        "hash_rate_vs_device": {"anything": 1},
    });
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0, s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let lines = lines_so_far(&env);
    let cli = &lines[1]["cli"];
    let clock = cli["clock_tz_consistency"].as_object().unwrap();
    for k in ["ts0", "p0", "res", "ts1", "p1", "srv_dt_ms"] {
        assert!(clock.contains_key(k), "{k} in {clock:?}");
    }
    assert!(
        !clock.contains_key("junk") && !clock.contains_key("deep"),
        "{clock:?}"
    );
    assert!(
        cli["hardware_probes"].is_null(),
        "an oversize module is dropped whole"
    );
    assert_eq!(cli["latency_probe"]["rtts"], json!([10.0, 11.0]));
    assert!(cli["no_such_module"].is_null());
    assert!(cli["hash_rate_vs_device"].get("anything").is_none());
    assert!(cli["hash_rate_vs_device"]["hps"].is_number());
}

#[tokio::test]
async fn render_consistency_is_recorded_with_its_listed_fields_only() {
    let env = Env::new(&with_record(PROBE_PASS));
    let probe = env.check("/", &[]).await.challenge();
    env.advance(50);
    hit_hidden(&env, &probe).await;
    env.advance(50);
    let s0 = json!({
        "render_consistency": {
            "page": {"renderer": "r", "vendor": "v", "plat": "Win32", "hc": 4, "lang": "en-US", "ua": "u", "canvas": "kept?"},
            "worker": null,
            "leak": true,
            "ms": 12.5,
            "extra": 1,
        },
    });
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0, s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let lines = lines_so_far(&env);
    let rc = lines[1]["cli"]["render_consistency"].as_object().unwrap();
    let mut keys: Vec<&str> = rc.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["leak", "ms", "page", "worker"]);
    assert!(rc["worker"].is_null());
    assert_eq!(rc["leak"], json!(true));
    let mut page: Vec<&str> = rc["page"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    page.sort_unstable();
    assert_eq!(page, ["hc", "lang", "plat", "renderer", "ua", "vendor"]);
}

#[tokio::test]
async fn the_record_stops_at_its_daily_cap_and_healthz_says_so() {
    let toml = format!("{PROBE_PASS}\n[record]\ndir = \"x\"\nmax_bytes_per_day = 6000\n");
    let env = Env::new(&toml);
    assert_eq!(
        env.get("/__detomate/healthz", BROWSER, &[]).await.text(),
        "ok"
    );
    for _ in 0..30 {
        env.check("/", &[]).await;
    }
    let file = std::fs::read_dir(env.dir.path().join("record"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let size = std::fs::metadata(&file).unwrap().len();
    assert!(size > 0 && size <= 6000, "{size}");
    let h = env.get("/__detomate/healthz", BROWSER, &[]).await;
    assert_eq!(h.status, StatusCode::OK);
    assert!(h.text().contains("record_capped: true"), "{}", h.text());
    // The next day starts clean.
    env.advance(86_400_000);
    assert_eq!(
        env.get("/__detomate/healthz", BROWSER, &[]).await.text(),
        "ok"
    );
}

#[tokio::test]
async fn the_render_call_of_a_challenge_page_writes_nothing_and_reuses_its_load() {
    let env = Env::new(&with_record(PROBE_PASS));
    let first = env.check("/page", &[]).await.challenge();
    assert_eq!(lines_so_far(&env).len(), 1);
    // The proxy asks again to fetch the body of its 401.
    let second = env
        .check("/page", &[("x-detomate-render", "1")])
        .await
        .challenge();
    assert_eq!(
        lines_so_far(&env).len(),
        1,
        "no second line for the same visit"
    );
    assert_eq!(
        second["load"], first["load"],
        "the visitor gets the recorded load"
    );
    assert_ne!(second["chal"], first["chal"]);
    // Answering the page the visitor got links to the one recorded line.
    env.advance(50);
    hit_hidden(&env, &second).await;
    env.advance(50);
    let r = env
        .post(
            ANSWER,
            BROWSER,
            &answer_body(&second, "interstitial", &s0(), s1()),
        )
        .await;
    assert_eq!(r.json()["next"], "pass", "{}", r.text());
    let lines = lines_so_far(&env);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["run"], lines[1]["run"]);
    assert_eq!(lines[0]["run"], first["load"]);
    // The header does nothing from a peer that is not a trusted proxy.
    let n = lines_so_far(&env).len();
    env.get(
        "/__detomate/check",
        "192.0.2.77",
        &[("user-agent", CHROME), ("x-detomate-render", "1")],
    )
    .await;
    assert_eq!(lines_so_far(&env).len(), n + 1);
}

#[tokio::test]
async fn an_opted_out_visit_is_evaluated_and_decided_but_never_written_down() {
    let env = Env::new(&with_record(PROBE_PASS));
    let h = [("x-detomate-no-record", "1")];
    // The check and the answer both run for real (the visitor gets a challenge, then a pass)...
    let page = env.check("/page", &h).await.challenge();
    env.advance(50);
    hit_hidden(&env, &page).await;
    env.advance(50);
    let r = env
        .send(request(
            "POST",
            ANSWER,
            PROXY,
            &[("user-agent", CHROME), ("x-detomate-no-record", "1")],
            serde_json::to_vec(&answer_body(&page, "interstitial", &s0(), s1())).unwrap(),
        ))
        .await;
    assert_eq!(r.json()["next"], "pass", "{}", r.text());
    // ...and nothing was written, nor for a challenge that is left unanswered until it expires.
    env.check("/page", &h).await.challenge();
    env.advance(301_000);
    env.check("/page", &h).await.challenge();
    assert_eq!(lines_so_far(&env).len(), 0);
    // The same flow without the header is recorded: the silence above is the header, not a broken recorder.
    env.check("/page", &[]).await.challenge();
    assert_eq!(lines_so_far(&env).len(), 1);
    // From a peer that is not a trusted proxy the header means nothing.
    env.get(
        "/__detomate/check",
        "192.0.2.77",
        &[("user-agent", CHROME), ("x-detomate-no-record", "1")],
    )
    .await;
    assert_eq!(lines_so_far(&env).len(), 2);
}

#[tokio::test]
async fn lines_carry_run_src_rel_decision_and_price_and_unanswered_challenges_expire() {
    let toml = with_record(HEAVY);
    let env = paid_env(&toml);
    let (probe, r) = probe_answered(&env, "widget").await;
    let next = r.json();
    assert_eq!(next["next"], "heavy");
    let (p, nonces) = solve_heavy(&next);
    env.advance(at_probe_rate_ms(&p, &nonces));
    let r = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await;
    assert_eq!(r.json()["next"], "pass");
    // Another visitor is challenged and never answers.
    let ghost = env.check_as_other().await;
    env.advance(301_000);
    // Any request flushes what expired.
    env.check("/", &[]).await;
    let lines = lines_so_far(&env);
    let run = probe["load"].clone();
    let mine: Vec<&Value> = lines.iter().filter(|l| l["run"] == run).collect();
    let stages: Vec<_> = mine.iter().map(|l| l["stage"].clone()).collect();
    assert_eq!(stages, [json!("passive"), json!("probe"), json!("heavy")]);
    let (passive, probe_line, heavy_line) = (mine[0], mine[1], mine[2]);
    let rel = passive["rel"].as_str().unwrap();
    let (version, hash) = rel.split_once('/').unwrap();
    assert_eq!(
        version,
        option_env!("DETOMATE_RELEASE")
            .filter(|v| !v.is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"))
    );
    assert!(
        hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{rel}"
    );
    assert!(mine.iter().all(|l| l["rel"] == passive["rel"]));
    // The passive line is the forward-auth check's; the answers are of its check page.
    assert_eq!(
        (
            passive["src"].clone(),
            probe_line["src"].clone(),
            heavy_line["src"].clone()
        ),
        (json!("guard"), json!("interstitial"), json!("interstitial"))
    );
    assert_eq!(
        (
            passive["dec"].clone(),
            probe_line["dec"].clone(),
            heavy_line["dec"].clone()
        ),
        (json!("challenge"), json!("challenge"), json!("pass"))
    );
    // A line carries the puzzle it answers: none at the passive stage, stage 2 (4 bits x 8), then
    // the heavy one (2 bits x 2 over 1024 blocks = 32 KiB), each with its solve time.
    assert!(passive.get("price").is_none());
    assert_eq!(
        (
            probe_line["price"]["bits"].clone(),
            probe_line["price"]["count"].clone(),
            probe_line["price"]["mem_kib"].clone()
        ),
        (json!(4), json!(8), json!(0))
    );
    assert_eq!(probe_line["price"]["ms"], 100);
    assert_eq!(
        (
            heavy_line["price"]["bits"].clone(),
            heavy_line["price"]["count"].clone(),
            heavy_line["price"]["mem_kib"].clone()
        ),
        (json!(2), json!(2), json!(32))
    );
    assert!(heavy_line["price"]["ms"].is_number());
    // The visitor that never answered is written as expired, with the puzzle and the stage.
    let expired: Vec<&Value> = lines.iter().filter(|l| l["stage"] == "expired").collect();
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["run"], ghost);
    assert_eq!(expired[0]["reached"], "probe");
    assert_eq!(expired[0]["why"], "ttl");
    assert_eq!(expired[0]["price"]["bits"], 4);
    assert!(expired[0]["price"].get("ms").is_none());
    assert_eq!(expired[0]["rel"], passive["rel"]);
}

impl Env {
    /// A second visitor's check; returns the load of its challenge page.
    async fn check_as_other(&self) -> Value {
        let r = check_as(self, HOME_IP, MOBILE, &[]).await;
        r.challenge()["load"].clone()
    }
}

/// The `label_*` fields of the lines the record holds for visits that carried `header`.
async fn labelled_line(env: &Env, header: &str) -> Value {
    check_as(env, BROWSER, CHROME, &[("x-detomate-label", header)]).await;
    lines_so_far(env).pop().unwrap()
}

fn label_cookie(r: &Resp) -> String {
    cookie_pair(r).strip_prefix("dlabel=").unwrap().to_owned()
}

async fn post_label(env: &Env, kind: &str, device: &str, cookie: Option<&str>) -> Resp {
    let body = serde_json::to_vec(&json!({"kind": kind, "device": device})).unwrap();
    let cookie = cookie.map(|c| format!("dlabel={c}"));
    let mut h = vec![("user-agent", CHROME)];
    if let Some(c) = &cookie {
        h.push(("cookie", c.as_str()));
    }
    env.send(request("POST", "/__detomate/api/label", BROWSER, &h, body))
        .await
}

#[tokio::test]
async fn forged_and_unsigned_labels_are_recorded_as_unverified() {
    let env = Env::new(&with_record(PROBE_PASS));
    let issued = post_label(&env, "human", "phone", None).await;
    assert_eq!(issued.status, StatusCode::NO_CONTENT);
    let value = label_cookie(&issued);
    let parts: Vec<&str> = value.split('.').collect();
    assert_eq!(parts[0], "human-phone");
    assert!(
        parts[1].len() == 12
            && parts[1]
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    );
    assert!(parts[2].len() == 16 && parts[2].bytes().all(|b| b.is_ascii_hexdigit()));
    let set = issued.header("set-cookie").unwrap();
    for attr in ["Path=/", "Max-Age=86400", "Secure", "SameSite=Lax"] {
        assert!(set.contains(attr), "{set}");
    }

    // Signed: verified, with its kind, device and run.
    let line = labelled_line(&env, &value).await;
    assert_eq!(
        (
            line["label"].clone(),
            line["label_ok"].clone(),
            line["label_run"].clone()
        ),
        (json!("human-phone"), json!(true), json!(parts[1]))
    );
    assert!(line.get("label_bad").is_none());

    // The same label with another device, another run or a damaged MAC is a forgery.
    let forged = [
        format!("human-desktop.{}.{}", parts[1], parts[2]),
        format!("human-phone.aaaaaaaaaaaa.{}", parts[2]),
        format!("human-phone.{}.{}", parts[1], "0".repeat(16)),
        "human-phone".to_owned(),
        "human-1".to_owned(),
    ];
    for f in &forged {
        let line = labelled_line(&env, f).await;
        assert_eq!(line["label_ok"], false, "{f}");
        assert_eq!(line["label_bad"], true, "{f}");
        assert!(
            line.get("label").is_none() && line.get("label_run").is_none(),
            "{f}"
        );
    }
    // The configured prefix is kept as written, unverified.
    let line = labelled_line(&env, "test-bot-curl").await;
    assert_eq!(
        (line["label"].clone(), line["label_ok"].clone()),
        (json!("test-bot-curl"), json!(false))
    );
    assert!(line.get("label_bad").is_none());
    // Without a header there are no label fields at all.
    check_as(&env, BROWSER, CHROME, &[]).await;
    let line = lines_so_far(&env).pop().unwrap();
    for k in ["label", "label_ok", "label_run", "label_bad"] {
        assert!(line.get(k).is_none(), "{k}");
    }
    // A label from another deployment (another secret) does not verify.
    let other = Env::new(&with_record(PROBE_PASS));
    let line = labelled_line(&other, &value).await;
    assert_eq!(line["label_bad"], true);
}

#[tokio::test]
async fn a_second_label_for_the_same_run_upgrades_it_and_each_client_gets_six_an_hour() {
    let env = Env::new(&with_record(PROBE_PASS));
    let first = post_label(&env, "calibrate", "tablet", None).await;
    let first = label_cookie(&first);
    let run = first.split('.').nth(1).unwrap().to_owned();
    // calibrate -> human with the existing label keeps the run.
    let upgraded = label_cookie(&post_label(&env, "human", "tablet", Some(&first)).await);
    assert!(upgraded.starts_with("human-tablet."), "{upgraded}");
    assert_eq!(upgraded.split('.').nth(1).unwrap(), run);
    let line = labelled_line(&env, &upgraded).await;
    assert_eq!(
        (line["label_ok"].clone(), line["label_run"].clone()),
        (json!(true), json!(run))
    );
    // Without a valid label, or from a forged one, it is a new run.
    let fresh = label_cookie(&post_label(&env, "human", "tablet", None).await);
    assert_ne!(fresh.split('.').nth(1).unwrap(), run);
    let forged = format!("calibrate-tablet.{run}.{}", "0".repeat(16));
    let other = label_cookie(&post_label(&env, "human", "tablet", Some(&forged)).await);
    assert_ne!(other.split('.').nth(1).unwrap(), run);
    // Human never goes back to calibrate under the same run.
    let again = label_cookie(&post_label(&env, "calibrate", "tablet", Some(&upgraded)).await);
    assert_ne!(again.split('.').nth(1).unwrap(), run);
    // Five issues so far from this client; the sixth is the last.
    assert_eq!(
        post_label(&env, "human", "phone", None).await.status,
        StatusCode::NO_CONTENT
    );
    let r = post_label(&env, "human", "phone", None).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.header("set-cookie").is_none());
    // Another client is not affected, and the hour gives the first one its share back.
    let r = env
        .send(request(
            "POST",
            "/__detomate/api/label",
            "192.0.2.77",
            &[],
            br#"{"kind":"human","device":"phone"}"#.to_vec(),
        ))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    env.advance(3_600_000);
    assert_eq!(
        post_label(&env, "human", "phone", None).await.status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn the_label_endpoint_checks_its_input_and_exists_only_when_recording() {
    let env = Env::new(&with_record(PROBE_PASS));
    for (kind, device) in [
        ("bot", "phone"),
        ("human", "watch"),
        ("", ""),
        ("Human", "phone"),
    ] {
        assert_eq!(
            post_label(&env, kind, device, None).await.status,
            StatusCode::BAD_REQUEST,
            "{kind}/{device}"
        );
    }
    let big =
        serde_json::to_vec(&json!({"kind": "human", "device": "phone", "pad": "x".repeat(300)}))
            .unwrap();
    let r = env
        .send(request("POST", "/__detomate/api/label", BROWSER, &[], big))
        .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let r = env
        .send(request(
            "POST",
            "/__detomate/api/label",
            BROWSER,
            &[],
            b"nope".to_vec(),
        ))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Not recording: no endpoint, no cookie.
    let off = Env::new(PROBE_PASS);
    let r = post_label(&off, "human", "phone", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.header("set-cookie").is_none());
    // Not secure over plain http when configured so.
    let plain = Env::new(
        &with_record(&format!("{PROBE_PASS}\n"))
            .replace("[service]\n", "[service]\ncookie_secure = false\n"),
    );
    let r = post_label(&plain, "human", "phone", None).await;
    assert!(!r.header("set-cookie").unwrap().contains("Secure"));
}

#[tokio::test]
async fn without_script_the_guard_can_refuse_to_issue_any_pass() {
    // The same visit that `continue_passes_a_client_that_fetched_the_page_resources` lets through.
    let visit = |toml: &'static str| async move {
        let env = Env::new(toml);
        let probe = env.check("/page?a=b", &[]).await.challenge();
        let load = probe["load"].as_str().unwrap().to_owned();
        for f in ["s.css", "b.js", "i.gif", "f.ico"] {
            env.get(&format!("/__detomate/r/{load}/{f}"), BROWSER, &[])
                .await;
        }
        env.get(
            probe["hi"].as_str().unwrap(),
            BROWSER,
            &[("sec-fetch-dest", "image")],
        )
        .await;
        env.advance(5_000);
        env.get(
            &format!("/__detomate/continue?l={load}&r=%2Fpage"),
            BROWSER,
            &[("user-agent", CHROME)],
        )
        .await
    };
    let allowed = visit(NO_SCRIPT).await;
    assert_eq!(allowed.status, StatusCode::FOUND);
    assert!(allowed.header("set-cookie").is_some());
    const REFUSE: &str = r#"
[net]
trusted_proxies = ["10.0.0.0/8"]
[guard]
noscript = "refuse"
[engine.modules.resource_fetch_coherence]
mode = "on"
[engine.threshold.explicit]
low = 0.42
high = 0.9
"#;
    let refused = visit(REFUSE).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(refused.header("set-cookie").is_none());
    assert!(refused.header("location").is_none());
    assert!(refused.text().contains("JavaScript"), "{}", refused.text());
}

#[tokio::test]
async fn a_mirror_instance_marks_its_lines_and_never_expects_an_answer() {
    let toml = format!("{PROBE_PASS}\n[record]\ndir = \"x\"\ncheck_src = \"mirror\"\n");
    let env = Env::new(&toml);
    env.check("/", &[]).await;
    env.advance(301_000);
    env.check("/", &[]).await;
    let lines = lines_so_far(&env);
    assert_eq!(lines.len(), 2);
    assert!(
        lines
            .iter()
            .all(|l| l["src"] == "mirror" && l["stage"] == "passive")
    );
}

// ---- the physics page's dump ----

async fn post_physics(env: &Env, body: Vec<u8>, extra: &[(&str, &str)]) -> Resp {
    let mut h = vec![("user-agent", CHROME)];
    h.extend_from_slice(extra);
    env.send(request(
        "POST",
        "/__detomate/api/physics",
        BROWSER,
        &h,
        body,
    ))
    .await
}

#[tokio::test]
async fn a_physics_dump_is_kept_with_its_signals_and_label_but_never_the_address() {
    let env = Env::new(&with_record(PROBE_PASS));
    let dump =
        json!({"v": 1, "data": {"hc": 8, "pool": {"12": "65536,65536"}, "scenes": ["a1b2c3d4"]}});
    let r = post_physics(
        &env,
        serde_json::to_vec(&dump).unwrap(),
        &[("x-detomate-label", "test-phys")],
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let lines = record_lines(&env);
    assert_eq!(lines.len(), 1);
    let l = &lines[0];
    assert_eq!(l["stage"], "physics");
    assert_eq!(l["data"], dump["data"]);
    assert_eq!(l["label"], "test-phys");
    assert_eq!(l["sig"]["ua"], CHROME);
    assert!(l["sig"]["ip"].is_null(), "{l}");
}

#[tokio::test]
async fn a_malformed_or_oversized_physics_dump_is_refused_and_nothing_is_written() {
    let env = Env::new(&with_record(PROBE_PASS));
    for body in [
        b"not json".to_vec(),
        br#"{"v":1,"data":[1,2]}"#.to_vec(),
        br#"{"v":1}"#.to_vec(),
        br#"{"v":0,"data":{}}"#.to_vec(),
    ] {
        let r = post_physics(&env, body, &[]).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }
    let r = post_physics(&env, br#"{"v":2,"data":{}}"#.to_vec(), &[]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let big = format!(r#"{{"v":1,"data":{{"x":"{}"}}}}"#, "a".repeat(40 * 1024));
    let r = post_physics(&env, big.into_bytes(), &[]).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let n = std::fs::read_dir(env.dir.path().join("record"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(n, 0, "nothing may be written for refused dumps");
}

#[tokio::test]
async fn physics_dumps_are_rate_limited_per_client_and_404_without_record_mode() {
    let env = Env::new(&with_record(PROBE_PASS));
    let ok = br#"{"v":1,"data":{}}"#;
    let mut last = StatusCode::NO_CONTENT;
    for _ in 0..8 {
        last = post_physics(&env, ok.to_vec(), &[]).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let off = Env::new(PROBE_PASS);
    assert_eq!(
        post_physics(&off, ok.to_vec(), &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

// ---- Turnstile compatibility (docs/contracts/shadow.md, section 2) ----

const OPEN_SECRET: &str = "open-site-secret-0123456789abcdef";
const SHADOW_SECRET: &str = "shadow-site-secret-0123456789abcd";
const TEST_PASS: &str = "1x0000000000000000000000000000000AA";
const START: &str = "/__detomate/api/start";
const SITEVERIFY: &str = "/__detomate/turnstile/v0/siteverify";
const OUTCOME: &str = "/__detomate/turnstile/v0/outcome";

/// An enforcing site, a shadow one and a shadow one without `siteverify`.
const SITES: &str = r#"
[[turnstile.sites]]
sitekey = "open"
secret_env = "DT_OPEN"
hostnames = ["a.example", "localhost"]
[[turnstile.sites]]
sitekey = "shadow"
secret_env = "DT_SHADOW"
hostnames = ["b.example"]
shadow = true
[[turnstile.sites]]
sitekey = "page"
hostnames = ["c.example", "127.0.0.1"]
shadow = true
"#;

fn sites(toml: &str) -> String {
    format!("{toml}\n{SITES}")
}

async fn post_start(env: &Env, ip: &str, widget: Value) -> Resp {
    env.post(START, ip, &json!({"v": 1, "turnstile": widget}))
        .await
}

fn open_widget() -> Value {
    json!({"sitekey": "open", "host": "a.example", "action": "sign-up", "cdata": "c_1"})
}

/// Run a `PROBE_PASS` widget flow to its pass; the terminal reply and the run.
async fn widget_flow(env: &Env, widget: Value) -> (Value, String) {
    let probe = post_start(env, BROWSER, widget).await.json();
    assert_eq!(probe["next"], "probe", "{probe}");
    assert!(probe.get("response").is_none(), "not terminal yet");
    env.advance(50);
    hit_hidden(env, &probe).await;
    env.advance(50);
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    (r.json(), probe["load"].as_str().unwrap().to_owned())
}

async fn widget_token(env: &Env, widget: Value) -> String {
    widget_flow(env, widget).await.0["response"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn post_json(env: &Env, uri: &str, body: &Value) -> Resp {
    env.send(request(
        "POST",
        uri,
        BROWSER,
        &[("content-type", "application/json; charset=utf-8")],
        serde_json::to_vec(body).unwrap(),
    ))
    .await
}

/// A url-encoded form, the way a site's backend posts it (the values here need no escaping).
async fn post_form(env: &Env, uri: &str, fields: &[(&str, &str)]) -> Resp {
    let body: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={v}")).collect();
    env.send(request(
        "POST",
        uri,
        BROWSER,
        &[("content-type", "application/x-www-form-urlencoded")],
        body.join("&").into_bytes(),
    ))
    .await
}

async fn siteverify(env: &Env, secret: &str, response: &str) -> Value {
    let r = post_form(
        env,
        SITEVERIFY,
        &[
            ("secret", secret),
            ("response", response),
            ("remoteip", HOME_IP),
        ],
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    r.json()
}

fn assert_codes(reply: &Value, code: &str) {
    assert_eq!(
        (&reply["success"], &reply["error-codes"]),
        (&json!(false), &json!([code])),
        "{reply}"
    );
}

#[tokio::test]
async fn a_widget_flow_ends_in_a_token_that_verifies_once_and_takes_an_outcome() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    let (next, run) = widget_flow(&env, open_widget()).await;
    assert_eq!(next["next"], "pass");
    let token = next["response"].as_str().unwrap().to_owned();
    assert!(token.len() <= 2048);

    let first = siteverify(&env, OPEN_SECRET, &token).await;
    assert_eq!(
        first,
        json!({
            "success": true,
            "error-codes": [],
            // T0 plus the 100 ms the flow took.
            "challenge_ts": "2023-11-14T22:13:20.600Z",
            "hostname": "a.example",
            "action": "sign-up",
            "cdata": "c_1",
            "detomate": {"run": run, "would": "pass"},
        })
    );
    // JSON is taken too, and the token is spent.
    let again = post_json(
        &env,
        SITEVERIFY,
        &json!({"secret": OPEN_SECRET, "response": token, "idempotency_key": "x"}),
    )
    .await
    .json();
    assert_codes(&again, "timeout-or-duplicate");
    assert_eq!(again["detomate"], json!({"run": run, "would": "duplicate"}));

    let r = post_form(
        &env,
        OUTCOME,
        &[("secret", OPEN_SECRET), ("run", &run), ("outcome", "spam")],
    )
    .await;
    assert_eq!(r.json(), json!({"success": true, "error-codes": []}));

    let lines = lines_so_far(&env);
    let stages: Vec<_> = lines.iter().map(|l| l["stage"].as_str().unwrap()).collect();
    assert_eq!(stages, ["passive", "probe", "verify", "verify", "outcome"]);
    assert!(lines.iter().all(|l| l["site"] == "open"));
    assert!(
        lines
            .iter()
            .all(|l| l["run"] == run && l["rel"] == lines[0]["rel"])
    );
    assert_eq!(
        (
            &lines[2]["would"],
            &lines[2]["shadow"],
            &lines[2]["success"]
        ),
        (&json!("pass"), &json!(false), &json!(true))
    );
    assert_eq!(lines[3]["success"], false);
    assert_eq!(lines[4]["outcome"], "spam");
    let text = serde_json::to_string(&lines).unwrap();
    for secret in [OPEN_SECRET, token.as_str(), HOME_IP, BROWSER] {
        assert!(!text.contains(secret), "{secret}");
    }
}

#[tokio::test]
async fn an_enforcing_site_rejects_missing_wrong_foreign_and_stale_input() {
    let env = Env::new(&sites(PROBE_PASS));
    let token = widget_token(&env, open_widget()).await;
    let foreign = widget_token(&env, json!({"sitekey": "shadow", "host": "b.example"})).await;

    assert_codes(&siteverify(&env, "", &token).await, "missing-input-secret");
    assert_codes(
        &siteverify(&env, "not-the-secret-0123456789abcdefg", &token).await,
        "invalid-input-secret",
    );
    let r = siteverify(&env, OPEN_SECRET, "").await;
    assert_codes(&r, "missing-input-response");
    assert_eq!(r["detomate"], json!({"would": "missing"}));
    for garbage in ["nonsense", &token[..token.len() - 2], &"x".repeat(3000)] {
        let r = siteverify(&env, OPEN_SECRET, garbage).await;
        assert_codes(&r, "invalid-input-response");
        assert_eq!(r["detomate"], json!({"would": "invalid"}));
    }
    let r = siteverify(&env, OPEN_SECRET, &foreign).await;
    assert_codes(&r, "invalid-input-response");
    assert!(r.get("hostname").is_none(), "another site's page: {r}");

    // Bodies that cannot be read, and one that is too big.
    for (kind, body) in [
        ("application/json", "{\"secret\":"),
        ("multipart/form-data; boundary=x", "--x--"),
    ] {
        let r = env
            .send(request(
                "POST",
                SITEVERIFY,
                BROWSER,
                &[("content-type", kind)],
                body.into(),
            ))
            .await;
        assert_eq!(r.status, StatusCode::OK);
        assert_codes(&r.json(), "bad-request");
    }
    let r = post_form(&env, SITEVERIFY, &[("secret", &"s".repeat(9000))]).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_codes(&r.json(), "bad-request");

    // None of the above spent anything: the token is good to the last of its 300 s...
    let late = widget_token(&env, open_widget()).await;
    env.advance(300_000);
    assert_eq!(siteverify(&env, OPEN_SECRET, &late).await["success"], true);
    // ...and `token`, issued before it, is stale.
    let r = siteverify(&env, OPEN_SECRET, &token).await;
    assert_codes(&r, "timeout-or-duplicate");
    assert_eq!(r["detomate"]["would"], "expired");
}

#[tokio::test]
async fn a_shadow_site_never_fails_a_right_secret_and_records_what_it_would_have_said() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    let (next, run) = widget_flow(&env, json!({"sitekey": "shadow", "host": "b.example"})).await;
    let token = next["response"].as_str().unwrap().to_owned();
    let foreign = widget_token(&env, open_widget()).await;
    let stale = widget_token(&env, json!({"sitekey": "shadow", "host": "b.example"})).await;
    let mut said = Vec::new();
    for response in [
        token.as_str(),
        token.as_str(),
        "",
        "nonsense",
        foreign.as_str(),
    ] {
        said.push(siteverify(&env, SHADOW_SECRET, response).await);
    }
    env.advance(300_001);
    said.push(siteverify(&env, SHADOW_SECRET, &stale).await);
    for r in &said {
        assert_eq!(
            (&r["success"], &r["error-codes"]),
            (&json!(true), &json!([])),
            "{r}"
        );
    }
    let would: Vec<_> = said.iter().map(|r| &r["detomate"]["would"]).collect();
    assert_eq!(
        would,
        [
            "pass",
            "duplicate",
            "missing",
            "invalid",
            "invalid",
            "expired"
        ]
    );
    assert_eq!(said[0]["detomate"]["run"], run);
    assert!(said[2]["detomate"].get("run").is_none());
    assert!(said[3]["detomate"].get("run").is_none());
    assert_codes(
        &siteverify(&env, "wrong", &token).await,
        "invalid-input-secret",
    );

    let verify: Vec<Value> = lines_so_far(&env)
        .into_iter()
        .filter(|l| l["stage"] == "verify")
        .collect();
    assert_eq!(verify.len(), said.len(), "the wrong secret wrote nothing");
    assert!(
        verify
            .iter()
            .all(|l| l["site"] == "shadow" && l["shadow"] == true && l["success"] == true)
    );
    assert_eq!(verify[2]["would"], "missing");
    assert!(verify[2].get("run").is_none());
}

#[tokio::test]
async fn a_refusal_carries_a_token_that_only_a_shadow_site_lets_through() {
    let env = Env::new(&with_record(&sites(SKIP_TO_GATE)));
    for (site, host, secret) in [
        ("open", "a.example", OPEN_SECRET),
        ("shadow", "b.example", SHADOW_SECRET),
    ] {
        // Decided at the passive stage from a hosting network: no load, but still a run.
        let next = post_start(&env, HOSTING_IP, json!({"sitekey": site, "host": host}))
            .await
            .json();
        assert_eq!(next["next"], "refuse", "{next}");
        let r = siteverify(&env, secret, next["response"].as_str().unwrap()).await;
        assert_eq!(r["detomate"]["would"], "refuse", "{r}");
        if site == "open" {
            assert_codes(&r, "invalid-input-response");
        } else {
            assert_eq!(r["success"], true, "{r}");
        }
        let lines = lines_so_far(&env);
        let passive = &lines[lines.len() - 2];
        assert_eq!(
            (&passive["stage"], &passive["dec"], &passive["site"]),
            (&json!("passive"), &json!("refuse"), &json!(site))
        );
        assert_eq!(passive["run"], r["detomate"]["run"]);
    }
}

#[tokio::test]
async fn the_heavy_answer_ends_a_widget_flow_in_a_token_too() {
    let env = paid_env(&sites(HEAVY));
    let probe = post_start(&env, BROWSER, open_widget()).await.json();
    env.advance(100);
    let next = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1()))
        .await
        .json();
    assert_eq!(next["next"], "heavy", "{next}");
    assert!(next.get("response").is_none());
    let (p, nonces) = solve_heavy(&next);
    env.advance(at_probe_rate_ms(&p, &nonces));
    let done = env
        .post(HEAVY_API, BROWSER, &heavy_body(&next, "widget", &nonces))
        .await
        .json();
    assert_eq!(done["next"], "pass", "{done}");
    let r = siteverify(&env, OPEN_SECRET, done["response"].as_str().unwrap()).await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["detomate"]["run"], probe["load"]);
    assert_eq!(r["action"], "sign-up");
}

#[tokio::test]
async fn an_unanswered_widget_challenge_expires_under_its_site() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    post_start(&env, BROWSER, open_widget()).await;
    env.advance(301_000);
    env.check("/", &[]).await;
    let lines = lines_so_far(&env);
    let expired = lines.iter().find(|l| l["stage"] == "expired").unwrap();
    assert_eq!(expired["site"], "open");
    // The visit that is no widget's has no site.
    assert!(lines.last().unwrap().get("site").is_none());
}

#[tokio::test]
async fn start_refuses_unknown_sites_unlisted_hosts_and_bad_fields() {
    let env = Env::new(&sites(PROBE_PASS));
    for widget in [
        json!({"sitekey": "nope", "host": "a.example"}),
        json!({"sitekey": "open", "host": "b.example"}),
        json!({"sitekey": "open", "host": "evil.a.example"}),
        json!({"sitekey": "open"}),
        json!({"sitekey": "open", "host": "a.example", "action": "a b"}),
        json!({"sitekey": "open", "host": "a.example", "action": "a".repeat(33)}),
        json!({"sitekey": "open", "host": "a.example", "cdata": "c".repeat(256)}),
        json!("open"),
    ] {
        let r = post_start(&env, BROWSER, widget.clone()).await;
        assert_eq!(
            error_of(&r),
            (StatusCode::BAD_REQUEST, json!("bad_site")),
            "{widget}"
        );
    }
    let longest = json!({"sitekey": "open", "host": "a.example", "action": "a".repeat(32), "cdata": "c".repeat(255)});
    assert_eq!(
        post_start(&env, BROWSER, longest).await.json()["next"],
        "probe"
    );
    // A plain widget start is as before: no token anywhere.
    let r = env.post(START, BROWSER, &json!({"v": 1})).await;
    assert_eq!(r.json()["next"], "probe");
}

#[tokio::test]
async fn without_sites_nothing_of_the_turnstile_api_exists() {
    let env = Env::new(PROBE_PASS);
    std::fs::write(env.dir.path().join("assets/frame.js"), "// frame").unwrap();
    for uri in [
        "/__detomate/turnstile/v0/api.js",
        "/__detomate/turnstile/v0/frame?sitekey=open&host=a.example",
        "/__detomate/a/frame.js",
    ] {
        assert_eq!(
            env.get(uri, BROWSER, &[]).await.status,
            StatusCode::NOT_FOUND,
            "{uri}"
        );
    }
    for uri in [SITEVERIFY, OUTCOME] {
        let r = post_form(&env, uri, &[("secret", TEST_PASS), ("response", "x")]).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{uri}");
    }
    // The extra object in `start` means nothing.
    let r = post_start(&env, BROWSER, json!({"sitekey": "nope"})).await;
    assert_eq!(r.json()["next"], "probe", "{}", r.text());
}

#[tokio::test]
async fn test_keys_answer_like_turnstile_dummies_and_only_when_enabled() {
    let toml = with_record(&format!(
        "{}\n[turnstile]\ntest_keys = true\n",
        sites(PROBE_PASS)
    ));
    let env = Env::new(&toml);
    let ok = siteverify(&env, TEST_PASS, "XXXX.DUMMY.TOKEN.XXXX").await;
    assert_eq!(
        ok,
        json!({
            "success": true,
            "error-codes": [],
            "challenge_ts": "2023-11-14T22:13:20.500Z",
            "hostname": "localhost",
            "action": "",
            "cdata": "",
            "detomate": {"run": "test", "would": "pass"},
        })
    );
    let fail = siteverify(&env, "2x0000000000000000000000000000000AA", "x").await;
    assert_codes(&fail, "invalid-input-response");
    let spent = siteverify(&env, "3x0000000000000000000000000000000AA", "x").await;
    assert_codes(&spent, "timeout-or-duplicate");
    assert_codes(
        &siteverify(&env, TEST_PASS, "").await,
        "missing-input-response",
    );
    let r = post_form(
        &env,
        OUTCOME,
        &[("secret", TEST_PASS), ("run", "test"), ("outcome", "real")],
    )
    .await;
    assert_eq!(r.json()["success"], true);
    assert!(lines_so_far(&env).is_empty(), "test keys record nothing");

    let off = Env::new(&sites(PROBE_PASS));
    assert_codes(
        &siteverify(&off, TEST_PASS, "x").await,
        "invalid-input-secret",
    );
}

#[tokio::test]
async fn outcome_checks_the_secret_the_run_and_the_word() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    let long = "r".repeat(65);
    for (secret, run, outcome, code) in [
        ("", "abc", "real", "missing-input-secret"),
        ("wrong", "abc", "real", "invalid-input-secret"),
        (OPEN_SECRET, "", "real", "bad-request"),
        (OPEN_SECRET, "a.b", "real", "bad-request"),
        (OPEN_SECRET, long.as_str(), "real", "bad-request"),
        (OPEN_SECRET, "abc", "ham", "bad-request"),
    ] {
        let r = post_form(
            &env,
            OUTCOME,
            &[("secret", secret), ("run", run), ("outcome", outcome)],
        )
        .await;
        assert_eq!(r.status, StatusCode::OK);
        assert_codes(&r.json(), code);
    }
    assert!(lines_so_far(&env).is_empty());
    let r = post_json(
        &env,
        OUTCOME,
        &json!({"secret": SHADOW_SECRET, "run": "abc_-9", "outcome": "real"}),
    )
    .await;
    assert_eq!(r.json(), json!({"success": true, "error-codes": []}));
    let lines = lines_so_far(&env);
    assert_eq!(
        lines[0],
        json!({"ts": T0, "stage": "outcome", "site": "shadow", "rel": lines[0]["rel"], "run": "abc_-9", "outcome": "real"})
    );
}

/// The stamp in a frame served to `ip`.
async fn frame_stamp(env: &Env, ip: &str) -> String {
    let r = env
        .get(
            "/__detomate/turnstile/v0/frame?sitekey=open&host=a.example",
            ip,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    r.text()
        .split_once("<meta name=\"detomate-stamp\" content=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(stamp, _)| stamp.to_owned())
        .expect("the frame carries a stamp")
}

#[tokio::test]
async fn a_widget_start_is_compared_with_the_frame_it_was_served() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    let stamp = frame_stamp(&env, HOME_IP).await;
    env.advance(900);
    let forged = format!("x{stamp}");
    for (ip, sent) in [
        (HOME_IP, Some(stamp.as_str())),
        (HOSTING_IP, Some(stamp.as_str())),
        (HOME_IP, None),
        (HOME_IP, Some(forged.as_str())),
    ] {
        let mut body = json!({"v": 1, "turnstile": open_widget()});
        if let Some(sent) = sent {
            body["stamp"] = json!(sent);
        }
        assert_eq!(env.post(START, ip, &body).await.status, StatusCode::OK);
    }
    let lines = lines_so_far(&env);
    let seen: Vec<&Value> = lines.iter().map(|l| &l["cli"]["widget_frame"]).collect();
    assert_eq!(
        seen,
        [
            &json!({"stamp": "ok", "age_ms": 900, "same_ip": true, "same_asn": true}),
            &json!({"stamp": "ok", "age_ms": 900, "same_ip": false, "same_asn": false}),
            &json!({"stamp": "missing"}),
            &json!({"stamp": "invalid"}),
        ]
    );
    assert_eq!(
        reason_of(&lines[1], "widget_frame")["why"],
        "frame was fetched over a different network"
    );
    // Recorded, not counted: the module is not switched on by default.
    assert_eq!(reason_of(&lines[1], "widget_frame")["eff"], 0.0);
}

#[tokio::test]
async fn the_frame_finding_of_start_stays_with_the_load() {
    let env = Env::new(&with_record(&sites(PROBE_PASS)));
    let stamp = frame_stamp(&env, BROWSER).await;
    let body = json!({"v": 1, "turnstile": open_widget(), "stamp": stamp});
    let probe = env.post(START, BROWSER, &body).await.json();
    env.advance(50);
    hit_hidden(&env, &probe).await;
    env.advance(50);
    // What a client says under the module's name is not believed.
    let mut s1 = s1();
    s1["widget_frame"] = json!({"other": 1});
    let r = env
        .post(ANSWER, BROWSER, &answer_body(&probe, "widget", &s0(), s1))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let lines = lines_so_far(&env);
    assert_eq!(lines[1]["stage"], "probe");
    assert_eq!(
        lines[1]["cli"]["widget_frame"],
        lines[0]["cli"]["widget_frame"]
    );
    assert_eq!(lines[1]["cli"]["widget_frame"]["stamp"], "ok");
}

#[tokio::test]
async fn the_frame_is_served_only_for_a_sites_own_pages_and_only_they_may_embed_it() {
    let env = Env::new(&sites(PROBE_PASS));
    let csp = |ancestors: &str| {
        format!(
            "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors {ancestors}"
        )
    };
    for (query, ancestors) in [
        (
            "sitekey=open&host=a.example&id=w1&action=&cdata=",
            "https://a.example http://localhost:*",
        ),
        (
            "sitekey=page&host=127.0.0.1",
            "https://c.example http://127.0.0.1:*",
        ),
    ] {
        let r = env
            .get(
                &format!("/__detomate/turnstile/v0/frame?{query}"),
                BROWSER,
                &[],
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{query}");
        assert_eq!(
            r.header("content-security-policy"),
            Some(csp(ancestors).as_str())
        );
        assert_eq!(r.header("content-type"), Some("text/html; charset=utf-8"));
        assert_eq!(r.header("cache-control"), Some("no-store"));
        assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
        assert!(r.header("x-frame-options").is_none());
        assert!(r.text().contains(
            "<body><main><p role=\"status\" aria-live=\"polite\">Checking your browser…</p></main>\n<script type=\"module\" src=\"/__detomate/a/frame.js\"></script></body>"
        ));
    }
    for query in [
        "sitekey=nope&host=a.example",
        "sitekey=open&host=b.example",
        "sitekey=open",
        "host=a.example",
        "",
    ] {
        let r = env
            .get(
                &format!("/__detomate/turnstile/v0/frame?{query}"),
                BROWSER,
                &[],
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{query}");
    }
    for (uri, body) in [
        ("/__detomate/turnstile/v0/api.js", "// api"),
        ("/__detomate/a/frame.js", "// frame"),
    ] {
        let r = env.get(uri, BROWSER, &[]).await;
        assert_eq!((r.status, r.text()), (StatusCode::OK, body), "{uri}");
        assert_eq!(
            r.header("content-type"),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(r.header("cache-control"), Some("public, max-age=300"));
        assert!(r.header("cross-origin-resource-policy").is_none());
    }
}

#[test]
fn sites_need_their_secrets_and_client_files_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::from_toml(SITES).unwrap();
    c.service.secret_file = dir.path().join("secret");
    c.service.assets_dir = dir.path().to_path_buf();
    let start = |c: &Config, env: &dyn Fn(&str) -> Option<String>| {
        build_with_env(c.clone(), Arc::new(|| T0), GateSet::default(), env)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    assert!(start(&c, &site_secrets).unwrap_err().contains("api.js"));
    std::fs::write(dir.path().join("api.js"), "").unwrap();
    std::fs::write(dir.path().join("frame.js"), "").unwrap();
    start(&c, &site_secrets).unwrap();
    for (env, what) in [
        ((|_| None) as fn(&str) -> Option<String>, "is not set"),
        (|_| Some("short".into()), "at least 32"),
        (|_| Some(OPEN_SECRET.into()), "share a secret"),
    ] {
        let err = start(&c, &env).unwrap_err();
        assert!(err.contains(what), "{err}");
    }
}
