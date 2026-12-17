//! `detomate-service healthcheck`: one plain-HTTP GET of `<prefix>/healthz`, std only, for container
//! health checks in images without a shell or curl.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use crate::config::Config;

const TIMEOUT: Duration = Duration::from_secs(3);

/// The address to probe for a configured listen address: an unspecified one (`0.0.0.0`, `::`) is
/// reached through loopback.
pub fn probe_addr(listen: SocketAddr) -> SocketAddr {
    let ip = match listen.ip() {
        IpAddr::V4(a) if a.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(a) if a.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, listen.port())
}

/// `Ok(())` when the service at `addr` answers `GET <prefix>/healthz` with a 200.
pub fn check(addr: SocketAddr, prefix: &str) -> Result<(), String> {
    let mut s =
        TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| format!("connect {addr}: {e}"))?;
    s.set_read_timeout(Some(TIMEOUT))
        .and_then(|()| s.set_write_timeout(Some(TIMEOUT)))
        .map_err(|e| e.to_string())?;
    // One write: `write!` straight on the stream would send it in many tiny segments.
    let request =
        format!("GET {prefix}/healthz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    s.write_all(request.as_bytes())
        .map_err(|e| format!("write: {e}"))?;
    let mut head = [0u8; 32];
    let mut n = 0;
    while n < head.len() {
        match s.read(&mut head[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    let line = String::from_utf8_lossy(&head[..n]);
    if line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        Err(format!(
            "unexpected response: {:?}",
            line.lines().next().unwrap_or("")
        ))
    }
}

/// Runs the subcommand: `[--addr HOST:PORT] [--config FILE]` (`--addr` wins; defaults to `127.0.0.1:8787`).
pub fn run(args: &[String]) -> Result<(), String> {
    let mut addr: Option<SocketAddr> = None;
    let mut config: Option<Config> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
        match a.as_str() {
            "--addr" => addr = Some(v.parse().map_err(|e| format!("--addr {v}: {e}"))?),
            "--config" => {
                let text = std::fs::read_to_string(v).map_err(|e| format!("{v}: {e}"))?;
                config = Some(Config::from_toml(&text).map_err(|e| format!("{v}: {e}"))?);
            }
            _ => {
                return Err(
                    "usage: detomate-service healthcheck [--addr HOST:PORT] [--config FILE]".into(),
                );
            }
        }
    }
    let prefix = config
        .as_ref()
        .map_or("/__detomate", |c| c.service.prefix.as_str());
    let addr = addr
        .or_else(|| config.as_ref().map(|c| probe_addr(c.service.listen)))
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 8787)));
    check(addr, prefix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve_once(reply: &'static str) -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            // Read to the end of the request head, however the client segments it.
            let mut buf = Vec::new();
            let mut chunk = [0u8; 512];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut chunk).unwrap();
                assert!(n > 0, "client closed before finishing the request");
                buf.extend_from_slice(&chunk[..n]);
            }
            assert!(buf.starts_with(b"GET /__detomate/healthz HTTP/1.1\r\n"));
            s.write_all(reply.as_bytes()).unwrap();
        });
        addr
    }

    #[test]
    fn ok_only_on_200() {
        assert!(
            check(
                serve_once("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n"),
                "/__detomate"
            )
            .is_ok()
        );
        assert!(
            check(
                serve_once("HTTP/1.1 503 Service Unavailable\r\n\r\n"),
                "/__detomate"
            )
            .is_err()
        );
    }

    #[test]
    fn closed_port_fails_and_unspecified_goes_to_loopback() {
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(check(addr, "/__detomate").is_err());
        assert_eq!(
            probe_addr("0.0.0.0:8787".parse().unwrap()),
            "127.0.0.1:8787".parse().unwrap()
        );
    }
}
