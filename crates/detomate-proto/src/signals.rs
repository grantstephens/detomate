//! Server-observed signals. Every field is present or absent; the scoring layer
//! never learns whether it is in direct or CDN mode beyond [`Signals::net`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetMode {
    #[default]
    Direct,
    Cdn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsnClass {
    Residential,
    Mobile,
    Business,
    Education,
    Hosting,
    /// A VPN or relay provider's range: proxy evidence, but not bot evidence.
    Vpn,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchKind {
    Css,
    Script,
    Font,
    Image,
    Favicon,
    Other,
}

/// A sub-resource fetch observed after the HTML was served.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fetch {
    pub k: FetchKind,
    /// Milliseconds after the HTML was served.
    pub dt_ms: u32,
}

/// Observation of the per-load hidden URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hidden {
    /// Milliseconds from HTML served to the hidden request.
    pub dt_ms: u32,
    /// Whether it carried script-initiated headers (e.g. `Sec-Fetch-Mode: cors`).
    pub script_hdrs: bool,
}

/// What this deployment can provide. Drives each module's `needs` check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    /// A client script was served and may report.
    pub script: bool,
    pub udp: bool,
    pub edge: bool,
    pub direct: bool,
}

/// Facts the server saw for one page load.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    #[serde(default)]
    pub net: NetMode,
    #[serde(default)]
    pub caps: Caps,
    /// Client IP as text. Not stored by the library.
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub tcp_rtt_us: Option<u32>,
    /// Round trip in microseconds between the client and whatever terminates its TCP/QUIC
    /// connection (its own socket, the signed edge header, or a trusted proxy's RTT header). Unlike
    /// `tcp_rtt_us` it is also known behind a trusted proxy chain. Absent in older lines.
    #[serde(default)]
    pub client_rtt_us: Option<u32>,
    #[serde(default)]
    pub ttl: Option<u8>,
    #[serde(default)]
    pub ja4: Option<String>,
    /// HTTP/2 settings fingerprint.
    #[serde(default)]
    pub h2: Option<String>,
    #[serde(default)]
    pub ua: Option<String>,
    #[serde(default)]
    pub asn: Option<u32>,
    #[serde(default)]
    pub asn_class: Option<AsnClass>,
    /// ISO 3166 country code.
    #[serde(default)]
    pub cc: Option<String>,
    /// The CDN data centre that served the visitor, from a trusted proxy's header (Cloudflare's
    /// `CF-Ray` suffix, for example `LHR`): three or four capital letters. The round trip between
    /// a CDN and the origin depends on it, so the transport gap has to be judged per data centre.
    /// Absent in older lines and without `net.colo_header`.
    #[serde(default)]
    pub colo: Option<String>,
    /// The HTTP version of the visitor's connection to the CDN (`HTTP/1.1`, `HTTP/2`, ...), from a
    /// trusted proxy's header. Recorded only: no module reads it. Absent in older lines and without
    /// `net.http_version_header`.
    #[serde(default)]
    pub http_version: Option<String>,
    /// The TLS version of the same connection (`TLSv1.3`, ...). Recorded only, like `http_version`;
    /// needs `net.tls_version_header`.
    #[serde(default)]
    pub tls_version: Option<String>,
    /// Reverse DNS name.
    #[serde(default)]
    pub ptr: Option<String>,
    /// Only headers on the owner's allowlist.
    #[serde(default)]
    pub hdr: BTreeMap<String, String>,
    #[serde(default)]
    pub fetches: Vec<Fetch>,
    #[serde(default)]
    pub hidden: Option<Hidden>,
}
