//! Request -> `Signals`. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Edge".

use std::net::{IpAddr, SocketAddr};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use detomate_proto::{NetMode, Signals};
use hmac::{Hmac, KeyInit, Mac};
use http::{HeaderMap, HeaderValue};
use ipnet::IpNet;
use serde::Deserialize;
use sha2::Sha256;
use subtle::ConstantTimeEq;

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
    /// Lower-case name of the header a trusted proxy sets to the client's TCP round trip in whole
    /// milliseconds. `None` (the default) switches the feature off.
    pub client_rtt_header: Option<String>,
    /// Lower-case name of the header with the client's QUIC round trip, read only when the TCP
    /// header is absent or invalid (a CDN reports 0 for QUIC connections in the TCP field).
    pub client_quic_rtt_header: Option<String>,
    /// Lower-case header whose last `-` suffix is the CDN data centre code (`CF-Ray`). Trusted peer only.
    pub colo_header: Option<String>,
    /// Lower-case header holding the visitor's HTTP version. Trusted peer only.
    pub http_version_header: Option<String>,
    /// Lower-case header holding the visitor's TLS version. Trusted peer only.
    pub tls_version_header: Option<String>,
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

const MAX_UA: usize = 512;
const MAX_HDR_VALUE: usize = 256;
const MAX_EDGE_HEADER: usize = 4096;
const MAX_EDGE_TOKEN: usize = 128;
const MAX_FORWARDED_HOPS: usize = 64;
const EDGE_HEADER: &str = "x-detomate-edge";
const EDGE_SIG_HEADER: &str = "x-detomate-edge-sig";
/// Accepted range of a client round-trip header, whole milliseconds.
const CLIENT_RTT_MS: std::ops::RangeInclusive<u32> = 1..=5000;

fn is_trusted(cfg: &EdgeConfig, ip: IpAddr) -> bool {
    cfg.trusted_proxies.iter().any(|net| net.contains(&ip))
}

/// Values the (verified) edge supplied, already range-checked.
#[derive(Default)]
struct EdgeFields {
    ip: Option<IpAddr>,
    rtt_us: Option<u32>,
    ttl: Option<u8>,
    ja4: Option<String>,
    h2: Option<String>,
    asn: Option<u32>,
    cc: Option<String>,
}

#[derive(Deserialize)]
struct EdgeJson {
    ts: u64,
    ip: Option<String>,
    rtt_us: Option<u64>,
    ttl: Option<u64>,
    ja4: Option<String>,
    h2: Option<String>,
    asn: Option<u64>,
    cc: Option<String>,
}

/// Build `Signals` for one request. See the module contract for the trust rules.
pub fn extract(cfg: &EdgeConfig, req: &RequestMeta<'_>, asn: &dyn AsnDb) -> Extracted {
    let mut warnings = Vec::new();
    let peer = req.peer.ip().to_canonical();
    let peer_trusted = is_trusted(cfg, peer);
    let mut signals = Signals::default();
    let mut client_ip = if peer_trusted {
        forwarded_client(cfg, req.headers, peer, &mut warnings)
    } else {
        peer
    };

    let mut edge = None;
    match cfg.mode {
        NetModeCfg::Direct => signals.net = NetMode::Direct,
        NetModeCfg::Cdn if peer_trusted => {
            signals.net = NetMode::Cdn;
            match verify_edge(cfg, req.headers, req.now_ms) {
                Ok(fields) => edge = Some(fields),
                Err(why) => warnings.push(format!("edge header ignored: {why}")),
            }
        }
        NetModeCfg::Cdn => {
            signals.net = NetMode::Direct;
            if req.headers.contains_key(EDGE_HEADER) || req.headers.contains_key(EDGE_SIG_HEADER) {
                warnings.push("edge header ignored: peer not trusted".into());
            }
        }
    }

    // Only the client's own connection says anything about the client.
    if !peer_trusted {
        signals.tcp_rtt_us = req.tcp_rtt_us;
        signals.caps.direct = signals.tcp_rtt_us.is_some();
    }
    if let Some(e) = edge {
        signals.caps.edge = true;
        if let Some(ip) = e.ip {
            client_ip = ip;
        }
        signals.tcp_rtt_us = e.rtt_us;
        signals.ttl = e.ttl;
        signals.ja4 = e.ja4;
        signals.h2 = e.h2;
        signals.asn = e.asn;
        signals.cc = e.cc;
    }

    // The client's round trip to whatever ends its connection: its own socket, else the signed
    // edge value, else (trusted peer only) the proxy's unsigned header. See `client_rtt_header`.
    signals.client_rtt_us = signals.tcp_rtt_us.filter(|&us| us > 0).or_else(|| {
        peer_trusted
            .then(|| client_rtt_from_headers(cfg, req.headers))
            .flatten()
    });

    // The CDN data centre, from the trusted proxy's header: only the letters after the last `-`.
    signals.colo = peer_trusted
        .then(|| colo_from_header(cfg, req.headers))
        .flatten();

    // What the visitor's connection to the CDN spoke, as the CDN reported it.
    if peer_trusted {
        signals.http_version = one_of(
            cfg.http_version_header.as_ref(),
            req.headers,
            &HTTP_VERSIONS,
        );
        signals.tls_version = one_of(cfg.tls_version_header.as_ref(), req.headers, &TLS_VERSIONS);
    }

    signals.ip = Some(client_ip.to_string());
    signals.ua = req
        .headers
        .get("user-agent")
        .map(|v| truncated(v.as_bytes(), MAX_UA));
    for name in &cfg.header_allowlist {
        let name = name.to_ascii_lowercase();
        if name.starts_with(EDGE_HEADER)
            || cfg.client_rtt_header.as_deref() == Some(name.as_str())
            || cfg.client_quic_rtt_header.as_deref() == Some(name.as_str())
            || cfg.colo_header.as_deref() == Some(name.as_str())
            || cfg.http_version_header.as_deref() == Some(name.as_str())
            || cfg.tls_version_header.as_deref() == Some(name.as_str())
            || signals.hdr.contains_key(&name)
        {
            continue;
        }
        let mut values = req.headers.get_all(name.as_str()).iter().peekable();
        if values.peek().is_none() {
            continue;
        }
        let joined = values
            .map(|v| String::from_utf8_lossy(v.as_bytes()))
            .collect::<Vec<_>>()
            .join(", ");
        signals
            .hdr
            .insert(name, truncate_str(&joined, MAX_HDR_VALUE).to_owned());
    }

    if let Some(found) = asn.lookup(client_ip) {
        // An edge-supplied ASN is not overridden; the database class is borrowed only when it agrees.
        if signals.asn.is_none() || signals.asn == Some(found.asn) {
            signals.asn = Some(found.asn);
            signals.asn_class = Some(found.class);
        }
        if signals.cc.is_none() {
            signals.cc = found.cc;
        }
    }

    Extracted {
        signals,
        client_ip,
        warnings,
    }
}

/// The client's round trip from the configured proxy headers, in microseconds: the TCP header if
/// it holds a valid value, else the QUIC header. Not signed: believed only because the caller
/// checked that the peer is a trusted proxy and the CDN rule overwrites it on every request.
fn client_rtt_from_headers(cfg: &EdgeConfig, headers: &HeaderMap) -> Option<u32> {
    [&cfg.client_rtt_header, &cfg.client_quic_rtt_header]
        .into_iter()
        .flatten()
        .find_map(|name| {
            let ms = rtt_header_ms(single(headers, name)?)?;
            Some(ms * 1000)
        })
}

const HTTP_VERSIONS: [&str; 5] = ["HTTP/1.0", "HTTP/1.1", "HTTP/2", "HTTP/2.0", "HTTP/3"];
const TLS_VERSIONS: [&str; 4] = ["TLSv1", "TLSv1.1", "TLSv1.2", "TLSv1.3"];

/// The header's value if it is one of the known ones, so nothing else a client types is stored.
fn one_of(name: Option<&String>, headers: &HeaderMap, known: &[&str]) -> Option<String> {
    let value = single(headers, name?)?.as_bytes();
    known
        .iter()
        .find(|k| k.as_bytes() == value)
        .map(|k| (*k).to_owned())
}

/// The data centre code of a `CF-Ray`-style value (`8a1b2c3d4e5f6071-LHR`): the three or four ASCII
/// letters after the last `-`, upper-cased. Anything else (no `-`, digits, a longer tail, a
/// duplicated header) is `None`, so a per-request id can never be stored.
fn colo_from_header(cfg: &EdgeConfig, headers: &HeaderMap) -> Option<String> {
    let value = single(headers, cfg.colo_header.as_ref()?)?;
    let text = std::str::from_utf8(value.as_bytes()).ok()?.trim();
    let tail = text.rsplit_once('-')?.1;
    let ok = (3..=4).contains(&tail.len()) && tail.bytes().all(|b| b.is_ascii_alphabetic());
    ok.then(|| tail.to_ascii_uppercase())
}

/// A decimal integer of whole milliseconds within `CLIENT_RTT_MS`; no sign, no spaces inside.
fn rtt_header_ms(v: &HeaderValue) -> Option<u32> {
    let s = std::str::from_utf8(v.as_bytes()).ok()?.trim();
    if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>()
        .ok()
        .filter(|ms| CLIENT_RTT_MS.contains(ms))
}

/// Rightmost `X-Forwarded-For` entry outside `trusted_proxies`; the leftmost entry if all
/// are trusted; the nearest valid hop if an entry does not parse. Call for a trusted peer only.
fn forwarded_client(
    cfg: &EdgeConfig,
    headers: &HeaderMap,
    peer: IpAddr,
    warnings: &mut Vec<String>,
) -> IpAddr {
    let values: Vec<_> = headers
        .get_all("x-forwarded-for")
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()))
        .collect();
    let mut client = peer;
    for entry in values
        .iter()
        .flat_map(|v| v.split(','))
        .rev()
        .take(MAX_FORWARDED_HOPS)
    {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some(ip) = parse_hop(entry) else {
            warnings.push("x-forwarded-for: unparseable entry, using nearest valid hop".into());
            break;
        };
        client = ip.to_canonical();
        if !is_trusted(cfg, client) {
            break;
        }
    }
    client
}

fn parse_hop(entry: &str) -> Option<IpAddr> {
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<SocketAddr>().ok().map(|a| a.ip()))
}

/// Check the signed edge headers and return their range-checked contents.
fn verify_edge(
    cfg: &EdgeConfig,
    headers: &HeaderMap,
    now_ms: u64,
) -> Result<EdgeFields, &'static str> {
    let (Some(payload), Some(sig)) = (
        single(headers, EDGE_HEADER),
        single(headers, EDGE_SIG_HEADER),
    ) else {
        return Err("missing or duplicated");
    };
    let key = cfg
        .edge_key
        .as_deref()
        .filter(|k| !k.is_empty())
        .ok_or("edge key not configured")?;
    if payload.len() > MAX_EDGE_HEADER || sig.len() > MAX_EDGE_HEADER {
        return Err("too large");
    }
    let json = URL_SAFE_NO_PAD
        .decode(payload.as_bytes())
        .map_err(|_| "malformed")?;
    let sig = URL_SAFE_NO_PAD
        .decode(sig.as_bytes())
        .map_err(|_| "malformed")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|_| "edge key not configured")?;
    mac.update(&json);
    let expected = mac.finalize().into_bytes();
    if !bool::from(expected.as_slice().ct_eq(&sig)) {
        return Err("bad signature");
    }
    let e: EdgeJson = serde_json::from_slice(&json).map_err(|_| "malformed")?;
    if now_ms.abs_diff(e.ts) > cfg.edge_max_skew_ms {
        return Err("timestamp outside allowed skew");
    }
    Ok(EdgeFields {
        ip: e
            .ip
            .as_deref()
            .and_then(|s| s.trim().parse::<IpAddr>().ok())
            .map(|ip| ip.to_canonical()),
        rtt_us: e.rtt_us.and_then(|n| u32::try_from(n).ok()),
        ttl: e.ttl.and_then(|n| u8::try_from(n).ok()),
        ja4: e.ja4.filter(|s| is_token(s)),
        h2: e.h2.filter(|s| is_token(s)),
        asn: e
            .asn
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n != 0),
        cc: e
            .cc
            .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
            .map(|s| s.to_ascii_uppercase()),
    })
}

/// The value of `name` if the header occurs exactly once.
fn single<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h HeaderValue> {
    let mut all = headers.get_all(name).iter();
    let first = all.next()?;
    all.next().is_none().then_some(first)
}

/// A short printable-ASCII value (fingerprints), so nothing odd reaches logs or records.
fn is_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_EDGE_TOKEN && s.bytes().all(|b| b.is_ascii_graphic())
}

fn truncated(bytes: &[u8], max: usize) -> String {
    truncate_str(&String::from_utf8_lossy(bytes), max).to_owned()
}

/// `s` cut to at most `max` bytes on a char boundary.
fn truncate_str(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Read `TCP_INFO` smoothed RTT for an accepted socket (Linux only; `None` elsewhere or on error).
#[cfg(target_os = "linux")]
pub fn tcp_rtt_us(fd: std::os::fd::RawFd) -> Option<u32> {
    use std::mem::{MaybeUninit, offset_of, size_of};

    let mut info = MaybeUninit::<libc::tcp_info>::zeroed();
    let mut len = size_of::<libc::tcp_info>() as libc::socklen_t;
    // SAFETY: `info` and `len` are valid for writes of the sizes passed; the kernel writes at most
    // `len` bytes and updates `len`. A bad `fd` is reported through the return value.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_INFO,
            info.as_mut_ptr().cast(),
            &mut len,
        )
    };
    // Older kernels return a shorter struct; the field must lie within what was written.
    if rc != 0 || (len as usize) < offset_of!(libc::tcp_info, tcpi_rtt) + size_of::<u32>() {
        return None;
    }
    // SAFETY: zero-initialised, so every byte is initialised, and all-zero is valid for this plain C struct.
    let rtt = unsafe { info.assume_init() }.tcpi_rtt;
    (rtt != 0).then_some(rtt)
}

/// `None`: `TCP_INFO` is only read on Linux.
#[cfg(all(unix, not(target_os = "linux")))]
pub fn tcp_rtt_us(_fd: std::os::fd::RawFd) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asn::IpToAsnTsv;
    use detomate_proto::AsnClass;
    use http::header::HeaderName;

    const KEY: &[u8] = b"edge-secret-key";
    const NOW: u64 = 1_700_000_000_000;

    fn cfg(mode: NetModeCfg) -> EdgeConfig {
        EdgeConfig {
            mode,
            trusted_proxies: vec!["10.0.0.0/8".parse().unwrap(), "fd00::/8".parse().unwrap()],
            edge_key: Some(KEY.to_vec()),
            edge_max_skew_ms: 30_000,
            header_allowlist: vec!["accept-language".into(), "Sec-Fetch-Dest".into()],
            ..EdgeConfig::default()
        }
    }

    /// `cfg` with the proxy RTT headers switched on.
    fn rtt_cfg(mode: NetModeCfg) -> EdgeConfig {
        EdgeConfig {
            client_rtt_header: Some("x-edge-tcp-rtt".into()),
            client_quic_rtt_header: Some("x-edge-quic-rtt".into()),
            ..cfg(mode)
        }
    }

    fn hm(pairs: &[(&str, &[u8])]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_bytes(v).unwrap(),
            );
        }
        h
    }

    fn meta<'a>(peer: &str, headers: &'a HeaderMap, rtt: Option<u32>) -> RequestMeta<'a> {
        RequestMeta {
            peer: SocketAddr::new(peer.parse().unwrap(), 4000),
            headers,
            tcp_rtt_us: rtt,
            now_ms: NOW,
        }
    }

    fn run(cfg: &EdgeConfig, peer: &str, headers: &HeaderMap, rtt: Option<u32>) -> Extracted {
        extract(cfg, &meta(peer, headers, rtt), &crate::asn::NullAsnDb)
    }

    fn sign_with(key: &[u8], json: &str) -> (String, String) {
        let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
        mac.update(json.as_bytes());
        (
            URL_SAFE_NO_PAD.encode(json),
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()),
        )
    }

    fn edge_headers(json: &str) -> HeaderMap {
        let (p, s) = sign_with(KEY, json);
        hm(&[(EDGE_HEADER, p.as_bytes()), (EDGE_SIG_HEADER, s.as_bytes())])
    }

    fn full_json(ts: u64) -> String {
        format!(
            r#"{{"ts":{ts},"ip":"203.0.113.9","rtt_us":42000,"ttl":57,"ja4":"t13d1516h2_abc","h2":"1:65536;4:6291456","asn":64496,"cc":"gb"}}"#
        )
    }

    #[test]
    fn direct_untrusted_peer_ignores_forwarding_and_edge_headers() {
        let mut h = edge_headers(&full_json(NOW));
        h.append("x-forwarded-for", "6.6.6.6".parse().unwrap());
        h.append("x-forwarded-host", "evil.example".parse().unwrap());
        let e = run(&cfg(NetModeCfg::Direct), "198.51.100.7", &h, Some(15_000));
        assert_eq!(e.client_ip, "198.51.100.7".parse::<IpAddr>().unwrap());
        let s = e.signals;
        assert_eq!(s.net, NetMode::Direct);
        assert_eq!(s.ip.as_deref(), Some("198.51.100.7"));
        assert_eq!(s.tcp_rtt_us, Some(15_000));
        assert!(s.caps.direct && !s.caps.edge);
        assert_eq!(
            (s.ttl, s.ja4, s.h2, s.asn, s.cc),
            (None, None, None, None, None)
        );
        assert!(e.warnings.is_empty());
    }

    #[test]
    fn direct_without_rtt_is_not_direct_capable() {
        let e = run(
            &cfg(NetModeCfg::Direct),
            "198.51.100.7",
            &HeaderMap::new(),
            None,
        );
        assert!(!e.signals.caps.direct);
        assert_eq!(e.signals.tcp_rtt_us, None);
    }

    #[test]
    fn direct_trusted_peer_uses_rightmost_untrusted_hop_and_drops_proxy_rtt() {
        let h = hm(&[("x-forwarded-for", b"6.6.6.6, 198.51.100.7, 10.1.1.1")]);
        let e = run(&cfg(NetModeCfg::Direct), "10.0.0.5", &h, Some(300));
        assert_eq!(e.signals.ip.as_deref(), Some("198.51.100.7"));
        assert_eq!(e.signals.tcp_rtt_us, None);
        assert!(!e.signals.caps.direct);
    }

    /// The shipped production config must believe forwarded addresses from whatever subnet Docker
    /// gives the stack (some stacks land on a 192.168/16 subnet, outside 172.16/12), and must still not
    /// believe a public peer.
    #[test]
    fn shipped_prod_config_trusts_any_private_docker_network() {
        let text = include_str!("../../../deploy/detomate.prod.toml");
        let c = crate::config::Config::from_toml(text)
            .unwrap()
            .edge_config()
            .unwrap();
        let h = hm(&[("x-forwarded-for", b"203.0.113.9, 203.0.113.9")]);
        for peer in ["172.19.0.3", "192.168.200.3", "10.7.0.2"] {
            assert_eq!(
                run(&c, peer, &h, None).client_ip.to_string(),
                "203.0.113.9",
                "peer {peer}"
            );
        }
        // A client that reaches the service directly cannot choose its own address.
        assert_eq!(
            run(&c, "198.51.100.7", &h, None).client_ip.to_string(),
            "198.51.100.7"
        );
    }

    #[test]
    fn xff_spoofed_leftmost_and_multiple_header_lines() {
        let c = cfg(NetModeCfg::Direct);
        let h = hm(&[
            ("x-forwarded-for", b"1.1.1.1, 2.2.2.2"),
            ("x-forwarded-for", b"203.0.113.50, 10.9.9.9"),
        ]);
        assert_eq!(
            run(&c, "10.0.0.5", &h, None).client_ip.to_string(),
            "203.0.113.50"
        );
        let h = hm(&[("x-forwarded-for", b"1.1.1.1, 2.2.2.2, 10.2.2.2")]);
        assert_eq!(
            run(&c, "10.0.0.5", &h, None).client_ip.to_string(),
            "2.2.2.2"
        );
    }

    #[test]
    fn xff_all_trusted_falls_back_to_leftmost_and_absent_to_peer() {
        let c = cfg(NetModeCfg::Direct);
        let h = hm(&[("x-forwarded-for", b"10.1.1.1, 10.2.2.2")]);
        assert_eq!(
            run(&c, "10.0.0.5", &h, None).client_ip.to_string(),
            "10.1.1.1"
        );
        assert_eq!(
            run(&c, "10.0.0.5", &HeaderMap::new(), None)
                .client_ip
                .to_string(),
            "10.0.0.5"
        );
    }

    #[test]
    fn xff_garbage_stops_at_nearest_valid_hop() {
        let c = cfg(NetModeCfg::Direct);
        let h = hm(&[("x-forwarded-for", b"6.6.6.6, not-an-ip, 10.3.3.3")]);
        let e = run(&c, "10.0.0.5", &h, None);
        assert_eq!(e.client_ip.to_string(), "10.3.3.3");
        assert_eq!(e.warnings.len(), 1);
        let h = hm(&[("x-forwarded-for", b"\xff\xfe, 10.3.3.3")]);
        assert_eq!(
            run(&c, "10.0.0.5", &h, None).client_ip.to_string(),
            "10.3.3.3"
        );
    }

    #[test]
    fn xff_handles_ports_ipv6_and_mapped_addresses() {
        let c = cfg(NetModeCfg::Direct);
        let h = hm(&[(
            "x-forwarded-for",
            b"2001:db8::1, 203.0.113.4:5555, ::ffff:10.1.1.1",
        )]);
        assert_eq!(
            run(&c, "10.0.0.5", &h, None).client_ip.to_string(),
            "203.0.113.4"
        );
        let h = hm(&[("x-forwarded-for", b"2001:db8::1")]);
        assert_eq!(
            run(&c, "fd00::2", &h, None).client_ip.to_string(),
            "2001:db8::1"
        );
        assert_eq!(
            run(&c, "::ffff:10.0.0.9", &HeaderMap::new(), None)
                .client_ip
                .to_string(),
            "10.0.0.9"
        );
    }

    #[test]
    fn direct_mode_never_reads_edge_headers_even_from_trusted_peer() {
        let h = edge_headers(&full_json(NOW));
        let e = run(&cfg(NetModeCfg::Direct), "10.0.0.5", &h, None);
        assert!(!e.signals.caps.edge);
        assert_eq!(e.signals.asn, None);
        assert_eq!(e.client_ip.to_string(), "10.0.0.5");
    }

    #[test]
    fn cdn_valid_edge_fills_signals() {
        let h = edge_headers(&full_json(NOW - 1000));
        let e = run(&cfg(NetModeCfg::Cdn), "10.0.0.5", &h, Some(99));
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        let s = e.signals;
        assert_eq!(s.net, NetMode::Cdn);
        assert!(s.caps.edge && !s.caps.direct);
        assert_eq!(e.client_ip.to_string(), "203.0.113.9");
        assert_eq!(s.ip.as_deref(), Some("203.0.113.9"));
        assert_eq!(s.tcp_rtt_us, Some(42_000));
        assert_eq!(s.ttl, Some(57));
        assert_eq!(s.ja4.as_deref(), Some("t13d1516h2_abc"));
        assert_eq!(s.h2.as_deref(), Some("1:65536;4:6291456"));
        assert_eq!(s.asn, Some(64496));
        assert_eq!(s.cc.as_deref(), Some("GB"));
        assert_eq!(s.asn_class, None);
    }

    #[test]
    fn cdn_absent_edge_fields_stay_none_and_origin_link_is_never_used() {
        let h = edge_headers(&format!(r#"{{"ts":{NOW}}}"#));
        let mut h2 = h.clone();
        h2.append("x-forwarded-for", "198.51.100.1".parse().unwrap());
        let e = run(&cfg(NetModeCfg::Cdn), "10.0.0.5", &h2, Some(500));
        let s = e.signals;
        assert!(s.caps.edge && !s.caps.direct);
        assert_eq!(
            (s.tcp_rtt_us, s.ttl, s.ja4, s.h2, s.asn, s.cc),
            (None, None, None, None, None, None)
        );
        assert_eq!(
            s.ip.as_deref(),
            Some("198.51.100.1"),
            "XFF still names the client when the edge has no ip"
        );
    }

    #[test]
    fn cdn_rejects_bad_edge_headers() {
        let c = cfg(NetModeCfg::Cdn);
        let json = full_json(NOW);
        let (p, sig) = sign_with(KEY, &json);
        let (tampered, _) = sign_with(KEY, &json.replace("64496", "13335"));
        let (_, wrong_key_sig) = sign_with(b"other-key", &json);
        let mut flipped = sig.clone().into_bytes();
        flipped[0] = if flipped[0] == b'A' { b'B' } else { b'A' };
        let cases: Vec<(&str, HeaderMap)> = vec![
            (
                "tampered payload",
                hm(&[
                    (EDGE_HEADER, tampered.as_bytes()),
                    (EDGE_SIG_HEADER, sig.as_bytes()),
                ]),
            ),
            (
                "wrong key",
                hm(&[
                    (EDGE_HEADER, p.as_bytes()),
                    (EDGE_SIG_HEADER, wrong_key_sig.as_bytes()),
                ]),
            ),
            (
                "flipped sig",
                hm(&[(EDGE_HEADER, p.as_bytes()), (EDGE_SIG_HEADER, &flipped)]),
            ),
            (
                "short sig",
                hm(&[(EDGE_HEADER, p.as_bytes()), (EDGE_SIG_HEADER, b"AAAA")]),
            ),
            (
                "non-base64 sig",
                hm(&[(EDGE_HEADER, p.as_bytes()), (EDGE_SIG_HEADER, b"!!!")]),
            ),
            ("missing sig", hm(&[(EDGE_HEADER, p.as_bytes())])),
            ("missing payload", hm(&[(EDGE_SIG_HEADER, sig.as_bytes())])),
            (
                "duplicated",
                hm(&[
                    (EDGE_HEADER, p.as_bytes()),
                    (EDGE_HEADER, p.as_bytes()),
                    (EDGE_SIG_HEADER, sig.as_bytes()),
                ]),
            ),
            ("skewed past", edge_headers(&full_json(NOW - 30_001))),
            ("skewed future", edge_headers(&full_json(NOW + 30_001))),
            ("not json", edge_headers("not json")),
            ("no ts", edge_headers(r#"{"ip":"1.2.3.4"}"#)),
            (
                "wrong type",
                edge_headers(&format!(r#"{{"ts":{NOW},"asn":"x"}}"#)),
            ),
        ];
        for (name, h) in cases {
            let e = run(&c, "10.0.0.5", &h, Some(77));
            assert!(!e.signals.caps.edge, "{name}");
            assert_eq!(e.signals.net, NetMode::Cdn, "{name}");
            assert_eq!(
                (e.signals.asn, e.signals.ja4, e.signals.tcp_rtt_us),
                (None, None, None),
                "{name}"
            );
            assert_eq!(e.client_ip.to_string(), "10.0.0.5", "{name}");
            assert_eq!(e.warnings.len(), 1, "{name}");
            assert!(e.warnings[0].starts_with("edge header ignored"), "{name}");
        }
    }

    #[test]
    fn cdn_skew_boundary_is_inclusive() {
        let c = cfg(NetModeCfg::Cdn);
        assert!(
            run(
                &c,
                "10.0.0.5",
                &edge_headers(&full_json(NOW - 30_000)),
                None
            )
            .signals
            .caps
            .edge
        );
        assert!(
            run(
                &c,
                "10.0.0.5",
                &edge_headers(&full_json(NOW + 30_000)),
                None
            )
            .signals
            .caps
            .edge
        );
    }

    #[test]
    fn cdn_without_edge_key_ignores_even_correctly_signed_headers() {
        for key in [None, Some(Vec::new())] {
            let mut c = cfg(NetModeCfg::Cdn);
            c.edge_key = key;
            let e = run(&c, "10.0.0.5", &edge_headers(&full_json(NOW)), None);
            assert!(!e.signals.caps.edge);
            assert_eq!(
                e.warnings,
                vec!["edge header ignored: edge key not configured".to_string()]
            );
        }
    }

    #[test]
    fn cdn_missing_headers_from_trusted_peer_warn() {
        let e = run(&cfg(NetModeCfg::Cdn), "10.0.0.5", &HeaderMap::new(), None);
        assert!(!e.signals.caps.edge);
        assert_eq!(e.warnings.len(), 1);
    }

    #[test]
    fn cdn_untrusted_peer_is_treated_as_direct_and_headers_ignored() {
        let mut h = edge_headers(&full_json(NOW));
        h.append("x-forwarded-for", "6.6.6.6".parse().unwrap());
        let e = run(&cfg(NetModeCfg::Cdn), "198.51.100.7", &h, Some(8000));
        let s = e.signals;
        assert_eq!(s.net, NetMode::Direct);
        assert!(!s.caps.edge && s.caps.direct);
        assert_eq!(s.tcp_rtt_us, Some(8000));
        assert_eq!(s.ip.as_deref(), Some("198.51.100.7"));
        assert_eq!((s.asn, s.ja4, s.cc), (None, None, None));
        assert_eq!(
            e.warnings,
            vec!["edge header ignored: peer not trusted".to_string()]
        );
    }

    #[test]
    fn cdn_sanitises_out_of_range_edge_values() {
        let json = format!(
            r#"{{"ts":{NOW},"ip":"nope","rtt_us":99999999999,"ttl":300,"ja4":"bad value\n","h2":"{}","asn":0,"cc":"G1"}}"#,
            "x".repeat(300)
        );
        let e = run(
            &cfg(NetModeCfg::Cdn),
            "10.0.0.5",
            &edge_headers(&json),
            None,
        );
        let s = e.signals;
        assert!(s.caps.edge);
        assert_eq!(
            (s.tcp_rtt_us, s.ttl, s.ja4, s.h2, s.asn, s.cc),
            (None, None, None, None, None, None)
        );
        assert_eq!(s.ip.as_deref(), Some("10.0.0.5"));
    }

    #[test]
    fn ua_is_truncated_on_a_char_boundary() {
        let ua = format!("a{}", "é".repeat(400));
        let h = hm(&[("user-agent", ua.as_bytes())]);
        let got = run(&cfg(NetModeCfg::Direct), "198.51.100.7", &h, None)
            .signals
            .ua
            .unwrap();
        assert_eq!(got.len(), 511);
        assert!(ua.starts_with(&got));
        let short = hm(&[("user-agent", b"Mozilla/5.0")]);
        assert_eq!(
            run(&cfg(NetModeCfg::Direct), "198.51.100.7", &short, None)
                .signals
                .ua
                .as_deref(),
            Some("Mozilla/5.0")
        );
        let none = run(
            &cfg(NetModeCfg::Direct),
            "198.51.100.7",
            &HeaderMap::new(),
            None,
        )
        .signals
        .ua;
        assert_eq!(none, None);
    }

    #[test]
    fn ua_with_invalid_utf8_is_lossy_not_a_panic() {
        let h = hm(&[("user-agent", b"bad\xff\xfeua")]);
        let ua = run(&cfg(NetModeCfg::Direct), "198.51.100.7", &h, None)
            .signals
            .ua
            .unwrap();
        assert!(ua.starts_with("bad") && ua.ends_with("ua"));
    }

    #[test]
    fn only_allowlisted_headers_are_copied_and_capped() {
        let long = "é".repeat(200);
        let h = hm(&[
            ("accept-language", b"en-GB"),
            ("accept-language", b"fr"),
            ("sec-fetch-dest", long.as_bytes()),
            ("cookie", b"session=secret"),
            ("authorization", b"Bearer x"),
        ]);
        let mut c = cfg(NetModeCfg::Direct);
        c.header_allowlist.push("X-Detomate-Edge-Sig".into());
        c.header_allowlist.push("x-absent".into());
        let hdr = run(&c, "198.51.100.7", &h, None).signals.hdr;
        assert_eq!(
            hdr.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["accept-language", "sec-fetch-dest"]
        );
        assert_eq!(hdr["accept-language"], "en-GB, fr");
        assert_eq!(hdr["sec-fetch-dest"].len(), 256);
        let sig = hm(&[(EDGE_SIG_HEADER, b"abc")]);
        assert!(run(&c, "198.51.100.7", &sig, None).signals.hdr.is_empty());
    }

    fn asn_db() -> IpToAsnTsv {
        IpToAsnTsv::parse(
            "198.51.100.0\t198.51.100.255\t64500\tUS\tExample Hosting LLC\n\
203.0.113.0\t203.0.113.255\t64496\tDE\tExample Mobile GmbH\n\
203.0.114.0\t203.0.114.255\t64497\tFR\tExample Cable\n",
        )
    }

    #[test]
    fn asn_is_filled_from_the_database() {
        let e = extract(
            &cfg(NetModeCfg::Direct),
            &meta("198.51.100.7", &HeaderMap::new(), None),
            &asn_db(),
        );
        let s = e.signals;
        assert_eq!(
            (s.asn, s.asn_class, s.cc.as_deref()),
            (Some(64500), Some(AsnClass::Hosting), Some("US"))
        );
        let h = hm(&[("x-forwarded-for", b"203.0.113.40")]);
        let s = extract(
            &cfg(NetModeCfg::Direct),
            &meta("10.0.0.5", &h, None),
            &asn_db(),
        )
        .signals;
        assert_eq!((s.asn, s.asn_class), (Some(64496), Some(AsnClass::Mobile)));
    }

    #[test]
    fn edge_supplied_asn_and_cc_win_over_the_database() {
        // Edge says the client is 203.0.113.9 (db: AS64496 DE, mobile) but claims AS13335, GB.
        let json = format!(r#"{{"ts":{NOW},"ip":"203.0.113.9","asn":13335,"cc":"GB"}}"#);
        let s = extract(
            &cfg(NetModeCfg::Cdn),
            &meta("10.0.0.5", &edge_headers(&json), None),
            &asn_db(),
        )
        .signals;
        assert_eq!(
            (s.asn, s.asn_class, s.cc.as_deref()),
            (Some(13335), None, Some("GB"))
        );
        // Same ASN as the database: the class is borrowed, edge cc still wins.
        let json = format!(r#"{{"ts":{NOW},"ip":"203.0.113.9","asn":64496,"cc":"GB"}}"#);
        let s = extract(
            &cfg(NetModeCfg::Cdn),
            &meta("10.0.0.5", &edge_headers(&json), None),
            &asn_db(),
        )
        .signals;
        assert_eq!(
            (s.asn, s.asn_class, s.cc.as_deref()),
            (Some(64496), Some(AsnClass::Mobile), Some("GB"))
        );
        // Edge without asn/cc: filled from the database by the edge-reported ip.
        let json = format!(r#"{{"ts":{NOW},"ip":"203.0.114.5"}}"#);
        let s = extract(
            &cfg(NetModeCfg::Cdn),
            &meta("10.0.0.5", &edge_headers(&json), None),
            &asn_db(),
        )
        .signals;
        assert_eq!(
            (s.asn, s.asn_class, s.cc.as_deref()),
            (Some(64497), Some(AsnClass::Residential), Some("FR"))
        );
    }

    fn client_rtt(cfg: &EdgeConfig, peer: &str, pairs: &[(&str, &[u8])]) -> Option<u32> {
        run(cfg, peer, &hm(pairs), None).signals.client_rtt_us
    }

    #[test]
    fn client_rtt_header_from_a_trusted_peer_in_every_mode() {
        for mode in [NetModeCfg::Direct, NetModeCfg::Cdn] {
            let c = rtt_cfg(mode);
            assert_eq!(
                client_rtt(&c, "10.0.0.5", &[("x-edge-tcp-rtt", b"42")]),
                Some(42_000),
                "{mode:?}"
            );
            // The header name is matched case-insensitively and spaces around the number are fine.
            assert_eq!(
                client_rtt(&c, "10.0.0.5", &[("X-Edge-Tcp-Rtt", b" 7 ")]),
                Some(7_000)
            );
            // Nothing else about the request changes: the proxy's own RTT is still not the client's.
            let e = run(&c, "10.0.0.5", &hm(&[("x-edge-tcp-rtt", b"42")]), Some(300));
            assert_eq!(e.signals.tcp_rtt_us, None);
            assert!(!e.signals.caps.direct);
        }
    }

    #[test]
    fn shipped_deploy_configs_read_the_cdn_rtt_headers_from_the_proxy_only() {
        for text in [
            include_str!("../../../deploy/detomate.prod.toml"),
            include_str!("../../../deploy/detomate.guard.toml"),
        ] {
            let c = crate::config::Config::from_toml(text)
                .unwrap()
                .edge_config()
                .unwrap();
            let h = [
                ("x-edge-tcp-rtt", b"0" as &[u8]),
                ("x-edge-quic-rtt", b"33"),
            ];
            assert_eq!(client_rtt(&c, "172.19.0.3", &h), Some(33_000));
            assert_eq!(client_rtt(&c, "198.51.100.7", &h), None);
        }
    }

    #[test]
    fn client_rtt_header_is_ignored_from_an_untrusted_peer_and_when_off() {
        let h = [("x-edge-tcp-rtt", b"42" as &[u8])];
        for mode in [NetModeCfg::Direct, NetModeCfg::Cdn] {
            assert_eq!(client_rtt(&rtt_cfg(mode), "198.51.100.7", &h), None);
            // Feature off by default: a trusted peer's header is not read.
            assert_eq!(client_rtt(&cfg(mode), "10.0.0.5", &h), None);
            // Only one of the two names configured.
            let only_quic = EdgeConfig {
                client_rtt_header: None,
                ..rtt_cfg(mode)
            };
            assert_eq!(client_rtt(&only_quic, "10.0.0.5", &h), None);
        }
        assert_eq!(EdgeConfig::default().client_rtt_header, None);
        assert_eq!(EdgeConfig::default().client_quic_rtt_header, None);
    }

    #[test]
    fn client_rtt_accepts_exactly_1_to_5000_whole_milliseconds() {
        let c = rtt_cfg(NetModeCfg::Direct);
        for (v, want) in [
            ("1", Some(1_000)),
            ("5000", Some(5_000_000)),
            ("0050", Some(50_000)),
            ("0", None),
            ("00", None),
            ("5001", None),
            ("-5", None),
            ("+5", None),
            ("4294967296", None),
            ("99999999999999999999999", None),
            ("12.5", None),
            ("1e3", None),
            ("0x10", None),
            ("4 2", None),
            ("", None),
            ("   ", None),
            ("abc", None),
            ("42ms", None),
        ] {
            assert_eq!(
                client_rtt(&c, "10.0.0.5", &[("x-edge-tcp-rtt", v.as_bytes())]),
                want,
                "{v:?}"
            );
        }
        assert_eq!(
            client_rtt(&c, "10.0.0.5", &[("x-edge-tcp-rtt", b"\xff\xfe")]),
            None
        );
    }

    #[test]
    fn client_rtt_quic_header_is_the_fallback_for_an_unusable_tcp_value() {
        let c = rtt_cfg(NetModeCfg::Direct);
        let both = |tcp: &str, quic: &str| {
            client_rtt(
                &c,
                "10.0.0.5",
                &[
                    ("x-edge-tcp-rtt", tcp.as_bytes()),
                    ("x-edge-quic-rtt", quic.as_bytes()),
                ],
            )
        };
        assert_eq!(both("30", "60"), Some(30_000), "TCP wins when valid");
        // Cloudflare reports 0 on QUIC connections.
        assert_eq!(both("0", "60"), Some(60_000));
        assert_eq!(both("junk", "60"), Some(60_000));
        assert_eq!(both("9999", "60"), Some(60_000));
        assert_eq!(both("0", "0"), None);
        assert_eq!(both("30", "junk"), Some(30_000));
        assert_eq!(
            client_rtt(&c, "10.0.0.5", &[("x-edge-quic-rtt", b"61")]),
            Some(61_000)
        );
        assert_eq!(client_rtt(&c, "10.0.0.5", &[]), None);
    }

    #[test]
    fn a_duplicated_client_rtt_header_is_ambiguous_and_ignored() {
        let c = rtt_cfg(NetModeCfg::Direct);
        assert_eq!(
            client_rtt(
                &c,
                "10.0.0.5",
                &[("x-edge-tcp-rtt", b"30"), ("x-edge-tcp-rtt", b"1")]
            ),
            None
        );
        // ... but the other header may still answer.
        assert_eq!(
            client_rtt(
                &c,
                "10.0.0.5",
                &[
                    ("x-edge-tcp-rtt", b"30"),
                    ("x-edge-tcp-rtt", b"1"),
                    ("x-edge-quic-rtt", b"44")
                ]
            ),
            Some(44_000)
        );
    }

    #[test]
    fn protocol_versions_are_read_from_a_trusted_peer_and_only_known_values_kept() {
        let c = EdgeConfig {
            http_version_header: Some("x-edge-http-version".into()),
            tls_version_header: Some("x-edge-tls-version".into()),
            header_allowlist: vec!["x-edge-http-version".into()],
            ..cfg(NetModeCfg::Direct)
        };
        let versions = |peer: &str, http: &[u8], tls: &[u8]| {
            let h = hm(&[("x-edge-http-version", http), ("x-edge-tls-version", tls)]);
            let s = run(&c, peer, &h, None).signals;
            assert!(s.hdr.is_empty(), "not copied around the check: {:?}", s.hdr);
            (s.http_version, s.tls_version)
        };
        assert_eq!(
            versions("10.0.0.5", b"HTTP/1.1", b"TLSv1.3"),
            (Some("HTTP/1.1".into()), Some("TLSv1.3".into()))
        );
        assert_eq!(versions("10.0.0.5", b"HTTP/9 <x>", b"none"), (None, None));
        assert_eq!(
            versions("198.51.100.7", b"HTTP/2", b"TLSv1.2"),
            (None, None)
        );
    }

    #[test]
    fn client_rtt_own_socket_comes_first_and_equals_tcp_rtt() {
        // Direct mode, untrusted peer: the socket's RTT, whatever headers say.
        let c = rtt_cfg(NetModeCfg::Direct);
        let h = hm(&[("x-edge-tcp-rtt", b"42")]);
        let s = run(&c, "198.51.100.7", &h, Some(15_000)).signals;
        assert_eq!(
            (s.tcp_rtt_us, s.client_rtt_us),
            (Some(15_000), Some(15_000))
        );
        // No socket reading: nothing, and the untrusted header does not fill the gap.
        let s = run(&c, "198.51.100.7", &h, None).signals;
        assert_eq!((s.tcp_rtt_us, s.client_rtt_us), (None, None));
        // CDN mode, untrusted peer is treated as direct.
        let s = run(&rtt_cfg(NetModeCfg::Cdn), "198.51.100.7", &h, Some(9_000)).signals;
        assert_eq!(s.client_rtt_us, Some(9_000));
    }

    #[test]
    fn client_rtt_signed_edge_value_beats_the_unsigned_header() {
        let c = rtt_cfg(NetModeCfg::Cdn);
        let mut h = edge_headers(&full_json(NOW));
        h.append("x-edge-tcp-rtt", "7".parse().unwrap());
        let s = run(&c, "10.0.0.5", &h, None).signals;
        assert_eq!(
            (s.tcp_rtt_us, s.client_rtt_us),
            (Some(42_000), Some(42_000))
        );
        // An edge header with a bad signature is ignored entirely; the proxy header is then the source.
        let mut bad = edge_headers(&full_json(NOW));
        bad.insert(EDGE_SIG_HEADER, "AAAA".parse().unwrap());
        bad.append("x-edge-tcp-rtt", "7".parse().unwrap());
        let s = run(&c, "10.0.0.5", &bad, None).signals;
        assert_eq!((s.tcp_rtt_us, s.client_rtt_us), (None, Some(7_000)));
        // A verified edge without an RTT falls through to the header; a zero RTT counts as none.
        for json in [
            format!(r#"{{"ts":{NOW},"asn":64496}}"#),
            format!(r#"{{"ts":{NOW},"rtt_us":0}}"#),
        ] {
            let mut h = edge_headers(&json);
            h.append("x-edge-tcp-rtt", "7".parse().unwrap());
            assert_eq!(
                run(&c, "10.0.0.5", &h, None).signals.client_rtt_us,
                Some(7_000)
            );
        }
    }

    #[test]
    fn client_rtt_headers_are_never_copied_into_hdr() {
        let c = EdgeConfig {
            header_allowlist: vec!["X-Edge-Tcp-Rtt".into(), "accept-language".into()],
            ..rtt_cfg(NetModeCfg::Direct)
        };
        let h = hm(&[("x-edge-tcp-rtt", b"42"), ("accept-language", b"en")]);
        let s = run(&c, "10.0.0.5", &h, None).signals;
        assert_eq!(s.client_rtt_us, Some(42_000));
        assert_eq!(
            s.hdr.keys().map(String::as_str).collect::<Vec<_>>(),
            ["accept-language"]
        );
    }

    #[test]
    fn signals_json_without_the_new_field_still_parses_and_round_trips() {
        // A record line written before `client_rtt_us` existed.
        let old = r#"{"net":"direct","caps":{"script":true,"udp":false,"edge":false,"direct":false},"ip":null,"tcp_rtt_us":null,"ttl":null,"ja4":null,"h2":null,"ua":null,"asn":null,"asn_class":null,"cc":null,"ptr":null,"hdr":{},"fetches":[],"hidden":null}"#;
        let s: detomate_proto::Signals = serde_json::from_str(old).unwrap();
        assert_eq!(s.client_rtt_us, None);
        let mut s = s;
        s.client_rtt_us = Some(42_000);
        let back: detomate_proto::Signals =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.client_rtt_us, Some(42_000));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tcp_rtt_reads_a_real_socket_and_rejects_bad_fds() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::os::fd::AsRawFd;

        assert_eq!(tcp_rtt_us(-1), None);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        // The server's RTT estimate needs one acknowledged segment.
        server.write_all(&[0u8; 64]).unwrap();
        client.read_exact(&mut [0u8; 64]).unwrap();
        client.write_all(b"x").unwrap();
        server.read_exact(&mut [0u8; 1]).unwrap();
        let rtt = tcp_rtt_us(server.as_raw_fd());
        assert!(rtt.is_some_and(|r| r < 5_000_000), "{rtt:?}");
        let file = std::fs::File::open("/dev/null").unwrap();
        assert_eq!(tcp_rtt_us(file.as_raw_fd()), None, "not a socket");
    }

    #[test]
    fn the_colo_is_the_letters_after_the_last_dash_of_a_trusted_peers_header() {
        let hmb = |pairs: &[(&str, &str)]| {
            hm(&pairs
                .iter()
                .map(|(k, v)| (*k, v.as_bytes()))
                .collect::<Vec<_>>())
        };
        let cfg = EdgeConfig {
            colo_header: Some("cf-ray".into()),
            trusted_proxies: vec!["10.0.0.0/8".parse().unwrap()],
            ..EdgeConfig::default()
        };
        let colo =
            |peer: &str, pairs: &[(&str, &str)]| run(&cfg, peer, &hmb(pairs), None).signals.colo;
        assert_eq!(
            colo("10.0.0.5", &[("cf-ray", "8a1b2c3d4e5f6071-LHR")]),
            Some("LHR".into())
        );
        assert_eq!(
            colo("10.0.0.5", &[("cf-ray", "8a1b-jnb")]),
            Some("JNB".into())
        );
        // Not a colo: no dash, digits, too short or long, empty, a plain request id.
        for bad in [
            "8a1b2c3d4e5f6071",
            "8a1b-LH",
            "8a1b-LHRXX",
            "8a1b-L1R",
            "8a1b-",
            "-",
            "",
        ] {
            assert_eq!(colo("10.0.0.5", &[("cf-ray", bad)]), None, "{bad}");
        }
        // A client that is not a trusted proxy cannot set it; a duplicated header is ambiguous.
        assert_eq!(colo("198.51.100.9", &[("cf-ray", "8a1b-LHR")]), None);
        let mut dup = hmb(&[("cf-ray", "8a1b-LHR")]);
        dup.append("cf-ray", "8a1b-AMS".parse().unwrap());
        assert_eq!(run(&cfg, "10.0.0.5", &dup, None).signals.colo, None);
        // Off by default, and the ray id is never copied into `hdr`, even when allowlisted.
        let off = EdgeConfig {
            colo_header: None,
            ..cfg.clone()
        };
        assert_eq!(
            run(&off, "10.0.0.5", &hmb(&[("cf-ray", "8a1b-LHR")]), None)
                .signals
                .colo,
            None
        );
        let allow = EdgeConfig {
            header_allowlist: vec!["cf-ray".into()],
            ..cfg
        };
        let s = run(&allow, "10.0.0.5", &hmb(&[("cf-ray", "8a1b-LHR")]), None).signals;
        assert!(s.hdr.is_empty(), "{:?}", s.hdr);
        assert_eq!(s.colo, Some("LHR".into()));
    }
}
