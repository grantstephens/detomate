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
    /// `[[gates]]`, in order. None configured means refuse.
    pub gates: Vec<crate::gates::GateCfg>,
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
    pub cookie_secure: bool,
    /// Bearer token for `<prefix>/admin/mix`; the endpoint is off when unset.
    pub admin_token: Option<String>,
    pub max_loads: usize,
    /// How long an answer may wait for the hidden-URL hit of its load to show up. The hit and the
    /// answer travel on different connections and can arrive in either order; without a grace an
    /// honest client that was overtaken would be marked as never having fetched it.
    pub hidden_grace_ms: u64,
}

impl Default for ServiceCfg {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8787)),
            prefix: "/__detomate".into(),
            assets_dir: "client/dist".into(),
            secret_file: "detomate.secret".into(),
            pass_ttl_secs: 3600,
            cookie_secure: true,
            admin_token: None,
            max_loads: 100_000,
            hidden_grace_ms: 1000,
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
    /// doubles the work. A hosting address reads about 0.85 nats. 0 switches the scaling off.
    pub proxy_bits_per_nat: f64,
    /// Most bits the proxy scaling may add (the total still stops at `max_bits`).
    pub proxy_max_extra_bits: u8,
    /// Size of the upload test that runs next to the heavy solve (`POST P/api/up/<load>`), in
    /// bytes. 0 disables it; otherwise 4096..=4194304.
    pub upload_bytes: u32,
    /// Time budget of the upload test in ms, handed to the client (`up.budget_ms`); the client
    /// stops sending chunks once it is spent. 100..=10000.
    pub upload_budget_ms: u32,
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
            upload_budget_ms: 1500,
        }
    }
}

/// `[record]`
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordCfg {
    /// Development only: append every evaluated load, with its measurements, to a file here.
    pub dir: Option<PathBuf>,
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
            "[net]\nheader_allowlist = [\"bad header\"]",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad}");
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
