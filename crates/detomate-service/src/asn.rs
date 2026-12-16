//! IP -> ASN lookup. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Edge".

use std::net::IpAddr;
use std::path::Path;

use detomate_proto::AsnClass;

/// What a lookup yields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsnInfo {
    pub asn: u32,
    pub class: AsnClass,
    /// ISO 3166 country code, uppercase, if known.
    pub cc: Option<String>,
}

pub trait AsnDb: Send + Sync {
    fn lookup(&self, ip: IpAddr) -> Option<AsnInfo>;
}

/// Always `None`.
pub struct NullAsnDb;

impl AsnDb for NullAsnDb {
    fn lookup(&self, _ip: IpAddr) -> Option<AsnInfo> {
        None
    }
}

/// Range database loaded from an iptoasn.com-style TSV
/// (`range_start  range_end  as_number  country_code  as_description`).
pub struct IpToAsnTsv {
    _private: (),
}

impl IpToAsnTsv {
    pub fn load(_path: &Path) -> std::io::Result<Self> {
        unimplemented!("ServiceEdge")
    }
}

impl AsnDb for IpToAsnTsv {
    fn lookup(&self, _ip: IpAddr) -> Option<AsnInfo> {
        unimplemented!("ServiceEdge")
    }
}

/// Heuristic class from an AS description.
pub fn classify(_description: &str) -> AsnClass {
    unimplemented!("ServiceEdge")
}
