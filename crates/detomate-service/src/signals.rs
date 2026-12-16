//! Request -> `Signals`. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Edge".

use std::net::{IpAddr, SocketAddr};

use detomate_proto::Signals;
use http::HeaderMap;
use ipnet::IpNet;

use crate::asn::AsnDb;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NetModeCfg {
    #[default]
    Direct,
    Cdn,
}

#[derive(Clone, Debug, Default)]
pub struct EdgeConfig {
    pub mode: NetModeCfg,
    /// Peers whose forwarding headers and edge headers are believed.
    pub trusted_proxies: Vec<IpNet>,
    /// HMAC key for the signed edge header (CDN mode).
    pub edge_key: Option<Vec<u8>>,
    pub edge_max_skew_ms: u64,
    /// Lower-case header names copied into `Signals::hdr`.
    pub header_allowlist: Vec<String>,
}

/// What the HTTP layer knows about one request.
pub struct RequestMeta<'a> {
    pub peer: SocketAddr,
    pub headers: &'a HeaderMap,
    /// Smoothed TCP RTT of the accepted connection in microseconds, if read.
    pub tcp_rtt_us: Option<u32>,
    pub now_ms: u64,
}

pub struct Extracted {
    /// `net`, `caps.edge`, `caps.direct`, ip, rtt, ttl, ja4, h2, ua, asn*, cc, hdr filled where known.
    /// `caps.script`, `caps.udp`, `fetches`, `hidden`, `ptr` are NOT set here.
    pub signals: Signals,
    /// The client address used (also for logging by the caller; never stored by the library).
    pub client_ip: IpAddr,
    /// Non-fatal oddities (e.g. "edge header ignored: bad signature").
    pub warnings: Vec<String>,
}

pub fn extract(_cfg: &EdgeConfig, _req: &RequestMeta<'_>, _asn: &dyn AsnDb) -> Extracted {
    unimplemented!("ServiceEdge")
}

/// Read `TCP_INFO` smoothed RTT for an accepted socket (Linux only; `None` elsewhere or on error).
#[cfg(unix)]
pub fn tcp_rtt_us(_fd: std::os::fd::RawFd) -> Option<u32> {
    unimplemented!("ServiceEdge")
}
