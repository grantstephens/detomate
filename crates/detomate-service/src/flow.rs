//! The evaluation pipeline: forward-auth check, widget start, answer, no-script continue,
//! pass notes and the interstitial page. Nothing here touches sockets; every function takes
//! `now_ms` as a parameter.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use detomate_core::{
    Decision, Engine, EngineError, Exit, Funnel, GateAction, GateRequest, GateSet, Report,
    StageMix, Trust, startup_report,
};
use detomate_modules::ua;
use detomate_pow::Work;
use detomate_pow::{DifficultyRange, HeavyRange};
use detomate_proto::{Scores, Signals, Stage, Value};
use detomate_token::{
    CHALLENGE_TTL_SECS, MAX_TOKEN_LEN, ResponseClaims, Secret, TokenError, TokenService,
};
use http::{HeaderMap, header};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::asn::{AsnDb, IpToAsnTsv, LayeredDb, NullAsnDb};
use crate::asn_types::AsnTypes;
use crate::config::{CheckSrc, Config, ConfigError, NoScript};
use crate::geo::GeoDb;
use crate::observe::{HeavyAttach, LoadObs, LoadStore, Pending, Profile, UploadRefused, random_id};
use crate::payload;
use crate::prefixes::PrefixSet;
use crate::record::{Dec, ExpiredLine, LabelRec, Line, PhysicsLine, Price, Recorder, Src};
use crate::signals::{self, EdgeConfig, RequestMeta};
use crate::storage::FileSecretStorage;
use crate::turnstile::{SiteVisit, Turnstile};

/// Wall clock in unix milliseconds.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The system clock.
pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    })
}

/// Name of the admission cookie.
pub const COOKIE_NAME: &str = "detomate_pass";
/// Lifetime of the pass note handed to a gate.
pub const GATE_TOKEN_TTL_SECS: u64 = 300;
/// The record's release: the tag the image was built for, else the crate version.
const RELEASE: &str = match option_env!("DETOMATE_RELEASE") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};
/// Highest solve rate a heavy puzzle is sized for, hashes per second. The highest real one
/// recorded was 3.5e6; a stalled hidden request can make any visitor read far faster.
const SIZING_HPS_MAX: f64 = 5.0e6;
/// Keys only the server may put into a module payload.
const RESERVED_KEYS: [&str; 21] = [
    "up_asked",
    "up_spent_ms",
    "up_budget_ms",
    "up_elsewhere",
    "hps",
    "hashes",
    "srv_dt_ms",
    "html_age_ms",
    "heavy_hps",
    "srv_rtts",
    "bytes",
    "ms",
    "cli_ms",
    "chunks",
    "ms_adj",
    "rtt_ms",
    "detail",
    "stamp",
    "age_ms",
    "same_ip",
    "same_asn",
];
/// Largest single upload chunk accepted, bytes.
pub const UP_CHUNK_MAX: usize = 262_144;
/// Most client-measured round trips accepted in `latency_probe.rtts`.
const MAX_RTTS: usize = 16;
// UNVERIFIED: from one slow phone (500-800 ms round trips, first 32 KB chunk aborted at 1.9 s).
/// Round trips added to the upload budget per client round trip: the first chunk pays for a new
/// connection, slow start and its own acknowledgement before a byte counts.
const UP_RTT_ROUNDS: f64 = 4.0;
/// The upload budget never grows past this (when the configured one is smaller), in ms.
const UP_BUDGET_MAX_MS: f64 = 6_000.0;
/// Proxy log-odds from which a visit is asked for `heavy.upload_proxied_bytes`: a hosting or VPN
/// address, a long hop past the edge or a relayed connection each reach it.
const UPLOAD_PROXIED_NATS: f64 = 0.2;
/// Largest client-measured duration accepted (`rtts` entries, `up_ms`), in ms.
const MAX_CLIENT_MS: f64 = 600_000.0;
/// Largest accepted `nonces` array (the puzzle never asks for more).
const MAX_NONCES: usize = detomate_pow::MAX_COUNT as usize;
/// The same for a heavy answer.
const MAX_HEAVY_NONCES: usize = detomate_pow::HEAVY_MAX_COUNT as usize;
/// Nonces are JSON integers a browser can count to.
const MAX_NONCE: u64 = 1 << 53;
const MAX_RETURN_LEN: usize = 2048;
/// Longest label header accepted (what the proxy forwards from the `dlabel` cookie).
const MAX_LABEL_LEN: usize = 128;
/// Name of the label cookie.
pub const LABEL_COOKIE: &str = "dlabel";
/// Lifetime of a label cookie, seconds.
pub const LABEL_TTL_SECS: u64 = 86_400;
/// Most labels issued to one client address per hour.
const LABEL_ISSUES_PER_HOUR: usize = 6;
/// Most client addresses tracked for the label rate limit.
const LABEL_TRACKED_MAX: usize = 10_000;
const HOUR_MS: u64 = 3_600_000;
/// Longest label request body, bytes.
pub const MAX_LABEL_BODY: usize = 256;
/// Largest `POST P/api/physics` body: the dump is about 8 KiB, with headroom for more devices' strings.
pub const MAX_PHYSICS_BODY: usize = 32 * 1024;
const LABEL_KINDS: [&str; 2] = ["calibrate", "human"];
const LABEL_DEVICES: [&str; 3] = ["phone", "tablet", "desktop"];
/// How long the first and the render call of one challenge page may be apart and still be the
/// same visit, ms.
const RENDER_LINK_MS: u64 = 30_000;
/// Most recent challenge pages remembered for the render call.
const RENDER_LINKS_MAX: usize = 1024;

const INTERSTITIAL: &str = include_str!("../templates/interstitial.html");

/// What the HTTP layer knows about the connection.
#[derive(Clone, Copy, Debug)]
pub struct PeerInfo {
    pub addr: SocketAddr,
    /// Smoothed TCP RTT of the accepted connection, if it could be read.
    pub rtt_us: Option<u32>,
}

/// The engine a configuration describes. `engine_cfg` is `config.engine`, with what the
/// deployment provides filled in by a caller that reports on it.
pub(crate) fn build_engine(
    config: &Config,
    engine_cfg: detomate_core::Config,
) -> Result<Engine, EngineError> {
    Engine::new(
        engine_cfg,
        detomate_modules::all_with(detomate_modules::OriginRtt {
            default_ms: config.net.origin_rtt_ms,
            by_colo: config.net.origin_rtt_by_colo.clone(),
        }),
    )
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    /// `record.label_key_env` names a variable that is unset or not 64 hex characters.
    #[error("record.label_key_env: {0}")]
    LabelKey(String),
    /// A site's secret is unusable, or the client files of the Turnstile-style API are missing.
    #[error("turnstile: {0}")]
    Turnstile(String),
    #[error("{what}: {source}")]
    Io {
        what: &'static str,
        source: std::io::Error,
    },
}

impl BuildError {
    fn io(what: &'static str) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::Io { what, source }
    }
}

/// A request failure with its wire code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiError {
    BadRequest,
    TooLarge,
    Expired,
    Replayed,
    BadSolution,
    UnknownLoad,
    Unsupported,
    /// A `start` of a Turnstile-style widget named an unknown site, a host the site does not
    /// list, or a bad field.
    BadSite,
    /// Every heavy verification slot is taken.
    Busy,
    /// Too many labels issued to this client address.
    RateLimited,
    /// Our own failure (storage, randomness). Not in the contract's list; always a 500.
    Internal,
}

impl ApiError {
    pub fn code(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::TooLarge => "too_large",
            Self::Expired => "expired",
            Self::Replayed => "replayed",
            Self::BadSolution => "bad_solution",
            Self::UnknownLoad => "unknown_load",
            Self::Unsupported => "unsupported",
            Self::BadSite => "bad_site",
            Self::Busy => "busy",
            Self::RateLimited => "rate_limited",
            Self::Internal => "internal",
        }
    }

    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest | Self::Unsupported | Self::BadSite => 400,
            Self::TooLarge => 413,
            Self::Expired => 410,
            Self::Replayed => 409,
            Self::BadSolution => 422,
            Self::UnknownLoad => 404,
            Self::Busy | Self::RateLimited => 429,
            Self::Internal => 500,
        }
    }
}

fn token_err(e: TokenError) -> ApiError {
    match e {
        TokenError::Expired => ApiError::Expired,
        TokenError::Replayed => ApiError::Replayed,
        TokenError::Pow(_) => ApiError::BadSolution,
        TokenError::Storage(_) | TokenError::Rng => {
            tracing::error!("token service failed: {e}");
            ApiError::Internal
        }
        _ => ApiError::BadRequest,
    }
}

/// The `Next` response object.
#[derive(Debug, Serialize)]
pub struct Next {
    v: u8,
    #[serde(flatten)]
    pub kind: NextKind,
    /// The response token, on the terminal replies of a Turnstile-style flow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "next", rename_all = "lowercase")]
pub enum NextKind {
    Pass {
        pass: String,
        exp: u64,
        trust: &'static str,
    },
    Probe(ProbeInfo),
    Heavy(HeavyInfo),
    Gate {
        url: String,
    },
    Refuse,
}

impl Next {
    fn new(kind: NextKind) -> Self {
        Self {
            v: 1,
            kind,
            response: None,
        }
    }
}

/// A challenge ready to hand to a client.
#[derive(Debug, Serialize)]
pub struct ProbeInfo {
    pub load: String,
    pub chal: String,
    pub prefix: String,
    pub bits: u8,
    pub count: u8,
    pub ttl_s: u64,
    pub h: String,
    pub hi: String,
    /// Latency ping endpoint.
    pub ping: String,
    pub api: String,
    /// What this visit is asked to measure (`gl_signature`); absent when the load has no profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<Profile>,
}

/// The upload test offered with a heavy challenge.
#[derive(Debug, Serialize)]
pub struct UpInfo {
    pub api: String,
    pub bytes: u32,
    pub budget_ms: u32,
}

/// A heavy challenge ready to hand to a client.
#[derive(Debug, Serialize)]
pub struct HeavyInfo {
    pub load: String,
    pub chal: String,
    pub prefix: String,
    pub bits: u8,
    pub count: u8,
    pub mem: u8,
    pub ttl_s: u64,
    pub api: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<UpInfo>,
}

/// What `P/check` tells the proxy.
#[derive(Debug)]
pub enum Checked {
    /// A service path: always allowed.
    Open,
    /// A valid pass note.
    Note {
        band: u8,
    },
    /// Looks fine; let through with score headers.
    Clean {
        scores: Scores,
        trust: Trust,
    },
    /// Needs a probe; the page to show.
    Interstitial(String),
    Redirect(String),
    Refuse,
}

/// Result of `P/api/answer`.
#[derive(Debug)]
pub struct Answered {
    pub next: Next,
    /// The note to set as a cookie (interstitial mode, passed).
    pub cookie_note: Option<String>,
}

/// Result of `P/continue`.
#[derive(Debug)]
pub enum Continued {
    Expired,
    Refuse,
    /// `guard.noscript = "refuse"`: no pass without JavaScript.
    NoScript,
    Go {
        to: String,
        note: Option<String>,
    },
}

enum Verdict {
    Pass(Trust),
    Probe,
    Redirect(String),
    Refuse,
}

#[derive(Deserialize)]
struct AnswerBody {
    mode: AnswerMode,
    load: String,
    chal: String,
    nonces: Vec<u64>,
    s0: String,
    #[serde(default)]
    s1: Option<serde_json::Map<String, serde_json::Value>>,
}

/// The `src` of an answer: where the load came from, whatever the client says its mode is.
fn answer_src(obs: &LoadObs) -> Src {
    if obs.interstitial {
        Src::Interstitial
    } else {
        Src::Widget
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum AnswerMode {
    Widget,
    Interstitial,
}

#[derive(Deserialize)]
struct HeavyBody {
    mode: AnswerMode,
    load: String,
    chal: String,
    nonces: Vec<u64>,
    /// The client's own timing of its upload, ms.
    #[serde(default)]
    up_ms: Option<f64>,
}

/// Everything a request needs, built once at startup.
pub struct Flow {
    pub config: Config,
    pub engine: Engine,
    pub funnel: Funnel,
    pub gates: GateSet,
    pub tokens: TokenService,
    pub loads: LoadStore,
    pub asn: Arc<dyn AsnDb>,
    pub mix: StageMix,
    pub edge: EdgeConfig,
    /// The Turnstile-style sites; `None` without any.
    pub turnstile: Option<Turnstile>,
    /// Slots for heavy verification; a request that finds none free gets `busy`.
    pub heavy_permits: Arc<tokio::sync::Semaphore>,
    range: DifficultyRange,
    pub(crate) recorder: Option<Recorder>,
    /// `<release>/<scoring config hash>`, the record's `rel`.
    pub(crate) rel: String,
    /// The last challenge pages handed out by `P/check`: `(client key, load, ms)`, oldest first.
    render_links: Mutex<VecDeque<([u8; 32], String, u64)>>,
    /// Label issue times per client address hash.
    label_issues: Mutex<HashMap<[u8; 32], VecDeque<u64>>>,
    clock: Clock,
}

/// Per-request context of the record: where the evaluation comes from and whether it is a
/// repeat of one already recorded (the render call of a challenge page).
#[derive(Clone, Copy)]
struct Visit<'h> {
    src: Src,
    headers: &'h HeaderMap,
    quiet: bool,
    /// The sitekey of a Turnstile-style flow.
    site: Option<&'h str>,
}

impl Flow {
    /// Validate `config`, load the secret, key and ASN files and build the engine. `env` reads the
    /// environment variables the config names. The returned report is what the owner should read
    /// before going live.
    pub fn new(
        config: Config,
        clock: Clock,
        gates: GateSet,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(Self, Report), BuildError> {
        config.validate()?;
        let turnstile = Turnstile::new(&config.turnstile, &config.service.assets_dir, env)
            .map_err(BuildError::Turnstile)?;
        let edge = config
            .edge_config()
            .map_err(BuildError::io("net.edge_key_file"))?;
        // What this deployment provides follows from how it is set up, so the startup report
        // is about the real thing: it always serves the client script.
        let mut engine_cfg = config.engine.clone();
        engine_cfg.caps.script = true;
        engine_cfg.caps.edge =
            config.net.mode == signals::NetModeCfg::Cdn && edge.edge_key.is_some();
        engine_cfg.caps.direct = config.net.mode == signals::NetModeCfg::Direct;
        let engine = build_engine(&config, engine_cfg)?;
        let net = &config.net;
        let asn: Arc<dyn AsnDb> = match &net.asn_tsv {
            Some(p) => Arc::new(LayeredDb {
                base: IpToAsnTsv::load(p).map_err(BuildError::io("net.asn_tsv"))?,
                geo: net
                    .geo_dir
                    .as_deref()
                    .map(GeoDb::load_dir)
                    .transpose()
                    .map_err(BuildError::io("net.geo_dir"))?,
                types: net
                    .asn_types
                    .as_deref()
                    .map(AsnTypes::load)
                    .transpose()
                    .map_err(BuildError::io("net.asn_types"))?,
                hosting: net
                    .hosting_dir
                    .as_deref()
                    .map(PrefixSet::load_dir)
                    .transpose()
                    .map_err(BuildError::io("net.hosting_dir"))?,
                vpn: net
                    .vpn_dir
                    .as_deref()
                    .map(PrefixSet::load_dir)
                    .transpose()
                    .map_err(BuildError::io("net.vpn_dir"))?,
            }),
            None => Arc::new(NullAsnDb),
        };
        let storage = FileSecretStorage::open(&config.service.secret_file)
            .map_err(BuildError::io("service.secret_file"))?;
        let label_secret = config
            .record
            .label_key_env
            .as_deref()
            .map(|name| parse_label_key(name, env(name).as_deref()))
            .transpose()?;
        let recorder = config
            .record
            .dir
            .as_ref()
            .map(|d| Recorder::new(d, config.record.max_bytes_per_day))
            .transpose()
            .map_err(BuildError::io("record.dir"))?;
        let mut report = startup_report(&engine, &gates);
        if config.net.mode == signals::NetModeCfg::Cdn {
            if edge.edge_key.is_none() {
                report.warnings.push("net.mode is cdn but net.edge_key_file is not set: every edge header will be ignored".into());
            }
            if edge.trusted_proxies.is_empty() {
                report.warnings.push("net.mode is cdn but net.trusted_proxies is empty: every edge header will be ignored".into());
            }
        }
        let rel = format!("{RELEASE}/{}", config_hash(engine.config()));
        let flow = Self {
            funnel: Funnel::new(engine.config()),
            heavy_permits: Arc::new(tokio::sync::Semaphore::new(config.heavy.verify_parallelism)),
            rel,
            render_links: Mutex::new(VecDeque::new()),
            label_issues: Mutex::new(HashMap::new()),
            range: DifficultyRange {
                min_bits: config.stage2.min_bits,
                max_bits: config.stage2.max_bits,
            },
            tokens: {
                let t = TokenService::new(Arc::new(storage));
                match label_secret {
                    Some(s) => t.with_label_secret(s),
                    None => t,
                }
            },
            loads: LoadStore::new(config.service.max_loads),
            mix: StageMix::new(),
            engine,
            gates,
            asn,
            edge,
            turnstile,
            recorder,
            clock,
            config,
        };
        Ok((flow, report))
    }

    /// Read the clock. Handlers call this once per request.
    pub fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    pub fn prefix(&self) -> &str {
        &self.config.service.prefix
    }

    fn is_trusted(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.edge.trusted_proxies.iter().any(|n| n.contains(&ip))
    }

    /// Forward-auth: what to tell the proxy about the original request.
    pub fn check(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        now_ms: u64,
    ) -> Result<Checked, ApiError> {
        self.flush_expired(now_ms);
        let uri = self
            .is_trusted(peer.addr.ip())
            .then(|| header_str(headers, "x-forwarded-uri"))
            .flatten()
            .filter(|u| u.starts_with('/'));
        if uri.is_some_and(|u| self.is_service_path(u)) {
            return Ok(Checked::Open);
        }
        let sig = self.extract(peer, headers, now_ms);
        if let Some(band) = self.admit_note(headers, &sig, now_ms)? {
            return Ok(Checked::Note { band });
        }
        // The proxy asks a second time to fetch the body of its own 401: the first call already
        // recorded and counted this visit.
        let render = self.is_trusted(peer.addr.ip())
            && header_str(headers, "x-detomate-render") == Some("1");
        let quiet = render || self.no_record(peer, headers);
        let src = match self.config.record.check_src {
            CheckSrc::Mirror => Src::Mirror,
            CheckSrc::Guard => Src::Guard,
        };
        let visit = Visit {
            src,
            headers,
            quiet,
            site: None,
        };
        let cli = BTreeMap::new();
        let (scores, decision) = self.score(Stage::Passive, now_ms, &sig, &cli, true);
        self.count(&visit, Stage::Passive, &decision);
        let verdict = self.resolve(&visit, decision, &scores, &sig, true, now_ms)?;
        let eval = Eval {
            stage: Stage::Passive,
            now_ms,
            sig: &sig,
            cli: &cli,
            scores: &scores,
        };
        Ok(match verdict {
            Verdict::Probe => {
                // Only an enforcing check page is answered; a mirror's challenge never is.
                let track = (src == Src::Guard && !quiet).then_some(src);
                let reuse = if render {
                    self.render_link(&sig, now_ms)
                } else {
                    None
                };
                let probe = self.issue_probe(now_ms, scores.auto, track, reuse)?;
                self.loads.set_interstitial(&probe.load, now_ms);
                if !render {
                    self.link_render(&sig, &probe.load, now_ms);
                }
                self.record(&visit, &probe.load, &eval, Dec::Challenge, None);
                let load = probe.load.clone();
                let next = Next::new(NextKind::Probe(probe));
                Checked::Interstitial(self.interstitial(
                    &next,
                    &load,
                    uri.map_or("/", sanitize_return),
                ))
            }
            other => {
                self.record_verdict(&visit, None, &eval, &other, None);
                match other {
                    Verdict::Pass(trust) => Checked::Clean { scores, trust },
                    Verdict::Redirect(url) => Checked::Redirect(url),
                    Verdict::Probe | Verdict::Refuse => Checked::Refuse,
                }
            }
        })
    }

    /// The stamp a widget frame served to this request carries to its `start`.
    pub fn frame_stamp(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        now_ms: u64,
    ) -> Result<String, ApiError> {
        let sig = self.extract(peer, headers, now_ms);
        self.tokens
            .issue_stamp(now_ms, sig.ip.as_deref(), sig.asn)
            .map_err(token_err)
    }

    /// The `widget_frame` payload of a widget's `start`.
    fn check_frame(
        &self,
        stamp: Option<&str>,
        sig: &Signals,
        now_ms: u64,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        let opened = stamp.map(|s| {
            self.tokens
                .open_stamp(s, now_ms, sig.ip.as_deref(), sig.asn)
        });
        let state = match opened {
            None => "missing",
            Some(Err(_)) => "invalid",
            Some(Ok(s)) => {
                out.insert("age_ms".into(), json!(s.age_ms));
                if let Some(same) = s.same_ip {
                    out.insert("same_ip".into(), json!(same));
                }
                if let Some(same) = s.same_asn {
                    out.insert("same_asn".into(), json!(same));
                }
                "ok"
            }
        };
        out.insert("stamp".into(), json!(state));
        out
    }

    /// Widget entry: the passive stage, then a challenge. `site` is what a Turnstile-style widget
    /// said about itself; its flow ends in a response token. `stamp` is what its frame was served.
    pub fn start(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        site: Option<SiteVisit>,
        stamp: Option<&str>,
        now_ms: u64,
    ) -> Result<Next, ApiError> {
        self.flush_expired(now_ms);
        let sig = self.extract(peer, headers, now_ms);
        let site = site.map(Arc::new);
        let visit = Visit {
            src: Src::Widget,
            headers,
            quiet: self.no_record(peer, headers),
            site: site.as_deref().map(|s| s.sitekey.as_str()),
        };
        let frame = match &site {
            Some(_) => self.check_frame(stamp, &sig, now_ms),
            None => serde_json::Map::new(),
        };
        let cli = if frame.is_empty() {
            BTreeMap::new()
        } else {
            to_cli(BTreeMap::from([("widget_frame".to_owned(), frame.clone())]))
        };
        let (scores, decision) = self.score(Stage::Passive, now_ms, &sig, &cli, true);
        self.count(&visit, Stage::Passive, &decision);
        let verdict = self.resolve(&visit, decision, &scores, &sig, true, now_ms)?;
        let eval = Eval {
            stage: Stage::Passive,
            now_ms,
            sig: &sig,
            cli: &cli,
            scores: &scores,
        };
        match verdict {
            Verdict::Probe => {
                let track = (!visit.quiet).then_some(Src::Widget);
                let probe = self.issue_probe(now_ms, scores.auto, track, None)?;
                if let Some(site) = &site {
                    self.loads
                        .set_site(&probe.load, site.clone(), frame, now_ms);
                }
                self.record(&visit, &probe.load, &eval, Dec::Challenge, None);
                Ok(Next::new(NextKind::Probe(probe)))
            }
            other => {
                // A response token names its run, so the record must use the same one.
                let run = site.as_ref().map(|_| random_id());
                self.record_verdict(&visit, run.as_deref(), &eval, &other, None);
                let kind = match other {
                    Verdict::Pass(trust) => self.pass_kind(&scores, &sig, trust, now_ms)?.0,
                    Verdict::Redirect(url) => NextKind::Gate { url },
                    Verdict::Probe | Verdict::Refuse => NextKind::Refuse,
                };
                self.terminal(
                    kind,
                    site.as_deref().zip(run.as_deref()),
                    visit.quiet,
                    now_ms,
                )
            }
        }
    }

    /// A terminal reply. In a Turnstile-style flow, `flow` is the widget and its run, and the
    /// reply carries the response token that says what was decided.
    fn terminal(
        &self,
        kind: NextKind,
        flow: Option<(&SiteVisit, &str)>,
        quiet: bool,
        now_ms: u64,
    ) -> Result<Next, ApiError> {
        let mut next = Next::new(kind);
        if let Some((site, run)) = flow {
            let claims = ResponseClaims {
                sitekey: site.sitekey.clone(),
                host: site.host.clone(),
                action: site.action.clone(),
                cdata: site.cdata.clone(),
                run: run.to_owned(),
                iat_ms: now_ms,
                pass: matches!(next.kind, NextKind::Pass { .. }),
                quiet,
            };
            next.response = Some(self.tokens.issue_response(&claims).map_err(token_err)?);
        }
        Ok(next)
    }

    /// Give the hidden-URL hit of the answered load a moment to arrive (see
    /// `ServiceCfg::hidden_grace_ms`). Returns as soon as it is there, or the load is unknown.
    pub async fn wait_for_hidden(&self, body: &[u8]) {
        let grace = self.config.service.hidden_grace_ms;
        if grace == 0 {
            return;
        }
        let load = serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("load").and_then(|l| l.as_str().map(str::to_owned)));
        let Some(load) = load else { return };
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(grace) {
            match self.loads.get(&load, self.now_ms()) {
                Some(obs) if obs.hidden_script.is_none() => {}
                _ => return,
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    /// Redeem a solved challenge and decide. `arrival_ms` is when the request reached the
    /// server, before any wait for the hidden hit; `now_ms` is the decision time.
    pub fn answer(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        body: &[u8],
        now_ms: u64,
        arrival_ms: u64,
    ) -> Result<Answered, ApiError> {
        self.flush_expired(now_ms);
        let req: AnswerBody = parse_body(body)?;
        if req.nonces.len() > MAX_NONCES
            || req.nonces.iter().any(|&n| n >= MAX_NONCE)
            || req.chal.len() > MAX_TOKEN_LEN
        {
            return Err(ApiError::BadRequest);
        }
        let Some(mut obs) = self.loads.get(&req.load, now_ms) else {
            // A load that is gone while its challenge is still valid and bound to it was spent
            // by an earlier answer.
            let spent = self
                .tokens
                .open_challenge(&req.chal, now_ms)
                .is_ok_and(|ch| ch.stage == Stage::Probe && bound_to(&ch.ctx, &req.load));
            return Err(if spent {
                ApiError::Replayed
            } else {
                ApiError::UnknownLoad
            });
        };
        let quiet = self.no_record(peer, headers);
        if quiet {
            self.loads.clear_pending(&req.load, now_ms);
        }
        let ch = self
            .tokens
            .open_challenge(&req.chal, now_ms)
            .map_err(token_err)?;
        if ch.stage != Stage::Probe || !bound_to(&ch.ctx, &req.load) {
            return Err(ApiError::BadRequest);
        }
        let s0 = B64.decode(&req.s0).map_err(|_| ApiError::BadRequest)?;
        let signals_hash: [u8; 32] = Sha256::digest(&s0).into();
        // Payload problems are reported before the challenge is burnt.
        let mut payload = self.merge_payload(&s0, req.s1.unwrap_or_default())?;
        check_rtts(&payload)?;
        check_nav(&payload)?;
        let redeemed = self
            .tokens
            .redeem(&req.chal, signals_hash, &req.nonces, now_ms)
            .map_err(token_err)?;

        let elapsed = redeemed.elapsed_ms(now_ms);
        let mut sig = self.extract(peer, headers, now_ms);
        sig.caps.script = true;
        sig.fetches = std::mem::take(&mut obs.fetches);
        sig.hidden = obs.hidden_script;
        // Bracket the solve between the hidden hit (sent right before it starts) and the
        // answer: both cross the network once, so the RTT cancels. Without a hit, fall back
        // to the whole issue-to-answer time minus the RTT (includes page and script load).
        let hit = sig
            .hidden
            .map(|h| obs.created_ms.saturating_add(u64::from(h.dt_ms)))
            .filter(|hit| *hit <= arrival_ms);
        let (solve_ms, rtt_ms) = match hit {
            Some(hit) => (arrival_ms - hit, 0.0),
            // No hit, or it overtook the answer (arrived during the grace): fall back.
            None => (elapsed, f64::from(sig.tcp_rtt_us.unwrap_or(0)) / 1000.0),
        };
        // The bracket sizes the heavy puzzle. It is not what the visit is judged by: a stalled
        // hidden request collapses it, so the module gets the rate from issue to answer, which
        // can only read low.
        let bracket_hps = detomate_pow::hash_rate(&ch.work, &req.nonces, solve_ms as f64, rtt_ms);
        let hps = detomate_pow::hash_rate(
            &ch.work,
            &req.nonces,
            elapsed as f64,
            f64::from(sig.tcp_rtt_us.unwrap_or(0)) / 1000.0,
        );
        if let Some(hps) = hps {
            payload
                .entry("hash_rate_vs_device".into())
                .or_default()
                .insert("hps".into(), json!(hps));
        }
        // The work the solver actually did, derived from the nonces it found, not reported by it.
        if let Some(hashes) = ch.work.hashes(&req.nonces) {
            payload
                .entry("hash_rate_vs_device".into())
                .or_default()
                .insert("hashes".into(), json!(hashes));
        }
        payload.entry("latency_probe".into()).or_default().insert(
            "srv_rtts".into(),
            json!(
                obs.pings
                    .windows(2)
                    .map(|w| w[1].saturating_sub(w[0]))
                    .collect::<Vec<_>>()
            ),
        );
        payload
            .entry("clock_tz_consistency".into())
            .or_default()
            .insert("srv_dt_ms".into(), json!(elapsed));
        // Only the interstitial page carries the per-load sub-resource links, so only there can
        // the absence of fetches mean anything. The widget has none: it would read as "no
        // sub-resources fetched" on every visitor slow enough to pass the module's 3 s floor.
        if obs.interstitial {
            payload
                .entry("resource_fetch_coherence".into())
                .or_default()
                .insert(
                    "html_age_ms".into(),
                    json!(now_ms.saturating_sub(obs.created_ms)),
                );
        }

        payload::apply_profile(&mut payload, obs.profile.as_ref());
        if !obs.frame.is_empty() {
            payload.insert("widget_frame".into(), std::mem::take(&mut obs.frame));
        }
        // A client that has to pay more needs what the heavy answer will be scored on.
        let kept = self.config.heavy.enabled.then(|| payload.clone());
        let cli = to_cli(payload);
        let visit = Visit {
            src: answer_src(&obs),
            headers,
            quiet,
            site: obs.site.as_deref().map(|s| s.sitekey.as_str()),
        };
        let (scores, decision) = self.score(Stage::Probe, now_ms, &sig, &cli, true);
        self.count(&visit, Stage::Probe, &decision);
        let eval = Eval {
            stage: Stage::Probe,
            now_ms,
            sig: &sig,
            cli: &cli,
            scores: &scores,
        };
        let paid = Some(paid_price(&ch.work, solve_ms));
        if let (Decision::Heavy, Some(payload)) = (decision, kept) {
            let info = self.issue_heavy(
                &req.load,
                sig.clone(),
                payload,
                (bracket_hps.unwrap_or(0.0), scores.proxy),
                obs.pending.as_ref().map(|p| p.src).filter(|_| !quiet),
                now_ms,
            )?;
            self.record(&visit, &req.load, &eval, Dec::Challenge, paid);
            return Ok(Answered {
                next: Next::new(NextKind::Heavy(info)),
                cookie_note: None,
            });
        }
        self.loads.remove(&req.load);
        let verdict = self.resolve(&visit, decision, &scores, &sig, true, now_ms)?;
        self.record_verdict(&visit, Some(&req.load), &eval, &verdict, paid);
        let (kind, note) = match verdict {
            Verdict::Pass(trust) => {
                let (kind, note) = self.pass_kind(&scores, &sig, trust, now_ms)?;
                (kind, Some(note))
            }
            Verdict::Redirect(url) => (NextKind::Gate { url }, None),
            Verdict::Probe | Verdict::Refuse => (NextKind::Refuse, None),
        };
        let flow = obs.site.as_deref().map(|s| (s, req.load.as_str()));
        Ok(Answered {
            next: self.terminal(kind, flow, quiet, now_ms)?,
            cookie_note: note.filter(|_| req.mode == AnswerMode::Interstitial),
        })
    }

    /// The cheap part of [`Flow::heavy`]: the body, the load and the challenge. The HTTP layer
    /// runs it first, so junk does not take a verification slot.
    pub fn check_heavy(&self, body: &[u8], now_ms: u64) -> Result<(), ApiError> {
        self.open_heavy(body, now_ms).map(drop)
    }

    fn open_heavy(&self, body: &[u8], now_ms: u64) -> Result<(HeavyBody, LoadObs), ApiError> {
        let req: HeavyBody = parse_body(body)?;
        if req.nonces.len() > MAX_HEAVY_NONCES
            || req.nonces.iter().any(|&n| n >= MAX_NONCE)
            || req.chal.len() > MAX_TOKEN_LEN
            || req
                .up_ms
                .is_some_and(|ms| !ms.is_finite() || !(0.0..=MAX_CLIENT_MS).contains(&ms))
        {
            return Err(ApiError::BadRequest);
        }
        let obs = self
            .loads
            .get(&req.load, now_ms)
            .filter(|obs| obs.heavy.is_some())
            .ok_or_else(|| {
                // A gone load whose heavy challenge is still valid and bound to it was spent by an
                // earlier answer.
                let spent = self
                    .tokens
                    .open_challenge(&req.chal, now_ms)
                    .is_ok_and(|ch| ch.stage == Stage::Heavy && bound_to(&ch.ctx, &req.load));
                if spent {
                    ApiError::Replayed
                } else {
                    ApiError::UnknownLoad
                }
            })?;
        let ch = self
            .tokens
            .open_challenge(&req.chal, now_ms)
            .map_err(token_err)?;
        if ch.stage != Stage::Heavy || !bound_to(&ch.ctx, &req.load) {
            return Err(ApiError::BadRequest);
        }
        Ok((req, obs))
    }

    /// Redeem a solved heavy challenge, score the heavy-stage evidence and decide for good.
    /// Verifying the puzzle is the expensive part: the HTTP layer runs this on a blocking thread
    /// behind [`Flow::heavy_permits`].
    pub fn heavy(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        body: &[u8],
        now_ms: u64,
    ) -> Result<Answered, ApiError> {
        self.flush_expired(now_ms);
        let (req, obs) = self.open_heavy(body, now_ms)?;
        let src = answer_src(&obs);
        let Some(attach) = obs.heavy else {
            return Err(ApiError::UnknownLoad);
        };
        let site = obs.site;
        let quiet = self.no_record(peer, headers);
        if quiet {
            self.loads.clear_pending(&req.load, now_ms);
        }
        let redeemed = match self.tokens.redeem(&req.chal, [0; 32], &req.nonces, now_ms) {
            Ok(r) => r,
            Err(e @ TokenError::Pow(_)) => {
                // A wrong answer burns nothing, but a load only gets so many.
                self.loads
                    .heavy_wrong(&req.load, self.config.heavy.max_wrong_answers, now_ms);
                return Err(token_err(e));
            }
            Err(e) => return Err(token_err(e)),
        };

        let sig = attach.sig.clone();
        let mut payload: ModulePayloads =
            serde_json::from_slice(&attach.payload).map_err(|_| ApiError::Internal)?;
        let rtt_ms = f64::from(sig.tcp_rtt_us.unwrap_or(0)) / 1000.0;
        let elapsed = redeemed.elapsed_ms(now_ms);
        if let Some(r) =
            detomate_pow::hash_rate(&redeemed.work, &req.nonces, elapsed as f64, rtt_ms)
        {
            payload
                .entry("heavy_rate_vs_device".into())
                .or_default()
                .insert("heavy_hps".into(), json!(r));
        }

        let mut up = serde_json::Map::new();
        if let Some(u) = &attach.up {
            up.insert("bytes".into(), json!(u.bytes));
            up.insert("ms".into(), json!(u.ms));
            up.insert("chunks".into(), json!(u.chunks));
            let rtt = payload
                .get("latency_probe")
                .and_then(|lp| lp.get("srv_rtts"))
                .and_then(|v| v.as_array())
                .and_then(|a| a.iter().filter_map(|v| v.as_u64()).min());
            if let Some((adj, detail)) = chunk_spacing(&u.list, attach.issued_ms, rtt) {
                up.insert("ms_adj".into(), json!((adj * 10.0).round() / 10.0));
                if let Some(r) = rtt {
                    up.insert("rtt_ms".into(), json!(r));
                }
                up.insert("detail".into(), json!(detail));
            }
        }
        if let Some(ms) = req.up_ms {
            up.insert("cli_ms".into(), json!(ms));
        }
        if attach.up_asked > 0 {
            let u = attach.up.as_ref();
            let spent = u
                .and_then(|u| u.list.last())
                .map_or(0, |&(_, _, end)| end.saturating_sub(attach.issued_ms));
            up.insert("up_asked".into(), json!(attach.up_asked));
            up.insert("up_spent_ms".into(), json!(spent));
            up.insert("up_budget_ms".into(), json!(attach.up_budget_ms));
            up.insert("up_elsewhere".into(), json!(u.is_some_and(|u| u.elsewhere)));
        }
        if !up.is_empty() {
            payload.insert("upload_vs_network".into(), up);
        }

        let cli = to_cli(payload);
        let visit = Visit {
            src,
            headers,
            quiet,
            site: site.as_deref().map(|s| s.sitekey.as_str()),
        };
        let (scores, decision) = self.score(Stage::Heavy, now_ms, &sig, &cli, true);
        self.count(&visit, Stage::Heavy, &decision);
        self.loads.remove(&req.load);
        let verdict = self.resolve(&visit, decision, &scores, &sig, true, now_ms)?;
        let eval = Eval {
            stage: Stage::Heavy,
            now_ms,
            sig: &sig,
            cli: &cli,
            scores: &scores,
        };
        let compute_ms = (elapsed as f64 - rtt_ms).max(0.0).round() as u64;
        self.record_verdict(
            &visit,
            Some(&req.load),
            &eval,
            &verdict,
            Some(paid_price(&redeemed.work, compute_ms)),
        );
        let (kind, note) = match verdict {
            Verdict::Pass(trust) => {
                let (kind, note) = self.pass_kind(&scores, &sig, trust, now_ms)?;
                (kind, Some(note))
            }
            Verdict::Redirect(url) => (NextKind::Gate { url }, None),
            Verdict::Probe | Verdict::Refuse => (NextKind::Refuse, None),
        };
        let flow = site.as_deref().map(|s| (s, req.load.as_str()));
        Ok(Answered {
            next: self.terminal(kind, flow, quiet, now_ms)?,
            cookie_note: note.filter(|_| req.mode == AnswerMode::Interstitial),
        })
    }

    /// What the next upload chunk for `load` may be: its size limit (the chunk maximum or the
    /// bytes still allowed). `unknown_load` unless the load carries a heavy attachment and
    /// uploads are on, `replayed` once the chunk count is spent.
    pub fn upload_limit(&self, load: &str, now_ms: u64) -> Result<usize, ApiError> {
        let attach = self.loads.get(load, now_ms).and_then(|o| o.heavy);
        match attach {
            Some(h) if h.up_asked > 0 => {
                let total = h.up_asked as usize;
                let (chunks, got) = h.up.as_ref().map_or((0, 0), |u| (u.chunks, u.bytes));
                if chunks >= LoadStore::UP_CHUNKS_MAX {
                    Err(ApiError::Replayed)
                } else {
                    let left = total.saturating_sub(got as usize);
                    Ok(left.min(UP_CHUNK_MAX))
                }
            }
            _ => Err(ApiError::UnknownLoad),
        }
    }

    /// The network number this request comes from, when the address data knows it.
    pub fn asn_of(&self, peer: PeerInfo, headers: &HeaderMap, now_ms: u64) -> Option<u32> {
        self.extract(peer, headers, now_ms).asn
    }

    /// Add one upload chunk of `load` (`bytes` received between `start_ms` and `end_ms`, from
    /// network `asn`).
    pub fn record_upload(
        &self,
        load: &str,
        bytes: u64,
        start_ms: u64,
        end_ms: u64,
        asn: Option<u32>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        self.loads
            .record_upload(load, bytes, start_ms, end_ms, asn, now_ms)
            .map_err(|e| match e {
                UploadRefused::Unknown => ApiError::UnknownLoad,
                UploadRefused::Replayed => ApiError::Replayed,
            })
    }

    /// No-script continuation of an interstitial.
    pub fn cont(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        load: &str,
        ret: &str,
        now_ms: u64,
    ) -> Result<Continued, ApiError> {
        self.flush_expired(now_ms);
        let Some(obs) = self.loads.get(load, now_ms) else {
            return Ok(Continued::Expired);
        };
        let mut sig = self.extract(peer, headers, now_ms);
        sig.caps.script = false;
        sig.fetches = obs.fetches;
        sig.hidden = obs.hidden_image;
        let cli = to_cli(BTreeMap::from([(
            "resource_fetch_coherence".to_owned(),
            serde_json::Map::from_iter([(
                "html_age_ms".to_owned(),
                json!(now_ms.saturating_sub(obs.created_ms)),
            )]),
        )]));
        let visit = Visit {
            src: Src::Interstitial,
            headers,
            quiet: self.no_record(peer, headers),
            site: obs.site.as_deref().map(|s| s.sitekey.as_str()),
        };
        let (scores, mut decision) = self.score(Stage::Probe, now_ms, &sig, &cli, false);
        // The visit is scored and recorded as usual, but it never gets a pass.
        let refuse_all = self.config.guard.noscript == NoScript::Refuse;
        if refuse_all {
            decision = Decision::Block;
        }
        self.count(&visit, Stage::Probe, &decision);
        self.loads.remove(load);
        let eval = Eval {
            stage: Stage::Probe,
            now_ms,
            sig: &sig,
            cli: &cli,
            scores: &scores,
        };
        if refuse_all {
            self.record(&visit, load, &eval, Dec::Refuse, None);
            return Ok(Continued::NoScript);
        }
        let verdict = self.resolve(&visit, decision, &scores, &sig, false, now_ms)?;
        self.record_verdict(&visit, Some(load), &eval, &verdict, None);
        Ok(match verdict {
            Verdict::Pass(_) => {
                let (note, _) =
                    self.issue_note(&scores, &sig, self.config.service.pass_ttl_secs, now_ms)?;
                Continued::Go {
                    to: sanitize_return(ret).to_owned(),
                    note: Some(note),
                }
            }
            Verdict::Redirect(url) => Continued::Go {
                to: url,
                note: None,
            },
            Verdict::Probe | Verdict::Refuse => Continued::Refuse,
        })
    }

    /// `P/api/verify` body for a request body.
    pub fn verify(&self, body: &[u8], now_ms: u64) -> Result<serde_json::Value, ApiError> {
        #[derive(Deserialize)]
        struct Body {
            pass: String,
        }
        let b: Body = parse_body(body)?;
        let now = now_ms / 1000;
        if let Ok(p) = self.tokens.verify_pass(&b.pass, now) {
            return Ok(json!({"v": 1, "ok": true, "band": p.band, "exp": p.exp}));
        }
        Ok(match self.tokens.verify_gate(&b.pass, now) {
            Ok(p) => json!({"v": 1, "ok": false, "gate": true, "band": p.band, "exp": p.exp}),
            Err(_) => json!({"v": 1, "ok": false}),
        })
    }

    /// Whether the request carries a pass cookie that verifies (`GET P/api/pass`): the check page
    /// asks this to learn whether the browser kept it. No use is spent and nothing is recorded.
    pub fn has_pass(&self, headers: &HeaderMap, now_ms: u64) -> bool {
        pass_cookies(headers).any(|n| self.tokens.verify_pass(n, now_ms / 1000).is_ok())
    }

    fn extract(&self, peer: PeerInfo, headers: &HeaderMap, now_ms: u64) -> Signals {
        let meta = RequestMeta {
            peer: peer.addr,
            headers,
            tcp_rtt_us: peer.rtt_us,
            now_ms,
        };
        let ex = signals::extract(&self.edge, &meta, &*self.asn);
        for w in &ex.warnings {
            tracing::warn!("{w}");
        }
        ex.signals
    }

    /// Run the engine and the funnel. No side effects: the caller counts and records.
    fn score(
        &self,
        stage: Stage,
        now_ms: u64,
        sig: &Signals,
        cli: &BTreeMap<String, Value>,
        script_capable: bool,
    ) -> (Scores, Decision) {
        let out = self.engine.evaluate(stage, now_ms, sig, cli);
        let decision =
            self.funnel
                .decide(stage, &out.scores, out.strong, script_capable, &self.gates);
        (out.scores, decision)
    }

    /// The proxy says this visit must be evaluated but not written down: the visitor opted out
    /// (cookie, Global Privacy Control or Do Not Track) and still asked for a page that enforces.
    /// Believed only from a trusted peer, like every other header the proxy sets; a client cannot
    /// send it (the proxy overwrites it on every request).
    fn no_record(&self, peer: PeerInfo, headers: &HeaderMap) -> bool {
        self.is_trusted(peer.addr.ip()) && header_str(headers, "x-detomate-no-record") == Some("1")
    }

    /// Count an exit in the stage mix, unless this visit was already counted.
    fn count(&self, visit: &Visit, stage: Stage, decision: &Decision) {
        if !visit.quiet
            && let Some(exit) = Exit::of(stage, decision)
        {
            self.mix.record(exit);
        }
    }

    /// Write one record line for `run`, unless recording is off or this visit was already written.
    fn record(&self, visit: &Visit, run: &str, e: &Eval, dec: Dec, price: Option<Price>) {
        let Some(r) = self.recorder.as_ref().filter(|_| !visit.quiet) else {
            return;
        };
        r.write(&Line {
            ts: e.now_ms,
            stage: e.stage,
            run,
            src: visit.src,
            rel: &self.rel,
            site: visit.site,
            dec,
            price,
            sig: e.sig,
            cli: &payload::trim_cli(e.cli),
            scores: e.scores,
            label: &self.label_rec(visit.headers),
        });
    }

    /// [`Flow::record`] for what a resolved verdict means. A visit without a load gets a fresh run id.
    fn record_verdict(
        &self,
        visit: &Visit,
        run: Option<&str>,
        e: &Eval,
        verdict: &Verdict,
        price: Option<Price>,
    ) {
        if self.recorder.is_none() || visit.quiet {
            return;
        }
        let dec = match verdict {
            Verdict::Pass(_) if e.stage == Stage::Passive => Dec::Allow,
            Verdict::Pass(_) => Dec::Pass,
            Verdict::Probe | Verdict::Redirect(_) => Dec::Challenge,
            Verdict::Refuse => Dec::Refuse,
        };
        match run {
            Some(run) => self.record(visit, run, e, dec, price),
            None => self.record(visit, &random_id(), e, dec, price),
        }
    }

    /// Write the `expired` lines of challenges that were never answered.
    fn flush_expired(&self, now_ms: u64) {
        let Some(r) = &self.recorder else { return };
        for e in self.loads.take_expired(now_ms) {
            r.write_expired(&ExpiredLine {
                ts: e.ts,
                stage: "expired",
                run: &e.pending.run,
                src: e.pending.src,
                rel: &self.rel,
                site: e.site.as_deref().map(|s| s.sitekey.as_str()),
                price: e.pending.price,
                reached: e.pending.reached,
                why: e.why.as_str(),
            });
        }
    }

    /// Whether the record is on.
    pub fn recording(&self) -> bool {
        self.recorder.is_some()
    }

    /// Whether the record has stopped taking lines for today (`record.max_bytes_per_day`).
    pub fn record_capped(&self, now_ms: u64) -> bool {
        self.recorder.as_ref().is_some_and(|r| r.capped(now_ms))
    }

    /// The client behind a challenge page, as a lookup key for the render call.
    fn visit_key(sig: &Signals) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(sig.ip.as_deref().unwrap_or("").as_bytes());
        h.update([0]);
        h.update(sig.ua.as_deref().unwrap_or("").as_bytes());
        h.finalize().into()
    }

    /// Remember the challenge page just handed to this client, for its render call.
    fn link_render(&self, sig: &Signals, load: &str, now_ms: u64) {
        let mut q = self
            .render_links
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while q
            .front()
            .is_some_and(|(_, _, t)| now_ms.saturating_sub(*t) > RENDER_LINK_MS)
            || q.len() >= RENDER_LINKS_MAX
        {
            q.pop_front();
        }
        q.push_back((Self::visit_key(sig), load.to_owned(), now_ms));
    }

    /// The load of the oldest challenge page this client was just handed that still waits for its
    /// render call and is alive. Each is handed out once, so two tabs do not share a load.
    fn render_link(&self, sig: &Signals, now_ms: u64) -> Option<String> {
        let key = Self::visit_key(sig);
        let mut q = self
            .render_links
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            let i = q
                .iter()
                .position(|(k, _, t)| *k == key && now_ms.saturating_sub(*t) <= RENDER_LINK_MS)?;
            let (_, load, _) = q.remove(i)?;
            if self.loads.get(&load, now_ms).is_some() {
                return Some(load);
            }
        }
    }

    /// Turn a funnel decision into something to act on. A `Heavy` decision that reaches this
    /// point has no heavy stage to run (disabled, or already past it): it goes to the cheapest
    /// gate, unless the evidence may not refuse ([`Funnel::may_refuse`]), in which case the
    /// client is let in with low trust.
    fn resolve(
        &self,
        visit: &Visit,
        decision: Decision,
        scores: &Scores,
        sig: &Signals,
        script_capable: bool,
        now_ms: u64,
    ) -> Result<Verdict, ApiError> {
        let index = match decision {
            Decision::Pass { trust } => return Ok(Verdict::Pass(trust)),
            Decision::Probe => return Ok(Verdict::Probe),
            Decision::Block => return Ok(Verdict::Refuse),
            Decision::Gate(i) => i,
            Decision::Heavy if !self.funnel.may_refuse(scores, script_capable) => {
                if !visit.quiet {
                    self.mix.record(Exit::PassedProbe);
                }
                return Ok(Verdict::Pass(Trust::Low));
            }
            Decision::Heavy => {
                tracing::info!("no heavy stage to run; using the cheapest gate");
                if !visit.quiet {
                    self.mix.record(Exit::Gated);
                }
                (0..)
                    .map_while(|i| self.gates.get(i).map(|g| (g.cost(), i)))
                    .min()
                    .map_or(0, |(_, i)| i)
            }
        };
        let Some(gate) = self.gates.get(index) else {
            return Ok(Verdict::Refuse);
        };
        let token = self
            .tokens
            .issue_gate(
                self.score_band(scores),
                self.hw_hash(sig)?,
                self.tokens.asn_hash(sig.asn).map_err(token_err)?,
                GATE_TOKEN_TTL_SECS,
                now_ms / 1000,
            )
            .map_err(token_err)?;
        let req = GateRequest {
            scores: scores.clone(),
            token,
        };
        Ok(match gate.handle(&req) {
            GateAction::Allow => Verdict::Pass(if script_capable {
                Trust::Full
            } else {
                Trust::Low
            }),
            GateAction::Redirect(url) => Verdict::Redirect(append_token(&url, &req.token)),
            GateAction::Refuse => Verdict::Refuse,
        })
    }

    /// A load and a challenge bound to it. `track` is the `src` to remember the challenge under, so
    /// that an unanswered one is written as `expired`; `reuse` hands a second challenge to a load
    /// that already exists (the render call of a challenge page).
    fn issue_probe(
        &self,
        now_ms: u64,
        auto: f32,
        track: Option<Src>,
        reuse: Option<String>,
    ) -> Result<ProbeInfo, ApiError> {
        let fresh = reuse.is_none();
        let load = reuse.unwrap_or_else(|| self.loads.create(now_ms));
        let (bits, count) = (
            detomate_pow::difficulty(f64::from(auto), self.range),
            self.config.stage2.count,
        );
        let ctx: [u8; 32] = Sha256::digest(load.as_bytes()).into();
        let issued = self
            .tokens
            .issue_challenge(Stage::Probe, bits, count, Some(&ctx), now_ms)
            .and_then(|chal| Ok((self.tokens.open_challenge(&chal, now_ms)?, chal)));
        let (open, chal) = match issued {
            Ok(x) => x,
            Err(e) => {
                if fresh {
                    self.loads.remove(&load);
                }
                return Err(token_err(e));
            }
        };
        // A second challenge of a load asks the same as the first.
        let profile = if fresh {
            let profile = Profile::random();
            self.loads.set_profile(&load, profile.clone(), now_ms);
            Some(profile)
        } else {
            self.loads.get(&load, now_ms).and_then(|o| o.profile)
        };
        if let (true, Some(src), true) = (fresh, track, self.recorder.is_some()) {
            self.loads.set_pending(
                &load,
                Pending {
                    run: load.clone(),
                    src,
                    price: Price {
                        bits,
                        mem_kib: 0,
                        count,
                        ms: None,
                    },
                    reached: Stage::Probe,
                },
                now_ms,
            );
        }
        let p = self.prefix();
        Ok(ProbeInfo {
            prefix: B64.encode(open.work.prefix()),
            bits,
            count,
            ttl_s: CHALLENGE_TTL_SECS,
            h: format!("{p}/h/{load}"),
            hi: format!("{p}/hi/{load}"),
            ping: format!("{p}/ping/{load}"),
            api: format!("{p}/api/answer"),
            load,
            chal,
            p: profile,
        })
    }

    /// A heavy challenge bound to `load`, which stays in the store with what its answer needs.
    /// `track` is the `src` the load's probe challenge was remembered under, if it was.
    fn issue_heavy(
        &self,
        load: &str,
        mut sig: Signals,
        payload: ModulePayloads,
        (probe_hps, proxy): (f64, f32),
        track: Option<Src>,
        now_ms: u64,
    ) -> Result<HeavyInfo, ApiError> {
        let h = &self.config.heavy;
        let base = detomate_pow::heavy_difficulty(
            sizing_hps(h, sig.ua.as_deref(), probe_hps),
            h.target_ms,
            h.mem_log2,
            h.count,
            HeavyRange {
                min_bits: h.min_bits,
                max_bits: h.max_bits,
            },
        );
        let bits = base
            .saturating_add(proxy_extra_bits(h, proxy))
            .min(h.max_bits);
        let ctx: [u8; 32] = Sha256::digest(load.as_bytes()).into();
        let issued = self
            .tokens
            .issue_heavy_challenge(bits, h.count, h.mem_log2, Some(&ctx), now_ms)
            .and_then(|chal| Ok((self.tokens.open_challenge(&chal, now_ms)?, chal)));
        let (open, chal) = match issued {
            Ok(x) => x,
            Err(e) => {
                self.loads.remove(load);
                return Err(token_err(e));
            }
        };
        // The address is not needed to score the heavy answer; do not keep it.
        sig.ip = None;
        let mut up_asked = h.upload_bytes;
        let mut up_budget_ms = up_budget_ms(h.upload_budget_ms, &payload);
        if up_asked > 0
            && h.upload_proxied_bytes > up_asked
            && proxy_nats(proxy) >= UPLOAD_PROXIED_NATS
        {
            up_asked = h.upload_proxied_bytes;
            up_budget_ms = up_budget_ms.max(UP_BUDGET_MAX_MS as u32);
        }
        // Kept as bytes: a parsed tree of small values takes many times the capped size.
        let attach = HeavyAttach {
            sig,
            payload: serde_json::to_vec(&payload).map_err(|_| ApiError::Internal)?,
            issued_ms: now_ms,
            up: None,
            up_asked,
            up_budget_ms,
            wrong: 0,
        };
        if !self.loads.attach_heavy(load, attach, now_ms) {
            return Err(ApiError::UnknownLoad);
        }
        if let (Some(src), true) = (track, self.recorder.is_some()) {
            self.loads.set_pending(
                load,
                Pending {
                    run: load.to_owned(),
                    src,
                    price: Price {
                        bits,
                        mem_kib: heavy_mem_kib(h.mem_log2),
                        count: h.count,
                        ms: None,
                    },
                    reached: Stage::Heavy,
                },
                now_ms,
            );
        }
        Ok(HeavyInfo {
            load: load.to_owned(),
            chal,
            prefix: B64.encode(open.work.prefix()),
            bits,
            count: h.count,
            mem: h.mem_log2,
            ttl_s: CHALLENGE_TTL_SECS,
            api: format!("{}/api/heavy", self.prefix()),
            up: (up_asked > 0).then(|| UpInfo {
                api: format!("{}/api/up/{load}", self.prefix()),
                bytes: up_asked,
                budget_ms: up_budget_ms,
            }),
        })
    }

    /// The `pass` response for a client that was let in, with its note.
    fn pass_kind(
        &self,
        scores: &Scores,
        sig: &Signals,
        trust: Trust,
        now_ms: u64,
    ) -> Result<(NextKind, String), ApiError> {
        let (note, exp) =
            self.issue_note(scores, sig, self.config.service.pass_ttl_secs, now_ms)?;
        let trust = match trust {
            Trust::Full => "full",
            Trust::Low => "low",
        };
        Ok((
            NextKind::Pass {
                pass: note.clone(),
                exp,
                trust,
            },
            note,
        ))
    }

    /// A pass note and its expiry (unix seconds), bound to the client's device class and network.
    fn issue_note(
        &self,
        scores: &Scores,
        sig: &Signals,
        ttl_secs: u64,
        now_ms: u64,
    ) -> Result<(String, u64), ApiError> {
        let now = now_ms / 1000;
        let note = self
            .tokens
            .issue_pass(
                self.score_band(scores),
                self.hw_hash(sig)?,
                self.tokens.asn_hash(sig.asn).map_err(token_err)?,
                ttl_secs,
                now,
            )
            .map_err(token_err)?;
        Ok((note, now + ttl_secs))
    }

    fn score_band(&self, scores: &Scores) -> u8 {
        let cfg = self.engine.config();
        band(scores.auto, cfg.low(), cfg.high())
    }

    /// The keyed hash of the client's claimed device class, the hardware half of a note's binding.
    fn hw_hash(&self, sig: &Signals) -> Result<[u8; 16], ApiError> {
        let features = match sig.ua.as_deref().map(ua::parse) {
            Some(u) => format!("v1|{:?}|{:?}", u.device, u.os).to_ascii_lowercase(),
            None => "v1|unknown|other".to_owned(),
        };
        self.tokens
            .hw_class_hash(features.as_bytes())
            .map_err(token_err)
    }

    /// The band of the first pass cookie that verifies, was issued to this device class and
    /// network, and still has uses left; counts the use. A spent note does not hide a later one.
    fn admit_note(
        &self,
        headers: &HeaderMap,
        sig: &Signals,
        now_ms: u64,
    ) -> Result<Option<u8>, ApiError> {
        let mut notes = pass_cookies(headers).peekable();
        if notes.peek().is_none() {
            return Ok(None);
        }
        let now = now_ms / 1000;
        let hw = self.hw_hash(sig)?;
        let asn = self.tokens.asn_hash(sig.asn).map_err(token_err)?;
        for note in notes {
            let Ok(p) = self.tokens.verify_pass(note, now) else {
                continue;
            };
            if p.hw != hw || p.asn != asn {
                continue;
            }
            let left = self
                .tokens
                .spend_pass(note, &p, self.config.service.pass_max_uses, now)
                .map_err(token_err)?;
            if left {
                return Ok(Some(p.band));
            }
        }
        Ok(None)
    }

    /// Validate `s0` and `s1` and merge them per module. Only modules the engine has are kept, and
    /// of each only the keys a client may report (`payload::client_keys`); a module whose kept
    /// payload is over [`payload::MAX_MODULE_BYTES`] is dropped whole.
    fn merge_payload(
        &self,
        s0: &[u8],
        s1: serde_json::Map<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Map<String, serde_json::Value>>, ApiError> {
        let Ok(serde_json::Value::Object(s0)) = serde_json::from_slice(s0) else {
            return Err(ApiError::BadRequest);
        };
        if has_reserved(&s0) || has_reserved(&s1) {
            return Err(ApiError::BadRequest);
        }
        let mut out: BTreeMap<String, serde_json::Map<String, serde_json::Value>> = BTreeMap::new();
        for (name, v) in s0.into_iter().chain(s1) {
            let Some(keys) = payload::client_keys(&name) else {
                continue;
            };
            if !self.engine.decls().any(|d| d.n == name) {
                continue;
            }
            let serde_json::Value::Object(m) = v else {
                return Err(ApiError::BadRequest);
            };
            let slot = out.entry(name).or_default();
            for (k, x) in m {
                if !keys.contains(&k.as_str()) {
                    continue;
                }
                if slot.insert(k, x).is_some() {
                    return Err(ApiError::BadRequest);
                }
            }
        }
        out.retain(|_, m| {
            !m.is_empty()
                && serde_json::to_vec(m).is_ok_and(|b| b.len() <= payload::MAX_MODULE_BYTES)
        });
        Ok(out)
    }

    /// What the label header of a request says (record mode only). A label is trusted only with a
    /// valid MAC; the configured unsigned prefixes (`test-`) are kept as written, unverified.
    fn label_rec(&self, headers: &HeaderMap) -> LabelRec {
        let Some(v) = header_str(headers, "x-detomate-label") else {
            return LabelRec::default();
        };
        if v.len() <= MAX_LABEL_LEN {
            if let Some((label, run)) = self.verify_label(v) {
                return LabelRec {
                    label: Some(label),
                    label_ok: Some(true),
                    label_run: Some(run),
                    label_bad: None,
                };
            }
            if self
                .config
                .record
                .unsigned_label_prefixes
                .iter()
                .any(|p| v.starts_with(p.as_str()))
            {
                return LabelRec {
                    label: Some(v.to_owned()),
                    label_ok: Some(false),
                    ..LabelRec::default()
                };
            }
        }
        LabelRec {
            label_ok: Some(false),
            label_bad: Some(true),
            ..LabelRec::default()
        }
    }

    /// `(<kind>-<device>, <run>)` of a label `<kind>-<device>.<run>.<mac>` with a valid MAC.
    fn verify_label(&self, value: &str) -> Option<(String, String)> {
        let mut parts = value.split('.');
        let (label, run, mac) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let (kind, device) = label.split_once('-')?;
        if !LABEL_KINDS.contains(&kind)
            || !LABEL_DEVICES.contains(&device)
            || run.len() != 12
            || !run
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return None;
        }
        let mac = from_hex8(mac)?;
        let signed = format!("{label}.{run}");
        self.tokens
            .label_mac_ok(signed.as_bytes(), &mac)
            .ok()?
            .then(|| (label.to_owned(), run.to_owned()))
    }

    /// Issue a signed label for `POST P/api/label`; the value of the `Set-Cookie` header.
    /// A valid existing `calibrate` label of the request upgrades to `human` keeping its run;
    /// anything else starts a new run. At most [`LABEL_ISSUES_PER_HOUR`] per client address.
    pub fn issue_label(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        body: &[u8],
        now_ms: u64,
    ) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct Body {
            kind: String,
            device: String,
            #[serde(default)]
            v: Option<u8>,
        }
        let b: Body = serde_json::from_slice(body).map_err(|_| ApiError::BadRequest)?;
        match b.v {
            None | Some(1) => {}
            Some(v) if v > 1 => return Err(ApiError::Unsupported),
            Some(_) => return Err(ApiError::BadRequest),
        }
        if !LABEL_KINDS.contains(&b.kind.as_str()) || !LABEL_DEVICES.contains(&b.device.as_str()) {
            return Err(ApiError::BadRequest);
        }
        let client = self
            .extract(peer, headers, now_ms)
            .ip
            .unwrap_or_else(|| peer.addr.ip().to_string());
        if !self.label_allowed(&client, now_ms) {
            return Err(ApiError::RateLimited);
        }
        // Behind a proxy that does not forward cookies the label arrives in its header.
        let run = label_cookies(headers)
            .chain(header_str(headers, "x-detomate-label"))
            .find_map(|c| self.verify_label(c))
            .filter(|(label, _)| label.starts_with("calibrate-") && b.kind == "human")
            .map(|(_, run)| run);
        let run = match run {
            Some(r) => r,
            None => new_run_id()?,
        };
        let signed = format!("{}-{}.{run}", b.kind, b.device);
        let mac = self
            .tokens
            .label_mac(signed.as_bytes())
            .map_err(token_err)?;
        let secure = if self.config.service.cookie_secure {
            "; Secure"
        } else {
            ""
        };
        Ok(format!(
            "{LABEL_COOKIE}={signed}.{}; Path=/; Max-Age={LABEL_TTL_SECS}{secure}; SameSite=Lax",
            to_hex(&mac)
        ))
    }

    /// Keep a visitor's physics-page dump in the record (`POST P/api/physics`). The body is a JSON
    /// object `{"v":1,"data":{..}}`; `data` must be an object. At most [`LABEL_ISSUES_PER_HOUR`]
    /// per client address (the label limiter, shared).
    pub fn record_physics(
        &self,
        peer: PeerInfo,
        headers: &HeaderMap,
        body: &[u8],
        now_ms: u64,
    ) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Body {
            #[serde(default)]
            v: Option<u8>,
            data: serde_json::Value,
        }
        let b: Body = serde_json::from_slice(body).map_err(|_| ApiError::BadRequest)?;
        match b.v {
            None | Some(1) => {}
            Some(v) if v > 1 => return Err(ApiError::Unsupported),
            Some(_) => return Err(ApiError::BadRequest),
        }
        if !b.data.is_object() {
            return Err(ApiError::BadRequest);
        }
        let sig = self.extract(peer, headers, now_ms);
        let client = sig.ip.clone().unwrap_or_else(|| peer.addr.ip().to_string());
        if !self.label_allowed(&client, now_ms) {
            return Err(ApiError::RateLimited);
        }
        if let Some(r) = self
            .recorder
            .as_ref()
            .filter(|_| !self.no_record(peer, headers))
        {
            r.write_physics(&PhysicsLine {
                ts: now_ms,
                stage: "physics",
                rel: &self.rel,
                sig: &sig,
                data: &b.data,
                label: &self.label_rec(headers),
            });
        }
        Ok(())
    }

    /// Count one label issue for `client`; `false` when it already had its share this hour.
    fn label_allowed(&self, client: &str, now_ms: u64) -> bool {
        // An IPv6 host usually holds a whole /64, so that is the client.
        let key: [u8; 32] = match client.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
            Ok(IpAddr::V6(v6)) => Sha256::digest(&v6.octets()[..8]).into(),
            _ => Sha256::digest(client.as_bytes()).into(),
        };
        let mut m = self
            .label_issues
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if m.len() >= LABEL_TRACKED_MAX {
            m.retain(|_, t| {
                t.back()
                    .is_some_and(|t| now_ms.saturating_sub(*t) < HOUR_MS)
            });
        }
        if m.len() >= LABEL_TRACKED_MAX && !m.contains_key(&key) {
            return false;
        }
        let times = m.entry(key).or_default();
        while times
            .front()
            .is_some_and(|t| now_ms.saturating_sub(*t) >= HOUR_MS)
        {
            times.pop_front();
        }
        if times.len() >= LABEL_ISSUES_PER_HOUR {
            return false;
        }
        times.push_back(now_ms);
        true
    }

    /// Whether the original path lies inside the service prefix and cannot be a path trick.
    fn is_service_path(&self, uri: &str) -> bool {
        let path = uri.split(['?', '#']).next().unwrap_or("");
        let Some(rest) = path.strip_prefix(self.prefix()) else {
            return false;
        };
        (rest.is_empty() || rest.starts_with('/'))
            && !rest.bytes().any(|b| matches!(b, b'%' | b'\\' | b';'))
            && !rest.split('/').any(|s| s == "." || s == "..")
    }

    /// The interstitial page for a freshly issued probe.
    fn interstitial(&self, probe: &Next, load: &str, return_path: &str) -> String {
        let p = self.prefix();
        let challenge = serde_json::to_string(probe)
            .unwrap_or_default()
            .replace('<', "\\u003c");
        let continue_url = format!("{p}/continue?l={load}&r={}", percent_encode(return_path));
        let credit = if self.config.service.credit {
            r#"<p class="dt-credit">Protected by <a href="https://detomate.hub13.xyz/" rel="noopener">Detomate</a></p>"#
        } else {
            ""
        };
        render(
            INTERSTITIAL,
            &[
                ("title", "Checking your browser"),
                ("prefix", p),
                ("load", load),
                ("continue_url", &continue_url),
                ("challenge", &challenge),
                ("return_path", return_path),
                ("credit", credit),
            ],
        )
    }
}

/// What a puzzle that was just answered cost: its parameters and the solve time `ms`.
fn paid_price(work: &Work, ms: u64) -> Price {
    Price {
        bits: work.bits(),
        mem_kib: match work {
            Work::Hashcash(_) => 0,
            Work::Heavy(p) => heavy_mem_kib(p.mem_log2()),
        },
        count: work.count(),
        ms: Some(ms),
    }
}

/// KiB of memory a heavy puzzle of `2^mem_log2` blocks of 32 bytes needs.
fn heavy_mem_kib(mem_log2: u8) -> u32 {
    u32::try_from((1u64 << mem_log2) * 32 / 1024).unwrap_or(u32::MAX)
}

/// Client and server keys of each module's payload.
type ModulePayloads = BTreeMap<String, serde_json::Map<String, serde_json::Value>>;

/// What one evaluation looked at, for the record.
struct Eval<'a> {
    stage: Stage,
    now_ms: u64,
    sig: &'a Signals,
    cli: &'a BTreeMap<String, Value>,
    scores: &'a Scores,
}

/// First 8 hex characters of the hash of the scoring configuration: modes, weights, caps,
/// thresholds and presets, nothing about paths or secrets.
fn config_hash(cfg: &detomate_core::Config) -> String {
    let bytes = serde_json::to_vec(cfg).unwrap_or_default();
    let d = Sha256::digest(bytes);
    to_hex(&d[..4])
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The label key held in environment variable `name`: exactly 64 hex characters.
fn parse_label_key(name: &str, value: Option<&str>) -> Result<Secret, BuildError> {
    let value = value.ok_or_else(|| BuildError::LabelKey(format!("{name} is not set")))?;
    let value = value.trim();
    let bad = || BuildError::LabelKey(format!("{name} must be exactly 64 hex characters"));
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(Secret::from_bytes(out))
}

/// 16 lowercase hex characters as 8 bytes.
fn from_hex8(s: &str) -> Option<[u8; 8]> {
    if s.len() != 16 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 8];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A run id: 12 characters of `[a-z0-9]`.
fn new_run_id() -> Result<String, ApiError> {
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).map_err(|_| ApiError::Internal)?;
    Ok(raw
        .iter()
        .map(|b| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[usize::from(*b) % 36]))
        .collect())
}

/// Whether a challenge context is `SHA256(load)`.
fn bound_to(ctx: &Option<Vec<u8>>, load: &str) -> bool {
    ctx.as_deref() == Some(&Sha256::digest(load.as_bytes())[..])
}

/// Band `0..=3` of the final automation score against the funnel thresholds.
/// The rate the heavy puzzle is sized for: the measured stage-2 rate up to [`SIZING_HPS_MAX`], but
/// never below the floor for the claimed device class (no floor for a client that claims no
/// device).
fn sizing_hps(h: &crate::config::HeavyCfg, ua_header: Option<&str>, probe_hps: f64) -> f64 {
    let floor = match ua_header.map(ua::parse).map(|u| u.device) {
        Some(ua::Device::Desktop) => h.floor_hps_desktop,
        Some(ua::Device::Phone | ua::Device::Tablet) => h.floor_hps_mobile,
        _ => 0.0,
    };
    probe_hps.min(SIZING_HPS_MAX).max(floor)
}

/// The positive log-odds of the proxy score: 0 for a neutral or human-looking connection.
fn proxy_nats(proxy: f32) -> f64 {
    let p = f64::from(proxy).clamp(1e-6, 1.0 - 1e-6);
    (p / (1.0 - p)).ln().max(0.0)
}

/// Bits added to the heavy puzzle for a client that looks proxied: `proxy_bits_per_nat` times the
/// positive log-odds of the proxy score, rounded, capped at `proxy_max_extra_bits`. A neutral or
/// human-looking connection (score at or under 0.5) adds nothing.
fn proxy_extra_bits(h: &crate::config::HeavyCfg, proxy: f32) -> u8 {
    let bits = (h.proxy_bits_per_nat * proxy_nats(proxy)).round();
    // Saturating float-to-int cast; NaN (a non-finite config is rejected at startup) maps to 0.
    (bits as u8).min(h.proxy_max_extra_bits)
}

pub fn band(auto: f32, low: f32, high: f32) -> u8 {
    if auto < low {
        0
    } else if auto < low + (high - low) / 2.0 {
        1
    } else if auto < high {
        2
    } else {
        3
    }
}

/// `r` if it is a safe same-site path, else `/`: a single leading slash (so no `//host`),
/// no backslash right after it, visible ASCII only, at most 2048 bytes.
pub fn sanitize_return(r: &str) -> &str {
    let b = r.as_bytes();
    let ok = b.len() <= MAX_RETURN_LEN
        && b.first() == Some(&b'/')
        && !matches!(b.get(1), Some(b'/' | b'\\'))
        && b.iter().all(|c| (0x21..=0x7e).contains(c));
    if ok { r } else { "/" }
}

/// `url` with `detomate_token=<note>` added to its query (before any fragment).
fn append_token(url: &str, note: &str) -> String {
    let (base, frag) = match url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (url, None),
    };
    let sep = if base.contains('?') { '&' } else { '?' };
    let mut out = format!("{base}{sep}detomate_token={note}");
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// The header value if it occurs exactly once: a duplicated header is treated as absent, so a
/// proxy that appends instead of replacing cannot let a client-chosen first value through.
fn header_str<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    let mut all = headers.get_all(name).iter();
    let first = all.next()?;
    if all.next().is_some() {
        return None;
    }
    first.to_str().ok()
}

/// Every `detomate_pass` cookie value, across all `Cookie` headers. A stale or planted copy must
/// not shadow a valid one, so the caller tries each.
fn pass_cookies(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().strip_prefix(COOKIE_NAME)?.strip_prefix('='))
}

/// Every `dlabel` cookie value, across all `Cookie` headers.
fn label_cookies(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().strip_prefix(LABEL_COOKIE)?.strip_prefix('='))
}

/// Parse a JSON body: any `v` above 1 is `unsupported`, anything else wrong is `bad_request`.
pub fn parse_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| ApiError::BadRequest)?;
    match value.get("v").and_then(serde_json::Value::as_u64) {
        Some(1) => {}
        Some(v) if v > 1 => return Err(ApiError::Unsupported),
        _ => return Err(ApiError::BadRequest),
    }
    serde_json::from_value(value).map_err(|_| ApiError::BadRequest)
}

/// The upload budget handed to the client: `base` plus [`UP_RTT_ROUNDS`] of the client's fastest
/// measured round trip, capped at [`UP_BUDGET_MAX_MS`] (a `base` above the cap stays as it is).
/// Without client round trips it is `base`.
fn up_budget_ms(
    base: u32,
    payload: &BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
) -> u32 {
    let rtt = payload
        .get("latency_probe")
        .and_then(|m| m.get("rtts"))
        .and_then(|v| v.as_array())
        .and_then(|a| {
            a.iter()
                .filter_map(|x| x.as_f64())
                .filter(|f| f.is_finite() && *f > 0.0)
                .reduce(f64::min)
        });
    match rtt {
        Some(r) => {
            let grown = (f64::from(base) + UP_RTT_ROUNDS * r).min(UP_BUDGET_MAX_MS);
            (grown.round() as u32).max(base)
        }
        None => base,
    }
}

/// The client's `latency_probe.rtts`, when present, must be at most [`MAX_RTTS`] numbers in
/// `0..=MAX_CLIENT_MS`.
fn check_rtts(
    payload: &BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
) -> Result<(), ApiError> {
    let Some(rtts) = payload.get("latency_probe").and_then(|m| m.get("rtts")) else {
        return Ok(());
    };
    let ok = rtts.as_array().is_some_and(|a| {
        a.len() <= MAX_RTTS
            && a.iter().all(|x| {
                x.as_f64()
                    .is_some_and(|f| f.is_finite() && (0.0..=MAX_CLIENT_MS).contains(&f))
            })
    });
    if ok {
        Ok(())
    } else {
        Err(ApiError::BadRequest)
    }
}

/// The client's `latency_probe.nav`, when present, must be exactly three numbers in `0..=MAX_CLIENT_MS`,
/// and `navp` a string of at most 12 characters from `[A-Za-z0-9/.-]` (render-and-transport.md, 4g).
fn check_nav(
    payload: &BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
) -> Result<(), ApiError> {
    let Some(lp) = payload.get("latency_probe") else {
        return Ok(());
    };
    let nav_ok = lp.get("nav").is_none_or(|n| {
        n.as_array().is_some_and(|a| {
            a.len() == 3
                && a.iter().all(|x| {
                    x.as_f64()
                        .is_some_and(|f| f.is_finite() && (0.0..=MAX_CLIENT_MS).contains(&f))
                })
        })
    });
    let navp_ok = lp.get("navp").is_none_or(|p| {
        p.as_str().is_some_and(|s| {
            (1..=12).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-'))
        })
    });
    if nav_ok && navp_ok {
        Ok(())
    } else {
        Err(ApiError::BadRequest)
    }
}

/// Chunk-spacing upload time: `(ms_adj, detail rows [bytes, body_ms, gap])` for the recorded
/// chunks, `None` when there are none. Gap 0 is `issued_ms`; later ones follow the previous end.
/// Each chunk counts its body time plus the gap beyond one round trip (the whole gap when
/// `rtt` is unknown).
fn chunk_spacing(
    list: &[(u64, u64, u64)],
    issued_ms: u64,
    rtt: Option<u64>,
) -> Option<(f64, Vec<[u64; 3]>)> {
    if list.is_empty() {
        return None;
    }
    let mut prev_end = issued_ms;
    let mut adj = 0u64;
    let mut detail = Vec::with_capacity(list.len());
    for &(bytes, start, end) in list {
        let gap = start.saturating_sub(prev_end);
        let body = end.saturating_sub(start);
        adj += body + gap.saturating_sub(rtt.unwrap_or(0));
        detail.push([bytes, body, gap]);
        prev_end = end;
    }
    Some((adj as f64, detail))
}

/// Whether any object key at any depth is server-only.
///
/// `hardware_probes` and `render_consistency` take nothing from the server, and each one's own
/// top-level `ms` (wall time of the probes) shares its name with the upload module's reserved key,
/// so that one key is let through.
fn has_reserved(m: &serde_json::Map<String, serde_json::Value>) -> bool {
    fn any(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => m
                .iter()
                .any(|(k, v)| RESERVED_KEYS.contains(&k.as_str()) || any(v)),
            serde_json::Value::Array(a) => a.iter().any(any),
            _ => false,
        }
    }
    m.iter().any(|(k, v)| match (k.as_str(), v) {
        ("hardware_probes" | "render_consistency", serde_json::Value::Object(o)) => o
            .iter()
            .any(|(k, v)| (k != "ms" && RESERVED_KEYS.contains(&k.as_str())) || any(v)),
        _ => RESERVED_KEYS.contains(&k.as_str()) || any(v),
    })
}

fn to_cli(
    payload: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
) -> BTreeMap<String, Value> {
    payload
        .into_iter()
        .map(|(k, m)| (k, json_to_value(serde_json::Value::Object(m))))
        .collect()
}

fn json_to_value(v: serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(b) => Value::Boolean(b),
        serde_json::Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::from(i),
            (None, Some(u)) => Value::from(u),
            _ => Value::F64(n.as_f64().unwrap_or(f64::NAN)),
        },
        serde_json::Value::String(s) => Value::from(s),
        serde_json::Value::Array(a) => Value::Array(a.into_iter().map(json_to_value).collect()),
        serde_json::Value::Object(m) => Value::Map(
            m.into_iter()
                .map(|(k, v)| (Value::from(k), json_to_value(v)))
                .collect(),
        ),
    }
}

/// Everything but RFC 3986 unreserved characters, percent-encoded.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Fill `{{name}}` (HTML-escaped) and `{{{name}}}` (raw, caller has made it safe) in one
/// pass over the template; replaced text is never scanned again. Unknown names are empty.
fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 1024);
    let mut rest = template;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let (raw, open, close) = if rest.starts_with("{{{") {
            (true, 3, "}}}")
        } else {
            (false, 2, "}}")
        };
        let Some(len) = rest[open..].find(close) else {
            break;
        };
        let name = rest[open..open + len].trim();
        let value = vars.iter().find(|(k, _)| *k == name).map_or("", |(_, v)| v);
        if raw {
            out.push_str(value);
        } else {
            escape_html(&mut out, value);
        }
        rest = &rest[open + len + close.len()..];
    }
    out.push_str(rest);
    out
}

fn escape_html(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_label_key, proxy_extra_bits, sizing_hps};

    #[test]
    fn the_label_key_is_exactly_64_hex_characters() {
        let ok = "0123456789abcdefABCDEF0123456789abcdef0123456789abcdef0123456789";
        assert_eq!(ok.len(), 64);
        assert!(parse_label_key("K", Some(ok)).is_ok());
        assert!(parse_label_key("K", Some(&format!("  {ok}\n"))).is_ok());
        for bad in [
            None,
            Some(""),
            Some(&ok[..63]),
            Some(&format!("{ok}0")[..]),
            Some(&format!("g{}", &ok[1..])[..]),
        ] {
            let e = parse_label_key("K", bad).unwrap_err().to_string();
            assert!(e.contains("record.label_key_env") && e.contains('K'), "{e}");
        }
    }

    #[test]
    fn proxy_scaling_adds_bits_for_proxy_like_scores_only() {
        let h = crate::config::HeavyCfg::default(); // 3 bits per nat, at most 4 extra
        // Neutral, human-looking and out-of-range scores add nothing.
        for p in [0.0, 0.3, 0.5, f32::NAN] {
            assert_eq!(proxy_extra_bits(&h, p), 0, "{p}");
        }
        // A hosting address reads 0.84 nats of proxy evidence: sigma(0.84) = 0.699, 2.5 -> 3 bits.
        assert_eq!(proxy_extra_bits(&h, 0.699), 3);
        // 0.6 is 0.405 nats: 1.2 -> 1 bit.
        assert_eq!(proxy_extra_bits(&h, 0.6), 1);
        // Monotone, and capped.
        let bits: Vec<u8> = [0.5, 0.55, 0.65, 0.75, 0.9, 1.0]
            .map(|p| proxy_extra_bits(&h, p))
            .to_vec();
        assert!(bits.windows(2).all(|w| w[0] <= w[1]), "{bits:?}");
        assert_eq!(*bits.last().unwrap(), 4);
        // Zero per nat switches it off.
        let off = crate::config::HeavyCfg {
            proxy_bits_per_nat: 0.0,
            ..h
        };
        assert_eq!(proxy_extra_bits(&off, 0.99), 0);
    }

    #[test]
    fn heavy_is_sized_from_the_larger_of_the_probe_rate_and_the_device_floor() {
        const PHONE: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Mobile Safari/537.36";
        const DESKTOP: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36";
        let h = crate::config::HeavyCfg::default();
        // A phone that read slow at stage 2 is priced at the floor, not at the reading.
        assert_eq!(sizing_hps(&h, Some(PHONE), 9.0e4), h.floor_hps_mobile);
        assert_eq!(sizing_hps(&h, Some(DESKTOP), 9.0e4), h.floor_hps_desktop);
        // A fast reading keeps its own, harder, puzzle.
        assert_eq!(sizing_hps(&h, Some(PHONE), 5.0e6), 5.0e6);
        // No floor without a device claim; a zero floor switches it off.
        assert_eq!(sizing_hps(&h, None, 9.0e4), 9.0e4);
        assert_eq!(sizing_hps(&h, Some("curl/8.0"), 9.0e4), 9.0e4);
        let off = crate::config::HeavyCfg {
            floor_hps_mobile: 0.0,
            ..h
        };
        assert_eq!(sizing_hps(&off, Some(PHONE), 9.0e4), 9.0e4);
    }

    use super::*;

    #[test]
    fn band_edges() {
        let (low, high) = (0.4, 0.8);
        assert_eq!(band(0.39, low, high), 0);
        assert_eq!(band(0.4, low, high), 1);
        assert_eq!(band(0.59, low, high), 1);
        assert_eq!(band(0.6, low, high), 2);
        assert_eq!(band(0.79, low, high), 2);
        assert_eq!(band(0.8, low, high), 3);
        assert_eq!(band(1.0, low, high), 3);
    }

    #[test]
    fn return_paths() {
        for ok in ["/", "/a", "/a/b?c=d#e", "/a\\b"] {
            assert_eq!(sanitize_return(ok), ok);
        }
        let long = format!("/{}", "a".repeat(2048));
        for bad in [
            "",
            "a",
            "//evil.com",
            "/\\evil.com",
            "https://evil.com",
            "javascript:alert(1)",
            "/a\r\nSet-Cookie: x=y",
            "/a b",
            "/\u{e9}",
            "\\\\evil.com",
            &long,
        ] {
            assert_eq!(sanitize_return(bad), "/", "{bad:?}");
        }
    }

    #[test]
    fn render_escapes_values_and_does_not_rescan() {
        let out = render(
            "<a href=\"{{u}}\">{{ t }}</a>{{{raw}}}{{missing}}{{",
            &[
                ("u", "x\" onclick=\"{{t}}"),
                ("t", "<b>&'"),
                ("raw", "{\"a\":1}"),
            ],
        );
        assert_eq!(
            out,
            "<a href=\"x&quot; onclick=&quot;{{t}}\">&lt;b&gt;&amp;&#39;</a>{\"a\":1}{{"
        );
    }

    #[test]
    fn gate_token_goes_into_the_query_before_the_fragment() {
        assert_eq!(
            append_token("https://g.example/", "n"),
            "https://g.example/?detomate_token=n"
        );
        assert_eq!(
            append_token("https://g.example/?a=1#f", "n"),
            "https://g.example/?a=1&detomate_token=n#f"
        );
    }

    #[test]
    fn chunk_spacing_unbuffered_counts_the_body_not_the_round_trip() {
        // Issued at 1000; each chunk's body takes 100 ms, one 30 ms round trip between them.
        let list = [(10, 1030, 1130), (10, 1160, 1260), (10, 1290, 1390)];
        let (adj, detail) = chunk_spacing(&list, 1000, Some(30)).unwrap();
        assert_eq!(adj, 300.0);
        assert_eq!(detail, vec![[10, 100, 30], [10, 100, 30], [10, 100, 30]]);
    }

    #[test]
    fn chunk_spacing_buffered_counts_the_send_time_in_the_gaps() {
        // The proxy hides the body (0 ms); the client needed 80 ms to send each chunk.
        let list = [(10, 1110, 1110), (10, 1220, 1220)];
        let (adj, detail) = chunk_spacing(&list, 1000, Some(30)).unwrap();
        assert_eq!(adj, 80.0 + 80.0);
        assert_eq!(detail, vec![[10, 0, 110], [10, 0, 110]]);
    }

    #[test]
    fn chunk_spacing_first_gap_is_from_issue_and_later_gaps_from_the_previous_end() {
        // A wrong baseline (first start, or previous start) would give a different sum.
        let list = [(5, 500, 520), (5, 600, 610)];
        let (adj, detail) = chunk_spacing(&list, 400, None).unwrap();
        assert_eq!(detail, vec![[5, 20, 100], [5, 10, 80]]);
        assert_eq!(adj, 20.0 + 100.0 + 10.0 + 80.0);
    }

    #[test]
    fn chunk_spacing_clamps_negative_gaps_and_needs_chunks() {
        let (adj, detail) = chunk_spacing(&[(1, 90, 100)], 500, Some(10)).unwrap();
        assert_eq!((adj, detail), (10.0, vec![[1, 10, 0]]));
        assert!(chunk_spacing(&[], 0, Some(1)).is_none());
    }

    #[test]
    fn upload_budget_grows_with_the_fastest_round_trip() {
        let with = |rtts: &str| {
            let lp = format!(r#"{{"rtts":{rtts}}}"#);
            match serde_json::from_str::<serde_json::Value>(&lp).unwrap() {
                serde_json::Value::Object(m) => BTreeMap::from([("latency_probe".to_owned(), m)]),
                _ => unreachable!(),
            }
        };
        let none = BTreeMap::new();
        assert_eq!(
            up_budget_ms(1500, &none),
            1500,
            "no round trips: the configured budget"
        );
        // The ZA phone: rtts 816 and 515 -> 1500 + 4 * 515.
        assert_eq!(up_budget_ms(1500, &with("[816,515]")), 3560);
        assert_eq!(up_budget_ms(1500, &with("[20,25]")), 1580);
        assert_eq!(up_budget_ms(1500, &with("[5000]")), 6000, "capped");
        assert_eq!(
            up_budget_ms(8000, &with("[5000]")),
            8000,
            "a larger base is kept"
        );
        assert_eq!(up_budget_ms(1500, &with("[]")), 1500);
        assert_eq!(
            up_budget_ms(1500, &with("[0]")),
            1500,
            "a zero round trip says nothing"
        );
    }

    #[test]
    fn reserved_keys_are_found_at_any_depth() {
        let obj = |s: &str| match serde_json::from_str::<serde_json::Value>(s).unwrap() {
            serde_json::Value::Object(m) => m,
            _ => unreachable!(),
        };
        assert!(has_reserved(&obj(r#"{"m":{"hps":1}}"#)));
        assert!(has_reserved(&obj(
            r#"{"m":{"x":[{"y":{"html_age_ms":1}}]}}"#
        )));
        assert!(has_reserved(&obj(r#"{"srv_dt_ms":1}"#)));
        assert!(has_reserved(&obj(r#"{"m":{"hashes":1}}"#)));
        assert!(has_reserved(&obj(
            r#"{"hash_rate_vs_device":{"hashes":1}}"#
        )));
        assert!(!has_reserved(&obj(r#"{"m":{"ts1":1,"p1":2.5,"s":"hps"}}"#)));
        // The hardware probe's own wall time is not the upload module's `ms`.
        assert!(!has_reserved(&obj(
            r#"{"hardware_probes":{"ms":31.5,"nan":255}}"#
        )));
        assert!(!has_reserved(&obj(
            r#"{"render_consistency":{"ms":12.5,"leak":false,"page":{"hc":4}}}"#
        )));
        assert!(has_reserved(&obj(r#"{"render_consistency":{"hps":1}}"#)));
        assert!(has_reserved(&obj(
            r#"{"render_consistency":{"page":{"ms":1}}}"#
        )));
        assert!(has_reserved(&obj(r#"{"hardware_probes":{"hps":1}}"#)));
        assert!(has_reserved(&obj(r#"{"hardware_probes":{"gl":{"ms":1}}}"#)));
        assert!(has_reserved(&obj(r#"{"upload_vs_network":{"ms":1}}"#)));
        for k in ["ms_adj", "rtt_ms", "detail"] {
            assert!(has_reserved(&obj(&format!(r#"{{"{k}":1}}"#))));
            assert!(has_reserved(&obj(&format!(
                r#"{{"m":[{{"x":{{"{k}":[]}}}}]}}"#
            ))));
            assert!(has_reserved(&obj(&format!(
                r#"{{"hardware_probes":{{"{k}":1}}}}"#
            ))));
        }
    }

    #[test]
    fn bodies_are_versioned() {
        #[derive(Deserialize)]
        struct B {
            _x: u8,
        }
        assert_eq!(
            parse_body::<B>(br#"{"v":2,"_x":1}"#).err(),
            Some(ApiError::Unsupported)
        );
        assert_eq!(
            parse_body::<B>(br#"{"v":99999999999,"x":"?"}"#).err(),
            Some(ApiError::Unsupported)
        );
        assert_eq!(
            parse_body::<B>(br#"{"_x":1}"#).err(),
            Some(ApiError::BadRequest)
        );
        assert_eq!(
            parse_body::<B>(br#"{"v":0,"_x":1}"#).err(),
            Some(ApiError::BadRequest)
        );
        assert_eq!(parse_body::<B>(b"[1]").err(), Some(ApiError::BadRequest));
        assert!(parse_body::<B>(br#"{"v":1,"_x":1}"#).is_ok());
    }
}
