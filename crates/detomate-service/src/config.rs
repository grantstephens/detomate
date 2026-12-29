//! Service configuration (TOML). Unknown keys are rejected so a typo never silently
//! weakens a deployment. `[engine]` is `detomate_core::Config` verbatim.

use std::net::SocketAddr;
use std::path::PathBuf;

use ipnet::IpNet;
use serde::{Deserialize, Serialize};

use crate::signals::{EdgeConfig, NetModeCfg};

/// Everything the service reads from its config file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub service: ServiceCfg,
    pub net: NetCfg,
    pub stage2: Stage2Cfg,
    pub heavy: HeavyCfg,
    pub engine: detomate_core::Config,
    pub record: RecordCfg,
    pub guard: GuardCfg,
    pub turnstile: TurnstileCfg,
    /// `[[gates]]`, in order. None configured means refuse.
    pub gates: Vec<crate::gates::GateCfg>,
}

/// `[turnstile]`: the Turnstile-compatible API (`docs/contracts/shadow.md`, section 2). Without
/// sites none of its routes exist.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TurnstileCfg {
    /// Accept Turnstile-style dummy secrets.
    pub test_keys: bool,
    /// `[[turnstile.sites]]`
    pub sites: Vec<SiteCfg>,
}

/// One `[[turnstile.sites]]` entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteCfg {
    /// 1 to 64 characters of `[A-Za-z0-9_-]`.
    pub sitekey: String,
    /// Name of the environment variable holding the site's secret (at least 32 characters).
    /// Without one there is no `siteverify` for this site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_env: Option<String>,
    /// Hostnames of the pages that may embed the widget, lowercase.
    pub hostnames: Vec<String>,
    /// Never block: `siteverify` succeeds for the right secret whatever the token says.
    #[serde(default)]
    pub shadow: bool,
}

/// Whether `s` is 1 to `max` characters of `[A-Za-z0-9_-]`.
pub(crate) fn is_word(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_env_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// `[service]`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceCfg {
    pub listen: SocketAddr,
    /// URL prefix of every endpoint: `/`-separated segments of `[A-Za-z0-9_-]`, no trailing slash.
    pub prefix: String,
    /// Directory holding the built client files served under `<prefix>/a/`.
    pub assets_dir: PathBuf,
    /// Deployment secret; created on first start, mode 0600.
    pub secret_file: PathBuf,
    pub pass_ttl_secs: u64,
    /// How many times one pass note is accepted by `P/check` before the visitor is challenged
    /// again. Counted per note until it expires.
    pub pass_max_uses: u32,
    pub cookie_secure: bool,
    /// Bearer token for `<prefix>/admin/mix`; the endpoint is off when unset.
    pub admin_token: Option<String>,
    pub max_loads: usize,
    /// How long an answer may wait for the hidden-URL hit of its load to show up. The hit and the
    /// answer travel on different connections and can arrive in either order; without a grace an
    /// honest client that was overtaken would be marked as never having fetched it.
    pub hidden_grace_ms: u64,
    /// Show a small "Protected by Detomate" line on the interstitial page. Set to `false` to remove it.
    pub credit: bool,
}

impl Default for ServiceCfg {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8787)),
            prefix: "/__detomate".into(),
            assets_dir: "client/dist".into(),
            secret_file: "detomate.secret".into(),
            pass_ttl_secs: 3600,
            pass_max_uses: 300,
            cookie_secure: true,
            admin_token: None,
            max_loads: 20_000,
            hidden_grace_ms: 1000,
            credit: true,
        }
    }
}

/// `[net]`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetCfg {
    pub mode: NetModeCfg,
    /// Peers whose forwarding and edge headers are believed.
    pub trusted_proxies: Vec<IpNet>,
    /// File holding the HMAC key of the signed edge header (CDN mode); surrounding whitespace is trimmed.
    pub edge_key_file: Option<PathBuf>,
    pub edge_max_skew_ms: u64,
    /// iptoasn.com-style TSV; without it no ASN information is available.
    pub asn_tsv: Option<PathBuf>,
    /// Directory of country data: DB-IP Lite `*.csv` (primary) and RIR `delegated-*` files (fallback). Without it
    /// no country is known (the iptoasn country is the ASN's, not the address's).
    pub geo_dir: Option<PathBuf>,
    /// PeeringDB `net` JSON dump: network type per ASN.
    pub asn_types: Option<PathBuf>,
    /// Directory of `*.txt` CIDR lists of cloud and datacenter ranges.
    pub hosting_dir: Option<PathBuf>,
    /// Directory of `*.txt` CIDR lists of VPN and relay ranges.
    pub vpn_dir: Option<PathBuf>,
    /// Request headers copied into the signals (case-insensitive).
    pub header_allowlist: Vec<String>,
    /// Name of the header (for example `X-Edge-Tcp-Rtt`) in which a trusted proxy reports the
    /// client's TCP round trip as whole milliseconds, 1 to 5000; anything else is ignored. Read
    /// only from a peer in `trusted_proxies`, in any mode. Unset (the default) turns it off.
    ///
    /// This header is NOT signed. It is believed because the request came through a trusted proxy
    /// chain and the CDN's request-header rule overwrites any client-supplied copy on EVERY
    /// request (expression `true`, operation Set; see deploy/cloudflare-transform-rule.md). Where
    /// the origin can be reached without the CDN, use the signed edge header instead.
    pub client_rtt_header: Option<String>,
    /// Name of the header (for example `X-Edge-Quic-Rtt`) with the client's QUIC round trip in
    /// whole milliseconds, read when `client_rtt_header` is absent or invalid in the request
    /// (a CDN reports 0 for the TCP value of a QUIC connection). Same trust as `client_rtt_header`.
    pub client_quic_rtt_header: Option<String>,
    /// Name of the header (for example `CF-Ray`) that carries the CDN data centre code after its
    /// last `-`; only the three or four capital letters are kept, as `Signals.colo`, and the rest
    /// (a per-request id) is dropped. Read only from a peer in `trusted_proxies`. Unset by default.
    pub colo_header: Option<String>,
    /// Name of the header (for example `X-Edge-Http-Version`) in which a trusted proxy reports the
    /// visitor's HTTP version. Recorded as `sig.http_version`; no module reads it. Unset by default.
    pub http_version_header: Option<String>,
    /// The same for the TLS version (for example `X-Edge-Tls-Version`), recorded as `sig.tls_version`.
    pub tls_version_header: Option<String>,
    /// Whole milliseconds of round trip between the CDN (or proxy) and this origin, 0 to 5000;
    /// 0 (the default) when the client's connection ends at the origin. `latency_probe` subtracts
    /// it from the gap between the round trip the browser measures (which includes that leg) and
    /// the client's own connection RTT (which does not), so a plain CDN is not read as a hidden hop.
    /// Measure it, for example with the median of `srv_rtts` minus `client_rtt_us` on the owner's
    /// own loads.
    pub origin_rtt_ms: u32,
    /// The same round trip per CDN data centre (`sig.colo`, see `colo_header`): `[net.origin_rtt_by_colo]`
    /// `LHR = 18`. The leg between a CDN data centre and the origin grows with the visitor's distance
    /// from the origin, so one number misreads far-away visitors as proxied. A visit whose data centre is
    /// listed uses its entry instead of `origin_rtt_ms`; any other visit uses `origin_rtt_ms`. Keys are
    /// 3 or 4 capital letters, values 0 to 5000. Derive it with `demo/harness/colo-baseline.mjs`.
    pub origin_rtt_by_colo: std::collections::BTreeMap<String, u32>,
}

impl Default for NetCfg {
    fn default() -> Self {
        Self {
            mode: NetModeCfg::Direct,
            trusted_proxies: Vec::new(),
            edge_key_file: None,
            edge_max_skew_ms: 30_000,
            asn_tsv: None,
            geo_dir: None,
            asn_types: None,
            hosting_dir: None,
            vpn_dir: None,
            header_allowlist: Vec::new(),
            client_rtt_header: None,
            colo_header: None,
            http_version_header: None,
            tls_version_header: None,
            client_quic_rtt_header: None,
            origin_rtt_ms: 0,
            origin_rtt_by_colo: std::collections::BTreeMap::new(),
        }
    }
}

/// `[stage2]`: difficulty range and solution count of the probe puzzle.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stage2Cfg {
    pub min_bits: u8,
    pub max_bits: u8,
    pub count: u8,
}

impl Default for Stage2Cfg {
    fn default() -> Self {
        Self {
            min_bits: 12,
            max_bits: 20,
            count: 8,
        }
    }
}

/// `[heavy]`: the stage-3 memory-hard puzzle. Off means a client that would go to the heavy
/// stage goes to the cheapest gate instead.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HeavyCfg {
    pub enabled: bool,
    /// How long the puzzle should take a client that hashes at its measured stage-2 rate.
    pub target_ms: u64,
    /// The puzzle uses `2^mem_log2` blocks of 32 bytes.
    pub mem_log2: u8,
    pub count: u8,
    pub min_bits: u8,
    pub max_bits: u8,
    /// Lowest rate (SHA-256 compressions per second) a desktop browser is sized for. The puzzle is
    /// sized from `max(measured stage-2 rate, floor)`: the stage-2 solve is short and includes
    /// worker start-up, so it reads 3x-14x below the heavy rate on real phones and would
    /// under-price them. A faster reading still gets a harder puzzle. 0 disables the floor.
    pub floor_hps_desktop: f64,
    /// The same for phones and tablets.
    pub floor_hps_mobile: f64,
    /// Extra puzzle bits per nat of proxy log-odds (`ln(proxy / (1 - proxy))`, positive only), so a
    /// client that looks proxied (hosting or VPN address, timezone mismatch) pays more: each bit
    /// doubles the work. A hosting address reads about 0.48 nats. 0 switches the scaling off.
    pub proxy_bits_per_nat: f64,
    /// Most bits the proxy scaling may add (the total still stops at `max_bits`).
    pub proxy_max_extra_bits: u8,
    /// Size of the upload test that runs next to the heavy solve (`POST P/api/up/<load>`), in
    /// bytes. 0 disables it; otherwise 4096..=4194304.
    pub upload_bytes: u32,
    /// Bytes asked of a visit that looks proxied instead, with 6 s to send them. 0 or anything not
    /// above `upload_bytes` asks the same of everyone.
    pub upload_proxied_bytes: u32,
    /// Time budget of the upload test in ms, handed to the client (`up.budget_ms`); the client
    /// stops sending chunks once it is spent. 100..=10000.
    pub upload_budget_ms: u32,
    /// A load is dropped after this many wrong heavy answers.
    pub max_wrong_answers: u8,
    /// Heavy answers verified at the same time (each runs on a blocking thread); a request that
    /// finds every slot taken gets `429 busy` instead of waiting.
    pub verify_parallelism: usize,
}

impl Default for HeavyCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            target_ms: 3000,
            mem_log2: 16,
            count: 4,
            min_bits: 1,
            max_bits: 10,
            // Below the slowest real loads so far (heavy rate: desktop 1.8e6, phones 1.3e6).
            floor_hps_desktop: 1.0e6,
            floor_hps_mobile: 6.0e5,
            proxy_bits_per_nat: 3.0,
            proxy_max_extra_bits: 4,
            upload_bytes: 524_288,
            upload_proxied_bytes: 0,
            upload_budget_ms: 1500,
            max_wrong_answers: 2,
            verify_parallelism: 2,
        }
    }
}

/// Where a `P/check` evaluation comes from, as written in the record's `src`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckSrc {
    /// The proxy mirrors page views to `P/check` and ignores the answer (record-only instance).
    Mirror,
    /// The proxy asks `P/check` as forward-auth and enforces the answer.
    #[default]
    Guard,
}

/// `[record]`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordCfg {
    /// Development only: append every evaluated load, with its measurements, to a file here.
    pub dir: Option<PathBuf>,
    /// Most bytes written to the record per UTC day; `0` is unlimited. Past it lines are dropped
    /// (one warning per day) and `P/healthz` says `record_capped: true`.
    pub max_bytes_per_day: u64,
    /// A label header starting with one of these is recorded as written, unsigned (`label_ok:
    /// false`): the harness and live tests label their own traffic this way.
    pub unsigned_label_prefixes: Vec<String>,
    /// Name of an environment variable holding a 64-hex-character key for development labels. Set the
    /// same value on two instances (the record-mode site and the guard) and each accepts the labels
    /// the other's cookie carries; unset, labels are keyed by the instance's own secret. Only labels
    /// use it: tokens, challenges and pass notes stay under `service.secret_file`.
    pub label_key_env: Option<String>,
    /// The `src` of the lines `P/check` writes.
    pub check_src: CheckSrc,
}

impl Default for RecordCfg {
    fn default() -> Self {
        Self {
            dir: None,
            max_bytes_per_day: 50_000_000,
            unsigned_label_prefixes: vec!["test-".into()],
            label_key_env: None,
            check_src: CheckSrc::default(),
        }
    }
}

/// What `P/continue` (the no-script path of the check page) does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoScript {
    /// Evaluate the visitor without script and let them through if the evidence is clean.
    #[default]
    Allow,
    /// Never issue a pass without script: a browser with JavaScript is required.
    Refuse,
}

/// `[guard]`
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GuardCfg {
    pub noscript: NoScript,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config syntax: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("config value: {0}")]
    Invalid(String),
    #[error("cannot print config: {0}")]
    Print(#[from] toml::ser::Error),
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let c: Self = toml::from_str(text)?;
        c.validate()?;
        Ok(c)
    }

    /// The defaults, as a commented-free TOML document.
    pub fn default_toml() -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(&Self::default())?)
    }

    /// Checks everything the types do not. Engine thresholds are checked when the engine is built.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(m.into()));
        let p = &self.service.prefix;
        if p.len() > 64
            || !p.starts_with('/')
            || p[1..].is_empty()
            || !p[1..].split('/').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        {
            return bad(
                "service.prefix must look like /__detomate (segments of letters, digits, _ and -)",
            );
        }
        let s2 = &self.stage2;
        if s2.min_bits > s2.max_bits || s2.max_bits > detomate_pow::MAX_BITS {
            return bad("stage2 needs min_bits <= max_bits <= 28");
        }
        if s2.count == 0 || s2.count > detomate_pow::MAX_COUNT {
            return bad("stage2.count must be 1..=32");
        }
        let h = &self.heavy;
        if !(detomate_pow::HEAVY_MIN_MEM_LOG2..=detomate_pow::HEAVY_MAX_MEM_LOG2)
            .contains(&h.mem_log2)
        {
            return bad("heavy.mem_log2 must be 10..=20");
        }
        if h.count == 0 || h.count > detomate_pow::HEAVY_MAX_COUNT {
            return bad("heavy.count must be 1..=8");
        }
        if h.min_bits > h.max_bits || h.max_bits > detomate_pow::HEAVY_MAX_BITS {
            return bad("heavy needs min_bits <= max_bits <= 12");
        }
        if h.target_ms == 0 {
            return bad("heavy.target_ms must be positive");
        }
        if h.proxy_max_extra_bits > detomate_pow::HEAVY_MAX_BITS {
            return bad("heavy.proxy_max_extra_bits must be at most 12");
        }
        if h.upload_bytes != 0 && !(4096..=4_194_304).contains(&h.upload_bytes) {
            return bad("heavy.upload_bytes must be 0 or 4096..=4194304");
        }
        if h.upload_proxied_bytes != 0 && !(4096..=4_194_304).contains(&h.upload_proxied_bytes) {
            return bad("heavy.upload_proxied_bytes must be 0 or 4096..=4194304");
        }
        if !(100..=10_000).contains(&h.upload_budget_ms) {
            return bad("heavy.upload_budget_ms must be 100..=10000");
        }
        if ![
            h.floor_hps_desktop,
            h.floor_hps_mobile,
            h.proxy_bits_per_nat,
        ]
        .iter()
        .all(|f| f.is_finite() && *f >= 0.0)
        {
            return bad("heavy floor rates and proxy_bits_per_nat must be finite and not negative");
        }
        if self.service.pass_ttl_secs == 0
            || self.service.pass_ttl_secs > detomate_token::MAX_PASS_TTL_SECS
        {
            return bad("service.pass_ttl_secs must be 1..=31536000");
        }
        if self.service.max_loads == 0 {
            return bad("service.max_loads must be positive");
        }
        if self.service.pass_max_uses == 0 {
            return bad("service.pass_max_uses must be positive");
        }
        if h.max_wrong_answers == 0 {
            return bad("heavy.max_wrong_answers must be positive");
        }
        if !(1..=64).contains(&h.verify_parallelism) {
            return bad("heavy.verify_parallelism must be 1..=64");
        }
        if self
            .record
            .unsigned_label_prefixes
            .iter()
            .any(|p| p.is_empty())
        {
            return bad("record.unsigned_label_prefixes must not hold an empty prefix");
        }
        if let Some(name) = &self.record.label_key_env
            && !is_env_name(name)
        {
            return bad("record.label_key_env must be an environment variable name (A-Z, 0-9, _)");
        }
        for (i, site) in self.turnstile.sites.iter().enumerate() {
            let key = &site.sitekey;
            if !is_word(key, 64) {
                return bad("turnstile.sites.sitekey must be 1 to 64 characters of [A-Za-z0-9_-]");
            }
            if self.turnstile.sites[..i].iter().any(|s| s.sitekey == *key) {
                return bad(&format!("turnstile: sitekey `{key}` is listed twice"));
            }
            if site.secret_env.as_deref().is_some_and(|n| !is_env_name(n)) {
                return bad(&format!(
                    "turnstile site `{key}`: secret_env must be an environment variable name (A-Z, 0-9, _)"
                ));
            }
            // Hostnames go into a response header, so the charset is strict.
            let host_ok = |h: &String| {
                (1..=253).contains(&h.len())
                    && h.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'
                    })
            };
            if site.hostnames.is_empty() || !site.hostnames.iter().all(host_ok) {
                return bad(&format!(
                    "turnstile site `{key}`: hostnames must list lowercase host names (no scheme or port)"
                ));
            }
        }
        if self
            .service
            .admin_token
            .as_deref()
            .is_some_and(str::is_empty)
        {
            return bad(
                "service.admin_token must not be empty (leave it out to disable the endpoint)",
            );
        }
        for h in &self.net.header_allowlist {
            if http::HeaderName::from_bytes(h.as_bytes()).is_err() {
                return Err(ConfigError::Invalid(format!(
                    "net.header_allowlist: `{h}` is not a header name"
                )));
            }
        }
        if self.net.origin_rtt_ms > 5000 {
            return bad("net.origin_rtt_ms must be 0..=5000");
        }
        for (colo, ms) in &self.net.origin_rtt_by_colo {
            let ok = (3..=4).contains(&colo.len()) && colo.bytes().all(|b| b.is_ascii_uppercase());
            if !ok {
                return bad(&format!(
                    "net.origin_rtt_by_colo: `{colo}` is not a data centre code (3 or 4 capital letters)"
                ));
            }
            if *ms > 5000 {
                return bad(&format!("net.origin_rtt_by_colo.{colo} must be 0..=5000"));
            }
        }
        for (key, h) in [
            ("client_rtt_header", &self.net.client_rtt_header),
            ("client_quic_rtt_header", &self.net.client_quic_rtt_header),
            ("colo_header", &self.net.colo_header),
            ("http_version_header", &self.net.http_version_header),
            ("tls_version_header", &self.net.tls_version_header),
        ] {
            if let Some(h) = h
                && http::HeaderName::from_bytes(h.as_bytes()).is_err()
            {
                return Err(ConfigError::Invalid(format!(
                    "net.{key}: `{h}` is not a header name"
                )));
            }
        }
        Ok(())
    }

    /// The edge settings, reading the key file if one is configured.
    pub fn edge_config(&self) -> std::io::Result<EdgeConfig> {
        let edge_key = match &self.net.edge_key_file {
            None => None,
            Some(path) => {
                let raw = std::fs::read(path)?;
                let key = raw.trim_ascii();
                if key.is_empty() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "net.edge_key_file is empty",
                    ));
                }
                Some(key.to_vec())
            }
        };
        Ok(EdgeConfig {
            mode: self.net.mode,
            trusted_proxies: self.net.trusted_proxies.clone(),
            edge_key,
            edge_max_skew_ms: self.net.edge_max_skew_ms,
            header_allowlist: self
                .net
                .header_allowlist
                .iter()
                .map(|h| h.to_ascii_lowercase())
                .collect(),
            client_rtt_header: self
                .net
                .client_rtt_header
                .as_ref()
                .map(|h| h.to_ascii_lowercase()),
            client_quic_rtt_header: self
                .net
                .client_quic_rtt_header
                .as_ref()
                .map(|h| h.to_ascii_lowercase()),
            colo_header: self
                .net
                .colo_header
                .as_ref()
                .map(|h| h.to_ascii_lowercase()),
            http_version_header: self
                .net
                .http_version_header
                .as_ref()
                .map(|h| h.to_ascii_lowercase()),
            tls_version_header: self
                .net
                .tls_version_header
                .as_ref()
                .map(|h| h.to_ascii_lowercase()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_round_trips() {
        let text = Config::default_toml().unwrap();
        let back = Config::from_toml(&text).unwrap();
        assert_eq!(back.engine, detomate_core::Config::default());
        assert_eq!(back.service.prefix, "/__detomate");
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        assert!(Config::from_toml("[service]\nlisten_addr = \"1.2.3.4:1\"").is_err());
        assert!(Config::from_toml("[bogus]\nx = 1").is_err());
        for bad in [
            "[service]\nprefix = \"/\"",
            "[service]\nprefix = \"/a/\"",
            "[service]\nprefix = \"/a b\"",
            "[service]\nprefix = \"nope\"",
            "[service]\npass_ttl_secs = 0",
            "[stage2]\nmin_bits = 21",
            "[stage2]\ncount = 0",
            "[heavy]\nmem_log2 = 9",
            "[heavy]\nmem_log2 = 21",
            "[heavy]\ncount = 0",
            "[heavy]\ncount = 9",
            "[heavy]\nmax_bits = 13",
            "[heavy]\nmin_bits = 5\nmax_bits = 4",
            "[heavy]\ntarget_ms = 0",
            "[heavy]\nfloor_hps_mobile = -1",
            "[heavy]\nproxy_bits_per_nat = -0.5",
            "[heavy]\nproxy_max_extra_bits = 13",
            "[heavy]\nupload_bytes = 100",
            "[heavy]\nupload_bytes = 4194305",
            "[heavy]\nupload_budget_ms = 99",
            "[heavy]\nupload_budget_ms = 10001",
            "[heavy]\nbogus = 1",
            "[heavy]\nmax_wrong_answers = 0",
            "[heavy]\nverify_parallelism = 0",
            "[heavy]\nverify_parallelism = 65",
            "[service]\npass_max_uses = 0",
            "[record]\nunsigned_label_prefixes = [\"\"]",
            "[record]\nlabel_key_env = \"\"",
            "[record]\nlabel_key_env = \"not a name\"",
            "[record]\ncheck_src = \"nginx\"",
            "[guard]\nnoscript = \"maybe\"",
            "[net]\nheader_allowlist = [\"bad header\"]",
            "[net]\nclient_rtt_header = \"bad header\"",
            "[net]\nclient_quic_rtt_header = \"\"",
            "[net]\ncolo_header = \"bad header\"",
            "[net]\norigin_rtt_ms = 5001",
            "[net]\norigin_rtt_ms = -1",
            "[net.origin_rtt_by_colo]\nlhr = 10",
            "[net.origin_rtt_by_colo]\nLONDON1 = 10",
            "[net.origin_rtt_by_colo]\nLHR = 5001",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn client_rtt_keys_default_off_and_header_names_are_lowercased() {
        let c = Config::default();
        assert_eq!((c.net.client_rtt_header, c.net.origin_rtt_ms), (None, 0));
        let e = Config::default().edge_config().unwrap();
        assert_eq!(
            (e.client_rtt_header, e.client_quic_rtt_header, e.colo_header),
            (None, None, None)
        );
        let c = Config::from_toml("[net]\ncolo_header = \"CF-Ray\"").unwrap();
        assert_eq!(
            c.edge_config().unwrap().colo_header.as_deref(),
            Some("cf-ray")
        );
        let c = Config::from_toml(
            "[net]\nclient_rtt_header = \"X-Edge-Tcp-Rtt\"\nclient_quic_rtt_header = \"X-Edge-Quic-Rtt\"\norigin_rtt_ms = 25",
        )
        .unwrap();
        assert_eq!(c.net.origin_rtt_ms, 25);
        let e = c.edge_config().unwrap();
        assert_eq!(e.client_rtt_header.as_deref(), Some("x-edge-tcp-rtt"));
        assert_eq!(e.client_quic_rtt_header.as_deref(), Some("x-edge-quic-rtt"));
    }

    #[test]
    fn hardening_defaults_and_keys() {
        let c = Config::default();
        assert_eq!(c.service.pass_max_uses, 300);
        assert_eq!(c.service.max_loads, 20_000);
        assert_eq!(c.heavy.max_wrong_answers, 2);
        assert_eq!(c.heavy.verify_parallelism, 2);
        assert_eq!(c.record.max_bytes_per_day, 50_000_000);
        assert_eq!(c.record.unsigned_label_prefixes, ["test-"]);
        assert_eq!(c.record.check_src, CheckSrc::Guard);
        assert_eq!(c.guard.noscript, NoScript::Allow);
        let c = Config::from_toml(
            "[guard]\nnoscript = \"refuse\"\n[record]\ncheck_src = \"mirror\"\nmax_bytes_per_day = 0",
        )
        .unwrap();
        assert_eq!(c.guard.noscript, NoScript::Refuse);
        assert_eq!(c.record.check_src, CheckSrc::Mirror);
        assert_eq!(c.record.max_bytes_per_day, 0);
    }

    #[test]
    fn shipped_deploy_configs_parse() {
        for text in [
            include_str!("../../../deploy/detomate.prod.toml"),
            include_str!("../../../deploy/detomate.guard.toml"),
            include_str!("../../../deploy/detomate.shadow.toml"),
        ] {
            Config::from_toml(text).unwrap();
        }
        let guard = Config::from_toml(include_str!("../../../deploy/detomate.guard.toml")).unwrap();
        assert_eq!(guard.guard.noscript, NoScript::Refuse);
        assert_eq!(guard.record.check_src, CheckSrc::Guard);
        let prod = Config::from_toml(include_str!("../../../deploy/detomate.prod.toml")).unwrap();
        assert_eq!(prod.record.check_src, CheckSrc::Mirror);
        // render_consistency: recorded on the prod instance, scored on the guard.
        assert_eq!(
            prod.engine.mode_of("render_consistency"),
            detomate_proto::Mode::Record
        );
        assert_eq!(
            guard.engine.mode_of("render_consistency"),
            detomate_proto::Mode::On
        );
        // The transport gap: scored on the guard, recorded on the prod instance; both carry the
        // per data centre origin legs, and the one next to the origin is the measured 18 ms.
        assert_eq!(
            guard.engine.mode_of("latency_probe"),
            detomate_proto::Mode::On
        );
        assert_eq!(
            prod.engine.mode_of("latency_probe"),
            detomate_proto::Mode::Record
        );
        for c in [&guard, &prod] {
            assert_eq!(c.net.colo_header.as_deref(), Some("CF-Ray"));
            assert_eq!(c.net.origin_rtt_by_colo.get("MAN"), Some(&18));
            assert!(c.net.origin_rtt_by_colo.len() > 50);
            let jnb = c.net.origin_rtt_by_colo["JNB"];
            assert!((110..=150).contains(&jnb), "{jnb}");
        }
    }

    #[test]
    fn turnstile_sites_are_checked() {
        const SITE: &str = "[[turnstile.sites]]\nsitekey = \"a\"\nhostnames = [\"a.example\"]\n";
        let c = Config::from_toml(SITE).unwrap();
        assert!(!c.turnstile.test_keys && !c.turnstile.sites[0].shadow);
        for bad in [
            "[[turnstile.sites]]\nsitekey = \"a b\"\nhostnames = [\"a.example\"]\n".to_owned(),
            "[[turnstile.sites]]\nsitekey = \"a\"\nhostnames = []\n".to_owned(),
            "[[turnstile.sites]]\nsitekey = \"a\"\nhostnames = [\"https://a.example\"]\n"
                .to_owned(),
            "[[turnstile.sites]]\nsitekey = \"a\"\nhostnames = [\"a.example; x\"]\n".to_owned(),
            format!("{SITE}secret_env = \"not a name\"\n"),
            format!("{SITE}secret = \"in the file\"\n"),
            format!("{SITE}{SITE}"),
        ] {
            assert!(Config::from_toml(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn engine_section_takes_core_config_verbatim() {
        let c = Config::from_toml(
            "[engine.modules.asn_geo_rdns]\nmode = \"on\"\n[engine]\nblock = 0.95\n[engine.threshold.explicit]\nlow = 0.3\nhigh = 0.6\n",
        )
        .unwrap();
        assert_eq!(c.engine.low(), 0.3);
        assert_eq!(c.engine.mode_of("asn_geo_rdns"), detomate_proto::Mode::On);
    }
}
